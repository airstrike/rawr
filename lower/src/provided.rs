//! A crate trait's provided method whose signature can't cross, run from
//! the trait's own source where the impl rustc selects leaves it to the
//! trait (D1118, #2698), as iced's `Widget::overlay` is for a native
//! `Text`. The opened trait module holds each provided method the program
//! reaches as a generic function over the trait's `Self`
//! (`rawr_runtime::naming::provided`), and the call is that function's, given the
//! receiver as its method's receiver takes it.

use super::*;

impl<'a> Parser<'a> {
    /// `value.member(..)` of a type whose impl of a crate trait leaves the
    /// trait's provided `member` to it and has no item of it that crosses:
    /// the trait's own body, from its source. `Err(value)` back when no
    /// opened trait's provided method of the name is the type's, or more
    /// than one is.
    pub(super) fn provided_body_call(
        &mut self,
        value: ParsedExpr,
        member: &str,
        member_span: Span,
    ) -> Result<Result<ParsedExpr, ParsedExpr>, Error> {
        if !matches!(self.peek(), Token::LeftParen | Token::Unit) {
            return Ok(Err(value));
        }
        let receiver = match self.inference.resolve(&value.ty) {
            Ty::Reference { target, .. } => self.inference.resolve(&target),
            ty => ty,
        };
        let templates = self.provided_templates(member);
        let mut found = templates
            .into_iter()
            .filter(|(trait_path, _)| self.leaves_to_trait(&receiver, trait_path, member));
        let function = match (found.next(), found.next()) {
            (Some((_, function)), None) => function,
            #[cfg(feature = "rust-import")]
            (None, None) => match self.unopened_provided(&receiver, member, member_span) {
                Some(function) => function,
                None => return Ok(Err(value)),
            },
            _ => return Ok(Err(value)),
        };
        self.provided_template_call(value, function, member_span)
            .map(Ok)
    }

    /// `value.member(..)`, a call of `function`, a trait's template of its
    /// provided method (`naming::provided`) at `value`'s type, its
    /// arguments read next: the receiver its first argument, as the
    /// method's receiver takes it.
    pub(super) fn provided_template_call(
        &mut self,
        mut value: ParsedExpr,
        function: ScriptFunction,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let receiver = match self.inference.resolve(&value.ty) {
            Ty::Reference { target, .. } => self.inference.resolve(&target),
            ty => ty,
        };
        self.generic_argument_hints = self.provided_argument_hints(&function, &receiver);
        let (arguments, end) = self.parse_borrowing_arguments("method arguments")?;
        self.provided_receiver(&mut value, &function)?;
        let mut inputs = Vec::with_capacity(arguments.len() + 1);
        inputs.push(value);
        inputs.extend(arguments);
        self.pending_arguments = Some((inputs, end));
        let name = function.definition.name.text.clone();
        self.parse_script_call(name, Some(function), member_span)
    }

    /// The type each argument after the receiver of a call of the trait's
    /// template `function` is expected to have, its `Self` `receiver`'s
    /// type and its other parameters fresh: a closure argument takes the
    /// parameter types its bound gives, as `with_layer(bounds, |renderer|
    /// ..)` reads `renderer` as `&mut Self` at the receiver's type.
    fn provided_argument_hints(&mut self, function: &ScriptFunction, receiver: &Ty) -> Vec<Ty> {
        let substitution: BTreeMap<ImmutableString, Ty> = function
            .definition
            .generics
            .iter()
            .map(|generic| {
                let ty = if generic.name.text.as_str() == rawr_runtime::naming::SELF_TYPE {
                    receiver.clone()
                } else {
                    self.inference.fresh()
                };
                (generic.name.text.clone(), ty)
            })
            .collect();
        function
            .definition
            .parameters
            .iter()
            .skip(1)
            .map(|parameter| {
                super::generics::instantiate(&Ty::from_resolved(&parameter.ty), &substitution)
            })
            .collect()
    }

    /// The trait's template of the provided method `member` of the crate
    /// type `receiver`, whose impl of the trait leaves the member to it and
    /// whose build holds no item of it, where no opened module declares the
    /// template: the one the reveal declared for the call (`sourced_call`).
    /// Before the reveal, `None`, and the call is kept for it, which
    /// declares the trait's template (`naming::impl_member`, D1197.2), as
    /// `provided_function_call` keeps a call with no receiver. A crate type
    /// the compile runs from source is kept by its crate path, as
    /// iced_widget's `Scrollable::overlay` calls `overlay` on its private
    /// `overlay::menu::List`, whose impl of the resident `Widget` leaves
    /// it to the trait.
    #[cfg(feature = "rust-import")]
    fn unopened_provided(
        &mut self,
        receiver: &Ty,
        member: &str,
        member_span: Span,
    ) -> Option<ScriptFunction> {
        let written = match receiver {
            Ty::Host { .. } => receiver.spelled(&self.models, Spelling::Display),
            Ty::Script(..) => self.sourced_crate_type_path(receiver)?,
            _ => return None,
        };
        let at = member_span.start();
        if let Some(function) = self
            .sourced_call(at)
            .filter(|function| rawr_runtime::naming::is_provided(&function.definition.name.text))
        {
            return Some(function);
        }
        let host = self.models.host.clone();
        let candidates = host
            .traits_with_method(member)
            .iter()
            .filter_map(|identity| written_trait_path(&host, identity))
            .collect::<Vec<_>>();
        let mut leaving = Vec::new();
        for trait_path in candidates {
            if self.leaves_to_trait(receiver, &trait_path, member) {
                leaving.push(trait_path);
            }
        }
        let [trait_path] = leaving.as_slice() else {
            return None;
        };
        self.crate_sources.push((
            at,
            rawr_runtime::naming::impl_member(&written, trait_path, member).into(),
        ));
        None
    }

    /// The path from its crate of `ty`, a crate type a program module of
    /// its crate module declares (`naming::name`), as the compile runs it
    /// from source: `__rawr_source_iced_widget::overlay::menu::List`, its
    /// arguments left out, which select no other impl of a trait for it.
    /// `None` for any other type.
    #[cfg(feature = "rust-import")]
    fn sourced_crate_type_path(&self, ty: &Ty) -> Option<ImmutableString> {
        let id = ty.script()?;
        let key = self.models.definition(id).definition().key();
        let module = key
            .modules()
            .first()
            .filter(|module| rawr_runtime::naming::is_name(module))?;
        let mut path = rawr_runtime::naming::path_of(module)?;
        path.push(key.name());
        Some(path.join("::").into())
    }

    /// `<T as Trait>::member(..)` where the build holds no native item of
    /// the member at `self_ty`: the body rustc selects, from its source
    /// (D1197.2), as iced's `ComboBox::new` calls `<Theme as
    /// Catalog>::default_input()`. The impl for `self_ty` that writes the
    /// member gives it, as a function over its stand-in owner; one that
    /// leaves it to the trait gives the trait's default, its `Self` the
    /// written type, as rustc instantiates the default at `T`. Where the
    /// build's impl headers say the impl leaves it to the trait, the
    /// trait's template the program declares is called at once; otherwise
    /// the call is kept for the reveal, which finds the impl in the crate
    /// index (`naming::impl_member`) and declares what it selects. `None`
    /// while the program declares neither.
    #[cfg(feature = "rust-import")]
    pub(super) fn provided_function_call(
        &mut self,
        self_ty: &Ty,
        trait_path: &str,
        member: &str,
        member_span: Span,
    ) -> Result<Option<ParsedExpr>, Error> {
        if !matches!(self.peek(), Token::LeftParen | Token::Unit) {
            return Ok(None);
        }
        let at = member_span.start();
        let function = match self.sourced_call(at) {
            Some(function) => Some(function),
            None if self.leaves_to_trait(self_ty, trait_path, member) => {
                let known = self.trait_known_as(trait_path);
                let templates = self.provided_templates(member);
                let mut found = templates.into_iter().filter(|(bound, _)| {
                    bound == trait_path || self.trait_known_as(bound) == known
                });
                match (found.next(), found.next()) {
                    (Some((_, function)), None) => Some(function),
                    _ => None,
                }
            }
            None => None,
        };
        let Some(function) = function else {
            let written = self_ty.spelled(&self.models, Spelling::Display);
            self.crate_sources.push((
                at,
                rawr_runtime::naming::impl_member(&written, trait_path, member).into(),
            ));
            return Ok(None);
        };
        let name = function.definition.name.text.clone();
        // A trait's default takes `Self` as its first type parameter; an
        // impl's own member is a function over its owner already.
        if rawr_runtime::naming::is_provided(&name) {
            self.pending_turbofish = Some(vec![self_ty.clone()]);
            self.member_turbofish(&function);
        }
        self.parse_script_call(name, Some(function), member_span)
            .map(Some)
    }

    /// Whether the crate trait's provided `member` that `value`'s program
    /// type leaves to the trait names a projection of its `Self` in its
    /// signature, as canvas's `update(&self, state: &mut Self::State, ..)`:
    /// no class answers a projection at a program type (D1128.1), so the
    /// trait's body runs from source at the program's types (D1138.5).
    pub(super) fn provided_projects_self(&mut self, value: &ParsedExpr, member: &str) -> bool {
        let receiver = match self.inference.resolve(&value.ty) {
            Ty::Reference { target, .. } => self.inference.resolve(&target),
            ty => ty,
        };
        if !matches!(receiver, Ty::Script(..)) {
            return false;
        }
        let templates = self.provided_templates(member);
        let mut found = templates
            .into_iter()
            .filter(|(trait_path, _)| self.leaves_to_trait(&receiver, trait_path, member));
        let (Some((_, function)), None) = (found.next(), found.next()) else {
            return false;
        };
        let definition = &function.definition;
        definition
            .parameters
            .iter()
            .map(|parameter| &parameter.ty)
            .chain(definition.output.as_ref())
            .any(projects_self)
    }

    /// Each opened trait's provided method `member` as its function
    /// (`rawr_runtime::naming::provided`), with the trait's path, which bounds the
    /// function's `Self`.
    fn provided_templates(&self, member: &str) -> Vec<(ImmutableString, ScriptFunction)> {
        self.models
            .provided
            .iter()
            .filter_map(|key| self.models.functions_by_key.get(key))
            .filter_map(|function| {
                let bound = function
                    .definition
                    .generics
                    .iter()
                    .find(|parameter| {
                        parameter.name.text.as_str() == rawr_runtime::naming::SELF_TYPE
                    })?
                    .native_traits
                    .first()?;
                let trait_name = bound.rsplit("::").next()?;
                let written = rawr_runtime::naming::provided(trait_name, member);
                (function.definition.name.text.as_str() == written)
                    .then(|| (bound.clone(), function.clone()))
            })
            .collect()
    }

    /// Whether `ty`'s impl of the crate trait `trait_path` leaves its
    /// provided `member` to the trait: a crate type's impl that doesn't
    /// override it (`ImplHeader::defaulted`), or the program's own impl
    /// for a program type, which gave no method of the name.
    fn leaves_to_trait(&mut self, ty: &Ty, trait_path: &str, member: &str) -> bool {
        let Some(header) = rawr_runtime::host::path::Path::parse(trait_path)
            .ok()
            .and_then(|path| self.models.host.trait_header(&path))
            .cloned()
        else {
            return false;
        };
        match ty {
            Ty::Host { .. } => {
                let host = self.models.host.clone();
                host.owned_impl_headers(header.identity())
                    .filter(|(implementation, _)| {
                        implementation
                            .defaulted()
                            .iter()
                            .any(|name| name.as_str() == member)
                    })
                    .any(|(implementation, declaring)| {
                        let checkpoint = self.inference.checkpoint();
                        let arguments = header
                            .parameters()
                            .iter()
                            .map(|_| self.inference.fresh())
                            .collect::<Vec<_>>();
                        let fits = self
                            .apply_impl(implementation, ty, &arguments, declaring)
                            .is_some();
                        self.inference.rollback(checkpoint);
                        fits
                    })
            }
            Ty::Script(..) => {
                let Some(owner) = ty.script() else {
                    return false;
                };
                let known = self.trait_known_as(trait_path);
                self.models.script_impls.iter().any(|candidate| {
                    matches!(&candidate.owner, rawr_runtime::resolved::Type::Path(
                        rawr_runtime::resolved::Path {
                            target: rawr_runtime::resolved::Target::Script { definition, .. },
                            ..
                        }
                    ) if *definition == owner)
                        && known.is_some()
                        && self.trait_known_as(&candidate.path) == known
                })
            }
            // Rawr's string, whose trait impl for `&str` leaves it, as
            // iced's `impl Widget<..> for &str` leaves `overlay`.
            ty if ty.is_text() => {
                let host = self.models.host.clone();
                host.owned_impl_headers(header.identity())
                    .filter(|(implementation, _)| {
                        implementation
                            .defaulted()
                            .iter()
                            .any(|name| name.as_str() == member)
                    })
                    .any(|(implementation, declaring)| {
                        let checkpoint = self.inference.checkpoint();
                        let mut parameters = implementation
                            .parameters()
                            .iter()
                            .map(|name| (name.clone(), self.inference.fresh()))
                            .collect();
                        let text = self
                            .instantiate_host_type(
                                implementation.self_type(),
                                &mut parameters,
                                "impl",
                                Span::NONE,
                                declaring,
                                None,
                            )
                            .is_ok_and(|self_type| self.inference.resolve(&self_type).is_text());
                        self.inference.rollback(checkpoint);
                        text
                    })
            }
            _ => false,
        }
    }

    /// The function a piece declares for the member of a crate type's
    /// inherent impl (`rawr_runtime::naming::member`, D1187.3) that the
    /// call kept at `at` lowers to, as the verdict runs it from source
    /// (`sourced_at`).
    #[cfg(feature = "rust-import")]
    pub(super) fn sourced_member(&self, at: rawr_runtime::Position) -> Option<ScriptFunction> {
        self.sourced_call(at).filter(|function| {
            rawr_runtime::naming::member_of(&function.definition.name.text).is_some()
        })
    }

    /// `receiver.member(arguments)`, a call of `function`, the function a
    /// piece declares for a crate type's inherent method (D1187.3): the
    /// receiver its first argument, as its method's receiver takes it.
    #[cfg(feature = "rust-import")]
    pub(super) fn member_call(
        &mut self,
        mut receiver: ParsedExpr,
        function: ScriptFunction,
        (arguments, end): (Vec<ParsedExpr>, Position),
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        self.provided_receiver(&mut receiver, &function)?;
        self.member_turbofish(&function);
        let mut inputs = Vec::with_capacity(arguments.len() + 1);
        inputs.push(receiver);
        inputs.extend(arguments);
        self.pending_arguments = Some((inputs, end));
        let name = function.definition.name.text.clone();
        self.parse_script_call(name, Some(function), member_span)
    }

    /// The pending turbofish of a call of `function`, the function a piece
    /// declares for a crate type's inherent member (D1187.3), with a fresh
    /// type for each of its impl's parameters. A turbofish names the
    /// member's own parameters, which the function takes before its
    /// impl's (`member::Member`), and the impl's are the owner's, inferred
    /// from the call, as rustc reads `shell.publish::<U>(..)` at the
    /// shell's arguments (#2770).
    #[cfg(feature = "rust-import")]
    pub(super) fn member_turbofish(&mut self, function: &ScriptFunction) {
        let Some(turbofish) = &mut self.pending_turbofish else {
            return;
        };
        let impl_parameters = super::generics::written(&function.definition.generics)
            .count()
            .saturating_sub(turbofish.len());
        for _ in 0..impl_parameters {
            turbofish.push(self.inference.fresh());
        }
    }

    /// `value` as the first argument of the provided method `function`:
    /// borrowed for a `&self` or `&mut self` receiver, as a method call
    /// autorefs it, and taken for a `self` one, as a move or copy does.
    fn provided_receiver(
        &mut self,
        value: &mut ParsedExpr,
        function: &ScriptFunction,
    ) -> Result<(), Error> {
        let borrowed = match function
            .definition
            .parameters
            .first()
            .map(|input| &input.ty)
        {
            Some(rawr_runtime::resolved::Type::Reference { mutable, .. }) => Some(*mutable),
            _ => None,
        };
        let resolved = self.inference.resolve(&value.ty);
        match borrowed {
            Some(_) if matches!(resolved, Ty::Reference { .. }) => Ok(()),
            // `&mut place`, which the call stores back, as a `&mut`
            // argument written in place is.
            Some(true)
                if value.lvalue.is_some() || self.mutable_receiver_place(value).is_some() =>
            {
                if value.lvalue.is_none() {
                    value.lvalue = self.mutable_receiver_place(value);
                }
                let whole = value.span;
                if let Some(error) = self.immutable_borrow(value, whole) {
                    return Err(error);
                }
                let inner = self.may_hold_borrow(&resolved);
                let reference = borrows::is_reference(&resolved);
                let loan = self.flow().borrow(
                    value.span.start(),
                    value.span,
                    whole,
                    true,
                    inner,
                    reference,
                );
                self.reborrowed(loan);
                value.ty = Ty::Reference {
                    mutable: true,
                    target: Box::new(resolved),
                };
                Ok(())
            }
            Some(mutable) => {
                // A crate value's field lent mutably where it is
                // (`read_imported_field`): the function changes it there,
                // and nothing is stored back, as with a `&mut` temporary.
                if mutable && self.mutably_lent_fields.contains(value.source.as_str()) {
                    self.mutable_temporaries.insert(value.span);
                }
                self.borrow_receiver(value, mutable);
                Ok(())
            }
            None => self.move_local(value),
        }
    }
}

/// A path the program names the crate trait `identity` by: the first of
/// the facades' paths to it with no segment rawr writes (`__rawr..`), as
/// `events::layering::Layers` rather than one through its crate's hidden
/// module, else the trait's name, through a crate's segment, which the
/// crates' index resolves from the program's root too.
#[cfg(feature = "rust-import")]
fn written_trait_path(
    host: &rawr_runtime::host::Registry,
    identity: &[u8; 32],
) -> Option<ImmutableString> {
    host.trait_paths(identity)
        .iter()
        .map(ToString::to_string)
        .find(|path| {
            !path
                .split("::")
                .any(|segment| segment.starts_with("__rawr"))
        })
        .map(ImmutableString::from)
        .or_else(|| host.trait_name(identity))
}

/// Whether `ty` names a projection of the provided method's `Self`
/// (`rawr_runtime::naming::SELF_TYPE`), as `&mut Self::State` does.
fn projects_self(ty: &resolved::Type) -> bool {
    match ty {
        resolved::Type::Unit(_) => false,
        resolved::Type::Tuple { members, .. } => members.iter().any(projects_self),
        resolved::Type::Reference { target, .. } => projects_self(target),
        resolved::Type::Path(path) => {
            let own = match &path.target {
                resolved::Target::Projection(base, _) => {
                    matches!(&**base, resolved::Type::Path(base)
                        if base.name.as_str() == rawr_runtime::naming::SELF_TYPE)
                        || projects_self(base)
                }
                _ => false,
            };
            own || path.arguments.iter().any(|argument| match argument {
                resolved::Argument::Type(ty) => projects_self(ty),
                resolved::Argument::Lifetime(_) => false,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(name: &str, target: resolved::Target) -> resolved::Type {
        resolved::Type::Path(resolved::Path {
            name: name.into(),
            target,
            arguments: Box::default(),
            span: Span::NONE,
        })
    }

    fn mutable(target: resolved::Type) -> resolved::Type {
        resolved::Type::Reference {
            mutable: true,
            lifetime: None,
            target: Box::new(target),
            span: Span::NONE,
        }
    }

    #[test]
    fn a_provided_signature_projects_self_only_through_its_self_type() {
        let own = path(rawr_runtime::naming::SELF_TYPE, resolved::Target::Parameter);
        let state = path(
            "State",
            resolved::Target::Projection(Box::new(own), Some("Program".into())),
        );
        assert!(projects_self(&mutable(state)));
        let other = path(
            "State",
            resolved::Target::Projection(
                Box::new(path("T", resolved::Target::Parameter)),
                Some("Program".into()),
            ),
        );
        assert!(!projects_self(&mutable(other)));
        assert!(!projects_self(&path("Event", resolved::Target::Builtin)));
    }

    /// A lowering finds the functions that hold crate traits' provided
    /// methods once, so a method call reads those alone and never every
    /// function, as each opened module's thousands of bindings are
    /// (#2698).
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_lowering_keeps_the_provided_methods_apart_from_every_other_function() {
        let text = format!(
            "fn {}() {{}}\nfn __rawr_bind_1() {{}}\nfn other() {{}}\n",
            rawr_runtime::naming::provided("Widget", "overlay"),
        );
        let engine = rawr_runtime::Engine::new();
        let program =
            rawr_resolve::resolve(engine.parse_unit(&text).unwrap(), engine.host_registry())
                .unwrap();
        let runtime =
            rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
        let models = Models::new(
            &program,
            &Default::default(),
            runtime,
            engine.host_registry().share(),
            &engine,
        );
        let provided = models
            .provided
            .iter()
            .map(|key| {
                models.functions_by_key[key]
                    .definition
                    .name
                    .text
                    .to_string()
            })
            .collect::<Vec<_>>();
        assert_eq!(models.functions_by_key.len(), 3);
        assert_eq!(provided, ["__rawr_provided__Widget__overlay"]);
    }
}
