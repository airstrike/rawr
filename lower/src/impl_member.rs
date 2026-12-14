//! A crate trait's member that the impl rustc selects for a type no path
//! names gives, as iced_core's `impl<'a> IntoFragment<'a> for &'a str`
//! gives `into_fragment` to the `&str` iced's `combo_box` turns into its
//! placeholder, where the build holds no native item of it: the impl's own
//! body, from its source (D1197.2, D1143.1). The call is kept for the
//! reveal by Rust's qualified path (`naming::impl_member`), which finds the
//! impl in the crate index by the trait's identity and its self type, and
//! appends a piece that declares the member as a function over a stand-in
//! owner (`naming::member`, D1187.3). The next round lowers the call to
//! that function, the receiver its first argument.

use super::*;

impl Parser<'_> {
    /// `value.member(..)` of a value whose type no path names (a
    /// reference, a slice, an array, a tuple or a primitive) through the
    /// one crate trait the body's param-env bounds the type by that gives
    /// `member`, `trait_path`'s when the call already selected one: the
    /// member of the trait's impl for the type, from its source.
    /// `Err(value)` back when no such bound selects one trait, or the
    /// reveal hasn't declared the member yet, whose call it keeps.
    #[cfg(feature = "rust-import")]
    pub(super) fn pathless_impl_member(
        &mut self,
        value: ParsedExpr,
        trait_path: Option<&str>,
        member: &str,
        member_span: Span,
    ) -> Result<Result<ParsedExpr, ParsedExpr>, Error> {
        if !matches!(self.peek(), Token::LeftParen | Token::Unit) {
            return Ok(Err(value));
        }
        let Some((self_type, trait_path)) = self.pathless_bound(&value.ty, trait_path, member)
        else {
            return Ok(Err(value));
        };
        let at = member_span.start();
        let Some(function) = self.sourced_member(at) else {
            let self_type = self_type.spelled(&self.models, Spelling::Display);
            self.crate_sources.push((
                at,
                rawr_runtime::naming::impl_member(&self_type, &trait_path, member).into(),
            ));
            return Ok(Err(value));
        };
        let (arguments, end) = match self.pending_arguments.take() {
            Some(pending) => pending,
            None if matches!(self.peek(), Token::Unit) => (Vec::new(), self.next().1),
            None => self.parse_borrowing_arguments("method arguments")?,
        };
        self.member_call(value, function, (arguments, end), member_span)
            .map(Ok)
    }

    /// `T::NAME` of a crate trait's associated const, `T` a parameter this
    /// instance's param-env bounds by the trait and `ty` the crate type it
    /// is here, where the build holds no item of the const at `ty`: the
    /// value of the const of the impl rustc selects for `ty`, from its
    /// source, as iced's `AutoScrollIcon::draw` reads `Renderer::ICON_FONT`
    /// at iced's fallback renderer, whose impl writes `A::ICON_FONT`. A
    /// const has no identity: rustc inlines its value at each use, so its
    /// initializer evaluated at the impl's instance is the const (D1197.2).
    /// The reveal declares it as a function over the impl's stand-in owner
    /// (`Member::of_impl`), called at the impl's arguments for `ty`; until
    /// then the read is kept for it (`naming::impl_member`) and `None`
    /// comes back.
    #[cfg(feature = "rust-import")]
    pub(super) fn sourced_const(
        &mut self,
        ty: &Ty,
        member: &ImmutableString,
        member_span: Span,
    ) -> Result<Option<ParsedExpr>, Error> {
        if matches!(self.peek(), Token::LeftParen | Token::Unit) {
            return Ok(None);
        }
        let traits = self.bounding_traits(ty);
        let at = member_span.start();
        let Some(function) = self.sourced_call(at) else {
            let written = ty.spelled(&self.models, Spelling::Display);
            for trait_path in &traits {
                self.crate_sources.push((
                    at,
                    rawr_runtime::naming::impl_member(&written, trait_path, member).into(),
                ));
            }
            return Ok(None);
        };
        // The impl's own parameters at `ty`, as rustc's selection of the
        // impl fixes them, in the order the function declares them.
        let arguments = traits
            .iter()
            .find_map(|trait_path| self.impl_arguments(ty, trait_path));
        self.pending_turbofish = arguments;
        self.member_turbofish(&function);
        self.pending_arguments = Some((Vec::new(), member_span.end()));
        let name = function.definition.name.text.clone();
        self.parse_script_call(name, Some(function), member_span)
            .map(Some)
    }

    /// The crate traits this instance's param-env bounds `ty` by, each by
    /// its path: std's are std's to select, never a crate's source.
    #[cfg(feature = "rust-import")]
    fn bounding_traits(&mut self, ty: &Ty) -> Vec<ImmutableString> {
        let Some(bounds) = self.param_env() else {
            return Vec::new();
        };
        let mut found = Vec::<ImmutableString>::new();
        for (bounded, bound) in bounds.iter() {
            let Some(written) = bound.opaque_trait().filter(|written| {
                !matches!(written.split("::").next(), Some("std" | "core" | "alloc"))
            }) else {
                continue;
            };
            let bounded = Ty::from_resolved(bounded);
            if !contains_inference(&bounded)
                && self.unifies(&bounded, ty)
                && !found.iter().any(|known| known.as_str() == written)
            {
                found.push(written.into());
            }
        }
        found
    }

    /// The arguments of the parameters of the build's impl of the crate
    /// trait `trait_path` that fits `ty`, in the impl's order. `None` when
    /// the build holds no one such impl header.
    #[cfg(feature = "rust-import")]
    fn impl_arguments(&mut self, ty: &Ty, trait_path: &str) -> Option<Vec<Ty>> {
        let header = rawr_runtime::host::path::Path::parse(trait_path)
            .ok()
            .and_then(|path| self.models.host.trait_header(&path))?
            .clone();
        let host = self.models.host.clone();
        let mut fitting =
            host.owned_impl_headers(header.identity())
                .filter_map(|(implementation, declaring)| {
                    let checkpoint = self.inference.checkpoint();
                    let mut parameters = BTreeMap::new();
                    let fits = self
                        .instantiate_host_type(
                            implementation.self_type(),
                            &mut parameters,
                            "impl",
                            Span::NONE,
                            declaring,
                            None,
                        )
                        .is_ok_and(|pattern| self.unify_type(&pattern, ty));
                    let arguments = fits.then(|| {
                        implementation
                            .parameters()
                            .iter()
                            .map(|name| {
                                parameters
                                    .get(name)
                                    .map_or(Ty::Unknown, |ty| self.inference.resolve(ty))
                            })
                            .collect::<Vec<_>>()
                    });
                    self.inference.rollback(checkpoint);
                    arguments
                });
        let (Some(arguments), None) = (fitting.next(), fitting.next()) else {
            return None;
        };
        Some(arguments)
    }

    /// The type no path names that a bound of the body's param-env
    /// bounds, and the bound's crate trait, for the one bound whose type
    /// is `ty`, or what `ty` refers to, as rustc's probe derefs the
    /// receiver, and whose trait gives `member` (or may: a trait whose
    /// members the build lists in part). `trait_path` narrows the bounds
    /// to its trait's.
    #[cfg(feature = "rust-import")]
    fn pathless_bound(
        &mut self,
        ty: &Ty,
        trait_path: Option<&str>,
        member: &str,
    ) -> Option<(Ty, ImmutableString)> {
        let bounds = self.param_env()?;
        let mut receiver = self.inference.resolve(ty);
        loop {
            if contains_inference(&receiver) || !pathless(&receiver) {
                return None;
            }
            let mut found = Vec::new();
            for (bounded, bound) in bounds.iter() {
                // std's traits are std's to select, never a crate's source.
                let Some(written) = bound.opaque_trait().filter(|written| {
                    !matches!(written.split("::").next(), Some("std" | "core" | "alloc"))
                }) else {
                    continue;
                };
                let bounded = Ty::from_resolved(bounded);
                if contains_inference(&bounded) || !self.unifies(&bounded, &receiver) {
                    continue;
                }
                let path = rawr_runtime::host::path::Path::parse(written).ok();
                let header = path
                    .as_ref()
                    .and_then(|path| self.models.host.trait_header(path));
                if let Some(trait_path) = trait_path
                    && written != trait_path
                    && header.is_none_or(|header| {
                        rawr_runtime::host::path::Path::parse(trait_path)
                            .ok()
                            .and_then(|path| self.models.host.trait_header(&path))
                            .is_none_or(|asked| asked.identity() != header.identity())
                    })
                {
                    continue;
                }
                let gives = header
                    .and_then(|header| header.methods())
                    .is_none_or(|methods| methods.iter().any(|name| name.as_str() == member));
                if gives && !found.iter().any(|(_, path)| path == written) {
                    found.push((bounded, ImmutableString::from(written)));
                }
            }
            match <[_; 1]>::try_from(found) {
                Ok([one]) => return Some(one),
                Err(found) if !found.is_empty() => return None,
                Err(_) => {}
            }
            receiver = match receiver {
                Ty::Reference { target, .. } => self.inference.resolve(&target),
                _ => return None,
            };
        }
    }
}

/// Whether no path names `ty`: a slice, an array, a tuple, a primitive,
/// rawr's string or a reference to one, as an impl's header writes `&'a
/// str`, `&[u8]`, `[T; 4]` or `(u8, u8)` for its self type. A reference
/// to a crate's or the program's type is that type's to answer, by its
/// own routes.
#[cfg(feature = "rust-import")]
fn pathless(ty: &Ty) -> bool {
    match ty {
        Ty::Reference { target, .. } => pathless(target),
        Ty::Unit
        | Ty::Never
        | Ty::Bool
        | Ty::Char
        | Ty::Int(_)
        | Ty::Float(_)
        | Ty::Str
        | Ty::UnsizedStr
        | Ty::Tuple(_) => true,
        Ty::Array { kind, .. } => {
            matches!(kind, sequence::Kind::Slice | sequence::Kind::Array(_))
        }
        _ => false,
    }
}
