//! Trait resolution: the impl of a trait a type has, a receiver's method
//! in Rust's probe order, and the bounds of generic parameters and
//! associated types.

use super::*;

impl<'a> Parser<'a> {
    /// The tag a value of `ty` crosses with as an object of the crate's
    /// trait `trait_name` at `arguments` (D872), when an impl of the trait
    /// for `ty` itself, with no parameters of its own, is among the
    /// crate's: a number, `bool` or `char`, or a crate type with no
    /// parameters (`object::tag`). `None` otherwise.
    #[cfg(feature = "rust-import")]
    pub(super) fn native_implementor(
        &mut self,
        ty: &Ty,
        trait_name: &str,
        arguments: &[Ty],
    ) -> Option<String> {
        use rawr_import_vocabulary::classify::representability::convert::{Builtin, Type};
        if !arguments.is_empty() {
            return None;
        }
        let converted = match self.inference.resolve(ty) {
            Ty::Bool => Type::Builtin(Builtin::Bool),
            Ty::Char => Type::Builtin(Builtin::Char),
            Ty::Float(Float::F32) => Type::Builtin(Builtin::F32),
            Ty::Float(_) => Type::Builtin(Builtin::F64),
            Ty::Int(kind) => Type::Builtin(match kind {
                Int::I8 => Builtin::I8,
                Int::I16 => Builtin::I16,
                Int::I32 | Int::Var(_) => Builtin::I32,
                Int::I64 => Builtin::I64,
                Int::Isize => Builtin::Isize,
                Int::U8 => Builtin::U8,
                Int::U16 => Builtin::U16,
                Int::U32 => Builtin::U32,
                Int::U64 => Builtin::U64,
                Int::Usize => Builtin::Usize,
                Int::I128 | Int::U128 => return None,
            }),
            Ty::Host { proof, arguments } if arguments.is_empty() => Type::Nominal {
                definition: super::surface::host_surface_definition(&proof.definition)?,
                arguments: Box::default(),
            },
            Ty::Arguments => Type::Builtin(Builtin::Arguments),
            _ => return None,
        };
        let tag = rawr_import_vocabulary::classify::representability::object::tag(&converted)?;
        let path = rawr_runtime::host::path::Path::parse(trait_name).ok()?;
        let identity = self.models.host.trait_header(&path)?.identity();
        self.models
            .host
            .impl_headers(identity)
            .any(|header| {
                header.parameters().is_empty()
                    && header.arguments().is_empty()
                    && implementor_tag(header.self_type()).as_ref() == Some(&tag)
            })
            .then_some(tag)
    }

    /// The callable a function or closure fills the crate's trait
    /// `trait_name` at `arguments` as, when the crate implements the trait
    /// for every callable of one signature, as iced's `impl<T: Fn(Input,
    /// &Theme) -> Style> Highlighter<Input, Theme> for T` (#1981): the
    /// impl's `Fn` bound, each of the trait's parameters an argument or
    /// its default. `None` for a trait with no such impl.
    #[cfg(feature = "rust-import")]
    pub(super) fn native_trait_call(&mut self, trait_name: &str, arguments: &[Ty]) -> Option<Ty> {
        let path = rawr_runtime::host::path::Path::parse(trait_name).ok()?;
        let header = self.models.host.trait_header(&path)?.clone();
        let call = header.call()?;
        let owner = self.models.host.type_owner(trait_name).cloned();
        let mut parameters = BTreeMap::new();
        for (index, name) in header.parameters().iter().enumerate() {
            let ty = match arguments.get(index) {
                Some(ty) => ty.clone(),
                None => {
                    let default = header.defaults().get(index)?.as_ref()?;
                    self.instantiate_host_type(
                        default,
                        &mut parameters,
                        trait_name,
                        Span::NONE,
                        owner.as_ref(),
                        None,
                    )
                    .ok()?
                }
            };
            parameters.insert(name.clone(), ty);
        }
        self.instantiate_host_type(
            call,
            &mut parameters,
            trait_name,
            Span::NONE,
            owner.as_ref(),
            None,
        )
        .ok()
    }

    /// The associated types the crate's impls of each trait of
    /// `Models::native_projected` give a crate type, which a projection on
    /// a parameter is once the parameter is that type (`Inference::native`).
    /// An impl with parameters of its own gives none here. A parser set up
    /// over tables an earlier one read them from takes that one's reading,
    /// with the variables it took and what it asked of the program
    /// (`Models::native_associated`), as reading them again would give.
    #[cfg(feature = "rust-import")]
    pub(super) fn read_native_associated(&mut self) {
        let shared = Shared::clone(&self.models.native_associated);
        if let Some(Some(read)) = shared.get()
            && read.collecting == self.models.collecting
            && self.inference.untouched()
        {
            // Under test, and where `RAWR_KEPT_CHECK=1` asks, the parser
            // reads them again and must find what the earlier one did.
            if super::kept::checked() {
                self.read_native_impls();
                assert!(
                    *self.inference.native == *read.native && self.inference.next == read.next,
                    "a parser's reading of the crate impls' associated types differs from an \
                     earlier parser's over the same tables: a rawr bug"
                );
                return;
            }
            self.inference.native = Shared::clone(&read.native);
            self.inference.next = read.next;
            read.asked.iter().for_each(super::kept::Asking::again);
            return;
        }
        let untouched = self.inference.untouched();
        let asking = super::kept::Asking::begin();
        self.read_native_impls();
        let asked = asking.end();
        if untouched && self.inference.holds_variables_alone() {
            let _ = shared.set(Some(super::models::NativeAssociated {
                native: Shared::clone(&self.inference.native),
                next: self.inference.next,
                asked,
                collecting: self.models.collecting,
            }));
        }
    }

    /// [`Self::read_native_associated`]'s reading.
    #[cfg(feature = "rust-import")]
    fn read_native_impls(&mut self) {
        let traits = Shared::clone(&self.models.native_projected);
        let host = self.models.host.clone();
        for trait_name in traits.iter() {
            let Some(header) = rawr_runtime::host::path::Path::parse(trait_name.as_str())
                .ok()
                .and_then(|path| host.trait_header(&path))
            else {
                continue;
            };
            for (implementation, declaring) in host.owned_impl_headers(header.identity()) {
                if !implementation.parameters().is_empty() {
                    continue;
                }
                let mut parameters = BTreeMap::new();
                let mut at = |this: &mut Self, ty| {
                    this.instantiate_host_type(
                        ty,
                        &mut parameters,
                        "impl",
                        Span::NONE,
                        declaring,
                        None,
                    )
                    .ok()
                };
                let Some(this) = at(self, implementation.self_type()) else {
                    continue;
                };
                for (name, value) in implementation.associated().iter() {
                    let Some(value) = at(self, value) else {
                        continue;
                    };
                    // A boxed closure, as iced's `StyleFn<'a, Theme>`, is the
                    // `Box<dyn Fn(A) -> B>` the program's code writes.
                    let value = match value {
                        Ty::Callable { inputs, output, .. } => {
                            Ty::Boxed(Box::new(Ty::Fn { inputs, output }))
                        }
                        value => value,
                    };
                    Shared::make_mut(&mut self.inference.native)
                        .entry((trait_name.clone(), name.clone()))
                        .or_default()
                        .push((this.clone(), value));
                }
            }
        }
    }

    /// Fixes the open type parameters of `ty` by the one impl of the trait
    /// `identity` at `arguments` that fits it, then by that impl's
    /// where-clause bounds (D604). An impl for any type (`impl<T> Trait for
    /// T`) fits only when no impl for a named type does.
    #[cfg(feature = "rust-import")]
    pub(super) fn select_impl(
        &mut self,
        ty: &Ty,
        identity: [u8; 32],
        arguments: &[Ty],
        owner: Option<&rawr_runtime::host::facade::Dependency>,
        depth: usize,
    ) -> Result<(), Selection> {
        let ty = self.inference.resolve(ty);
        // An impl's bound `T: Fn(A..) -> R` is the callable of `A..` and
        // `R` (`surface::headers::call_bound`): a function's or closure's
        // signature fixes the impl's parameters in it, as rustc infers
        // `State` and `Message` of `impl<T: Fn(&mut State, Message) -> C>
        // UpdateFn<State, Message> for T` from the function `T` is.
        if identity == *rawr_import_vocabulary::surface::identity::callable().as_bytes() {
            let ty = self.known_by_written_output(ty);
            return match arguments {
                [call] if !matches!(ty, Ty::Infer(_)) && !self.unify_type(call, &ty) => {
                    Err(Selection::None(ty.name(&self.models).to_string()))
                }
                _ => Ok(()),
            };
        }
        // A script type's own impl of the trait, which fixes what it can
        // and is compiled for the use (D629). Otherwise a crate's blanket
        // impl may lead to the script's own impl of another trait.
        if matches!(ty, Ty::Script(..))
            && self.select_script_impl(&ty, identity, arguments).is_some()
        {
            return Ok(());
        }
        if let Some(selected) = self.select_stand_in(&ty, identity, arguments) {
            return selected;
        }
        let open = contains_inference(&ty)
            || arguments
                .iter()
                .any(|argument| contains_inference(&self.inference.resolve(argument)));
        // A bare variable has nothing to select by; the caller's check
        // reports it if it stays open. A closed type that holds a script
        // type is followed for the script impls its bounds use.
        let script = mentions_script(&ty);
        if (!open && !script) || matches!(ty, Ty::Infer(_)) || depth > 32 {
            return Ok(());
        }
        // One impl reached through several of a crate's paths is one impl,
        // as iced's blanket `impl<T: core::Widget> Widget for T` is. Each
        // names its types as the facade that declares it has them, as a
        // game's impl of iced's `Widget` for its own opaque type (#1804).
        let host = self.models.host.clone();
        let mut headers = Vec::new();
        for (header, declaring) in host.owned_impl_headers(identity) {
            if !headers.iter().any(|(kept, _)| *kept == header) {
                headers.push((header, declaring.or(owner)));
            }
        }
        let mut named = Vec::new();
        let mut blanket = Vec::new();
        for (index, &(header, declaring)) in headers.iter().enumerate() {
            let checkpoint = self.inference.checkpoint();
            let fits = self.apply_impl(header, &ty, arguments, declaring).is_some();
            self.inference.rollback(checkpoint);
            if fits {
                if matches!(
                    header.self_type().shape(),
                    rawr_runtime::host::type_ref::Shape::Parameter(_)
                ) {
                    blanket.push(index);
                } else {
                    named.push(index);
                }
            }
        }
        let chosen = match (named.as_slice(), blanket.as_slice()) {
            ([index], _) | ([], [index]) => *index,
            // Nothing open is rustc's to prove.
            _ if !open => return Ok(()),
            ([], []) => return Err(Selection::None(ty.name(&self.models).to_string())),
            _ => return Err(Selection::Many(ty.name(&self.models).to_string())),
        };
        let checkpoint = self.inference.checkpoint();
        let (header, declaring) = headers[chosen];
        let Some(mut bounds) = self.apply_impl(header, &ty, arguments, declaring) else {
            self.inference.rollback(checkpoint);
            return Err(Selection::None(ty.name(&self.models).to_string()));
        };
        self.inference.commit(checkpoint);
        // A bound on a bare variable waits for one that fixes it. The impl
        // is chosen by its self type and the trait's arguments alone, as
        // rustc selects one, and its where-clause bounds are obligations
        // it proves afterwards: a bound no header fits, as iced's `W:
        // Widget<..>` for a `&str` content whose impl the facade can't
        // write, fixes nothing more and leaves the impl chosen.
        for _ in 0..2 {
            for (bounded, trait_identity, bound_arguments) in &bounds.traits {
                // A value known by the `impl Trait` its function's output
                // writes is known by that bound alone, as rustc proves the
                // opaque type's bounds: `W: Widget<Message, Theme,
                // Renderer>` of a view written `-> impl Widget<Message>`
                // takes the trait's defaults.
                let resolved = self.inference.resolve(bounded);
                if matches!(resolved, Ty::Infer(_))
                    && self
                        .opaque_values
                        .iter()
                        .any(|value| self.inference.resolve(&value.value) == resolved)
                {
                    self.take_opaque_arguments(&resolved, *trait_identity, bound_arguments, &[]);
                    continue;
                }
                let checkpoint = self.inference.checkpoint();
                match self.select_impl(bounded, *trait_identity, bound_arguments, owner, depth + 1)
                {
                    Ok(()) => self.inference.commit(checkpoint),
                    Err(_) => self.inference.rollback(checkpoint),
                }
            }
            // A bound the others fixed the type of fixes its associated
            // type in turn.
            bounds.projections = self
                .project_impl(std::mem::take(&mut bounds.projections))
                .unwrap_or_default();
        }
        // One whose type a later use fixes waits for it.
        self.inference.projections.extend(bounds.projections);
        Ok(())
    }

    /// The runner's stand-in of a trait at its arguments, a program
    /// callable's output crossing at its bound (D1200.1), implements that
    /// trait at those arguments alone, as rustc proves `W: Widget<Message,
    /// Theme, Renderer>` of the stand-in's own impl: the trait's arguments
    /// are the object's, which fixes the theme and renderer a crate's
    /// `application(.., view)` leaves open. `None` for any other type or
    /// trait.
    #[cfg(feature = "rust-import")]
    fn select_stand_in(
        &mut self,
        ty: &Ty,
        identity: [u8; 32],
        arguments: &[Ty],
    ) -> Option<Result<(), Selection>> {
        let object = match ty {
            Ty::Boxed(object) => self.inference.resolve(object),
            ty => ty.clone(),
        };
        let Ty::Dyn(trait_name, bindings, super::ty::Auto::StandIn) = &object else {
            return None;
        };
        let header = rawr_runtime::host::path::Path::parse(trait_name)
            .ok()
            .and_then(|path| self.models.host.trait_header(&path).cloned())?;
        if header.identity() != identity {
            return None;
        }
        let given = super::generics::dyn_arguments(bindings);
        if given.len() != arguments.len() {
            return Some(Err(Selection::None(object.name(&self.models).to_string())));
        }
        let checkpoint = self.inference.checkpoint();
        for (given, argument) in given.iter().zip(arguments) {
            if !self.unify_type(given, argument) {
                self.inference.rollback(checkpoint);
                return Some(Err(Selection::None(object.name(&self.models).to_string())));
            }
        }
        self.inference.commit(checkpoint);
        Some(Ok(()))
    }

    /// `ty`, a program function's value whose output its signature writes
    /// `impl Trait`, as `Counter::view` passed where a crate's `T:
    /// Fn(&State) -> W` is asked: its output, whatever its body reveals,
    /// is a fresh type known by that bound alone (`opaque_values`), as
    /// rustc knows the opaque type, so the bound's arguments fix what the
    /// impl's where-clause leaves open.
    #[cfg(feature = "rust-import")]
    fn known_by_written_output(&mut self, ty: Ty) -> Ty {
        let Ty::FnItem {
            key,
            inputs,
            output,
        } = ty
        else {
            return ty;
        };
        let written = self
            .path_outputs
            .get(&*key)
            .filter(|written| written.opaque_trait().is_some())
            .cloned();
        let output = match written {
            Some(written) => {
                let fresh = self.inference.fresh();
                self.opaque_values.push(super::host_signature::OpaqueValue {
                    value: fresh.clone(),
                    written,
                    substitution: BTreeMap::new(),
                });
                Box::new(fresh)
            }
            None => output,
        };
        Ty::FnItem {
            key,
            inputs,
            output,
        }
    }

    /// The one script impl of the crate trait `identity` that fits the
    /// script type `ty` at `arguments`, applied: its parameters and what it
    /// fixes of `arguments` are bound, as rustc selects a program's own impl
    /// of a crate's trait. The use is recorded, so an impl whose parameters
    /// touch a crate's types is compiled for it (D629), as at a type that
    /// holds a crate's opaque type, which the runner names by a name of its
    /// own. `None` when none fits, or more than one.
    #[cfg(feature = "rust-import")]
    pub(super) fn select_script_impl(
        &mut self,
        ty: &Ty,
        identity: [u8; 32],
        arguments: &[Ty],
    ) -> Option<()> {
        let Ty::Script(definition, _) = self.inference.resolve(ty) else {
            return None;
        };
        let candidates = self
            .models
            .script_impls
            .iter()
            .filter(|candidate| {
                matches!(&candidate.owner, resolved::Type::Path(resolved::Path {
                    target: resolved::Target::Script { definition: owner, .. },
                    ..
                }) if *owner == definition)
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut fits = Vec::new();
        for candidate in candidates {
            let checkpoint = self.inference.checkpoint();
            let fit = self
                .apply_script_impl(&candidate, ty, identity, arguments)
                .is_some();
            self.inference.rollback(checkpoint);
            if fit {
                fits.push(candidate);
            }
        }
        let [chosen] = fits.as_slice() else {
            return None;
        };
        let checkpoint = self.inference.checkpoint();
        let Some((types, full)) = self.apply_script_impl(chosen, ty, identity, arguments) else {
            self.inference.rollback(checkpoint);
            return None;
        };
        self.inference.commit(checkpoint);
        // The impl's own bounds fix what the trait's arguments leave open,
        // as `W: Widget<Message, Theme, Renderer>` of iced's `impl Widget
        // for Container<'_, W, Theme>` gives its content's `Theme` the
        // container's, by the content's impl (D604).
        let substitution = types.iter().cloned().collect::<BTreeMap<_, _>>();
        for (name, bound) in chosen.crate_bounds.iter() {
            if let Some(bounded) = substitution.get(name) {
                let _ = self.fix_opaque_in(bound, bounded, &substitution);
            }
        }
        self.impl_uses.push((chosen.index, types, full));
        // The runner's impl at this instance needs the trait's supertraits'
        // at it too, as rustc proves `Container<W>: Meta` for iced's `impl
        // Widget for Container<W>`: each is selected for the same type.
        let supertraits = self
            .models
            .host
            .trait_paths(&identity)
            .iter()
            .find_map(|path| self.models.host.trait_header(path)?.object().cloned())
            .unwrap_or_default();
        for (_, supertrait) in supertraits.iter() {
            let Some(header) = self
                .models
                .host
                .trait_paths(supertrait)
                .iter()
                .find_map(|path| self.models.host.trait_header(path).cloned())
            else {
                continue;
            };
            let arguments = header
                .parameters()
                .iter()
                .map(|_| self.inference.fresh())
                .collect::<Vec<_>>();
            let checkpoint = self.inference.checkpoint();
            match self.select_script_impl(ty, header.identity(), &arguments) {
                Some(()) => self.inference.commit(checkpoint),
                None => self.inference.rollback(checkpoint),
            }
        }
        Some(())
    }

    /// `script` at fresh variables, unified with `ty` and `arguments`, the
    /// trait's defaults filling the arguments its header leaves out: its
    /// parameters' types and the trait's arguments, or `None` when it
    /// doesn't fit or isn't of the trait `identity`.
    #[cfg(feature = "rust-import")]
    pub(super) fn apply_script_impl(
        &mut self,
        script: &ScriptTraitImpl,
        ty: &Ty,
        identity: [u8; 32],
        arguments: &[Ty],
    ) -> Option<(Vec<(ImmutableString, Ty)>, UseArguments)> {
        let path = rawr_runtime::host::path::Path::parse(script.path.as_str()).ok()?;
        let header = self.models.host.trait_header(&path).cloned()?;
        if header.identity() != identity || header.parameters().len() != arguments.len() {
            return None;
        }
        let substitution = script
            .generics
            .iter()
            .map(|name| (name.clone(), self.inference.fresh()))
            .collect::<BTreeMap<_, _>>();
        let owner = instantiate(&Ty::from_resolved(&script.owner), &substitution);
        if !self.unify_type(&owner, ty) {
            return None;
        }
        let trait_owner = self.models.host.type_owner(&script.path).cloned();
        let mut parameters = BTreeMap::new();
        let mut full = Vec::with_capacity(header.parameters().len());
        for (index, name) in header.parameters().iter().enumerate() {
            let argument = match script.arguments.get(index) {
                Some(written) => instantiate(&Ty::from_resolved(written), &substitution),
                None => match header.defaults().get(index).and_then(Option::as_ref) {
                    Some(default) => self
                        .instantiate_host_type(
                            default,
                            &mut parameters,
                            &script.path,
                            Span::NONE,
                            trait_owner.as_ref(),
                            None,
                        )
                        .ok()?,
                    None => self.inference.fresh(),
                },
            };
            parameters.insert(name.clone(), argument.clone());
            full.push(argument);
        }
        for (written, argument) in full.iter().zip(arguments) {
            if !self.unify_type(written, argument) {
                return None;
            }
        }
        let types = script
            .generics
            .iter()
            .map(|name| (name.clone(), substitution[name].clone()))
            .collect();
        Some((types, full))
    }

    /// `arguments` from `start` on unified with the defaults of the crate
    /// trait `identity`, its parameters in them at `arguments`, as rustc
    /// reads a bound written `impl Widget<Message>`. `None` when one has
    /// no default, or its default doesn't fit.
    #[cfg(feature = "rust-import")]
    fn unify_trait_defaults(
        &mut self,
        identity: [u8; 32],
        start: usize,
        arguments: &[Ty],
    ) -> Option<()> {
        let host = self.models.host.clone();
        let name = host.trait_name(&identity)?;
        let header =
            host.trait_header(&rawr_runtime::host::path::Path::parse(name.as_str()).ok()?)?;
        if header.parameters().len() != arguments.len() {
            return None;
        }
        let owner = host.type_owner(&name);
        let mut parameters = header
            .parameters()
            .iter()
            .cloned()
            .zip(arguments.iter().cloned())
            .collect::<BTreeMap<_, _>>();
        for (default, argument) in header.defaults().iter().zip(arguments).skip(start) {
            let default = self
                .instantiate_host_type(
                    default.as_ref()?,
                    &mut parameters,
                    &name,
                    Span::NONE,
                    owner,
                    None,
                )
                .ok()?;
            if !self.unify_type(&default, argument) {
                return None;
            }
        }
        Some(())
    }

    /// `header` at fresh variables, unified with `ty` and `arguments`: its
    /// where-clause bounds at those variables, or `None` when it doesn't fit.
    #[cfg(feature = "rust-import")]
    pub(super) fn apply_impl(
        &mut self,
        header: &rawr_runtime::host::facade::ImplHeader,
        ty: &Ty,
        arguments: &[Ty],
        owner: Option<&rawr_runtime::host::facade::Dependency>,
    ) -> Option<ImplBounds> {
        // A header may leave out the trait's defaulted arguments its
        // facade can't write; they are the trait's defaults (#1804).
        if header.arguments().len() > arguments.len() {
            return None;
        }
        let mut parameters = BTreeMap::new();
        let pattern = self
            .instantiate_host_type(
                header.self_type(),
                &mut parameters,
                "impl",
                Span::NONE,
                owner,
                None,
            )
            .ok()?;
        if !self.unify_type(&pattern, ty) {
            return None;
        }
        for (written, argument) in header.arguments().iter().zip(arguments) {
            let written = self
                .instantiate_host_type(written, &mut parameters, "impl", Span::NONE, owner, None)
                .ok()?;
            if !self.unify_type(&written, argument) {
                return None;
            }
        }
        if header.arguments().len() < arguments.len() {
            self.unify_trait_defaults(
                header.trait_identity(),
                header.arguments().len(),
                arguments,
            )?;
        }
        let traits = header
            .bounds()
            .iter()
            .map(|bound| {
                let bounded = self
                    .instantiate_host_type(
                        bound.ty(),
                        &mut parameters,
                        "impl",
                        Span::NONE,
                        owner,
                        None,
                    )
                    .ok()?;
                let arguments = bound
                    .arguments()
                    .iter()
                    .map(|argument| {
                        self.instantiate_host_type(
                            argument,
                            &mut parameters,
                            "impl",
                            Span::NONE,
                            owner,
                            None,
                        )
                        .ok()
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some((bounded, bound.trait_identity(), arguments))
            })
            .collect::<Option<Vec<_>>>()?;
        // A case names no parameter of the impl's.
        let at_case = |this: &mut Self, ty| {
            this.instantiate_host_type(ty, &mut BTreeMap::new(), "impl", Span::NONE, owner, None)
                .ok()
        };
        let mut projections = Vec::with_capacity(header.projections().len());
        for projection in header.projections().iter() {
            let mut at = |ty| {
                self.instantiate_host_type(ty, &mut parameters, "impl", Span::NONE, owner, None)
                    .ok()
            };
            let (Some(ty), Some(value)) = (at(projection.ty()), at(projection.value())) else {
                return None;
            };
            let cases = projection
                .cases()
                .iter()
                .filter_map(|(this, at)| {
                    Some((at_case(self, this)?, at_case(self, at)?, Vec::new()))
                })
                .collect();
            projections.push(ImplProjection {
                ty,
                value,
                cases,
                associated: None,
            });
        }
        let projections = self.project_impl(projections)?;
        Some(ImplBounds {
            traits,
            projections,
        })
    }

    /// Each of an impl's bounds `<ty as Trait>::Name == value` whose `ty`
    /// is known fixes `value` to the associated type the crate's impls give
    /// `ty`, as rustc's projection does: the bounds still open. `None` when
    /// one contradicts: `ty` is a case whose associated type `value` can't
    /// be, so the impl doesn't apply (rustc's E0271).
    #[cfg(feature = "rust-import")]
    pub(super) fn project_impl(
        &mut self,
        projections: Vec<ImplProjection>,
    ) -> Option<Vec<ImplProjection>> {
        let mut open = Vec::new();
        for projection in projections {
            let ty = self.inference.resolve(&projection.ty);
            // An opaque type gives the associated type from its own bound,
            // as `impl SomeTrait<Out = u32>` gives `Out`, whatever of its
            // arguments is still open.
            if let Some((identity, name)) = &projection.associated
                && let Ty::Host { proof, arguments } = &ty
                && let Some(given) = proof
                    .definition
                    .associated(identity, name)
                    .and_then(|position| arguments.get(position))
            {
                if !self.unify_type(given, &projection.value) {
                    return None;
                }
                continue;
            }
            if contains_inference(&ty) {
                open.push(projection);
                continue;
            }
            let ImplProjection { value, cases, .. } = projection;
            for (this, given, bounds) in cases {
                let checkpoint = self.inference.checkpoint();
                if !self.unify_type(&this, &ty) {
                    self.inference.rollback(checkpoint);
                    continue;
                }
                if !self.unify_type(&given, &value) {
                    self.inference.rollback(checkpoint);
                    return None;
                }
                self.inference.commit(checkpoint);
                // The impl's bounds fix what it gives, as its parameter's
                // associated type fixes a forwarded one.
                open.extend(self.project_impl(bounds)?);
                break;
            }
        }
        Some(open)
    }

    /// Each pending impl bound `<ty as Trait>::Name == value` (`Inference::
    /// projections`) whose `ty` is known by now fixes its `value`, until
    /// none does more.
    #[cfg(feature = "rust-import")]
    pub(super) fn finish_projections(&mut self) {
        loop {
            let pending = std::mem::take(&mut self.inference.projections);
            let count = pending.len();
            let open = self.project_impl(pending).unwrap_or_default();
            let settled = open.len() == count;
            self.inference.projections.extend(open);
            if settled {
                break;
            }
        }
    }

    /// The method `member` of the script type `owner`: inherent first, then
    /// trait functions; in a trait's default body, that trait's own function.
    pub(super) fn receiver_method(
        &self,
        owner: type_def::Id,
        member: &str,
    ) -> Option<method::Definition> {
        if let Some((default_owner, trait_name)) = &self.default_trait
            && *default_owner == owner
            && let Some(definition) =
                self.models
                    .trait_functions(owner, member)
                    .and_then(|definitions| {
                        definitions.iter().find(|definition| {
                            definition.trait_name() == Some(trait_name)
                                && instance_text(definition.trait_arguments()) == self.impl_instance
                        })
                    })
        {
            return Some(definition.clone());
        }
        // A supertrait's function, as a generic `Self: Shape` sees it, before
        // an inherent function of the owner.
        if let Some((default_owner, trait_name)) = &self.default_trait
            && *default_owner == owner
            && let Some(definitions) = self.models.trait_functions(owner, member)
            && let Some(definition) =
                supertraits(&self.models, trait_name)
                    .iter()
                    .find_map(|parent| {
                        // A generic supertrait's instance is the one the
                        // trait names, through this impl's arguments
                        // (`Convert<i64>` in `impl Both<i64> for C`).
                        let expected = self.supertrait_instances(trait_name, parent);
                        definitions
                            .iter()
                            .filter(|definition| definition.trait_name() == Some(parent))
                            .find(|definition| {
                                expected.is_empty()
                                    || expected.iter().any(|arguments| {
                                        definition
                                            .trait_arguments()
                                            .iter()
                                            .map(Ty::from_resolved)
                                            .eq(arguments.iter().cloned())
                                    })
                            })
                            .or_else(|| {
                                definitions
                                    .iter()
                                    .find(|definition| definition.trait_name() == Some(parent))
                            })
                    })
        {
            return Some(definition.clone());
        }
        self.models
            .method(owner, member)
            .or_else(|| self.scoped_trait_method(owner, member))
            .cloned()
    }

    /// The one trait function `member` of `owner` whose trait is in scope,
    /// where traits out of scope have it too: `line.size()` with `b::*`
    /// imported and `a::Size` not, as rustc's probe passes `a::Size` by.
    fn scoped_trait_method(
        &self,
        owner: type_def::Id,
        member: &str,
    ) -> Option<&method::Definition> {
        let mut scoped = self
            .models
            .trait_functions(owner, member)?
            .iter()
            .filter(|definition| self.trait_in_scope(definition));
        let definition = scoped.next()?;
        scoped.next().is_none().then_some(definition)
    }

    /// rustc's E0034 for `value.member(..)` on `receiver`, of `owner`, where
    /// two traits in scope give `member` at the first step of the probe that
    /// finds it, and no inherent function comes at that step or before. A
    /// std trait counts as in scope everywhere here (`trait_in_scope`), so
    /// only the program's and crates' traits are weighed: `self.0.fmt(f)`
    /// in an `impl Display` is not ambiguous with `Debug`'s, as rustc has
    /// only the impl's trait in scope there.
    pub(super) fn ambiguous_method(
        &self,
        owner: type_def::Id,
        member: &str,
        receiver: &Ty,
        member_span: Span,
    ) -> Option<Error> {
        let receiver = self.inference.resolve(receiver);
        let rank = |definition: &method::Definition| {
            definition
                .receiver()
                .map(|mode| probe_rank(&receiver, mode))
        };
        let scoped = self
            .models
            .trait_functions(owner, member)?
            .iter()
            .filter(|definition| self.trait_in_scope(definition))
            .filter(|definition| {
                definition
                    .trait_name()
                    .is_some_and(|name| !self.scoped_everywhere(name))
            })
            .filter_map(|definition| Some((rank(definition)?, definition)))
            .collect::<Vec<_>>();
        let first = scoped.iter().map(|(rank, _)| *rank).min()?;
        let inherent = self
            .models
            .methods
            .get(&(owner, member.into()))
            .filter(|inherent| self.models.sees(inherent))
            .and_then(rank);
        if inherent.is_some_and(|inherent| inherent <= first) {
            return None;
        }
        let traits = scoped
            .iter()
            .filter(|(rank, _)| *rank == first)
            .filter_map(|(_, definition)| definition.trait_name())
            .collect::<BTreeSet<_>>();
        (traits.len() > 1).then(|| Error::StdPath {
            code: "E0034",
            message: "multiple applicable items in scope".into(),
            label: Some(format!("multiple `{member}` found").into()),
            note: None,
            reference: Span::new(member_span.start(), text_end(member_span.start(), member)),
        })
    }

    /// Whether `trait_in_scope` counts the trait `name` in scope
    /// everywhere, as it does std's.
    fn scoped_everywhere(&self, name: &str) -> bool {
        self.models.runs(name)
            || self
                .models
                .traits
                .get(name)
                .is_some_and(|(_, declared)| declared.std.is_some())
    }

    /// `receiver_method` in Rust's probe order for a receiver of type
    /// `receiver`: a trait function found at an earlier step than the
    /// inherent one comes first (`self` on a value before `&self`).
    pub(super) fn probed_method(
        &self,
        owner: type_def::Id,
        member: &str,
        receiver: &Ty,
    ) -> Option<method::Definition> {
        let found = self.receiver_method(owner, member);
        let receiver = self.inference.resolve(receiver);
        let rank = |definition: &method::Definition| {
            definition
                .receiver()
                .map(|mode| probe_rank(&receiver, mode))
        };
        let Some(inherent) = found
            .as_ref()
            .filter(|definition| definition.trait_name().is_none())
            .and_then(rank)
        else {
            return found;
        };
        self.models
            .trait_functions(owner, member)
            .and_then(|definitions| {
                definitions
                    .iter()
                    .filter(|definition| self.trait_in_scope(definition))
                    .filter_map(|definition| Some((rank(definition)?, definition)))
                    .min_by_key(|(rank, _)| *rank)
            })
            .filter(|(rank, _)| *rank < inherent)
            .map(|(_, definition)| definition.clone())
            .or(found)
    }

    /// The trait function `member` of `owner`'s impl whose Self type is
    /// `self_ty`'s (through its references), as rustc selects the impl by
    /// the full Self type: `f32`'s `half` beside `f64`'s, which share one
    /// impl owner and one runtime type, or `Foo<i32>`'s `describe` beside
    /// `Foo<i64>`'s. Where an unsuffixed literal fits both, its fallback
    /// kind selects one. `None` where the impls have one Self type, or the
    /// type fits other than one.
    pub(super) fn self_typed_function(
        &mut self,
        owner: type_def::Id,
        member: &str,
        self_ty: &Ty,
    ) -> Option<method::Definition> {
        let definitions = self.models.trait_functions(owner, member)?.to_vec();
        let selves = definitions
            .iter()
            .map(|definition| impl_self_ty(definition, &BTreeMap::new()).name(&self.models))
            .collect::<BTreeSet<_>>();
        if selves.len() < 2 && !for_references(&definitions) {
            return None;
        }
        self.fitting_impl(definitions, self_ty)
    }

    /// The trait function `member` of `owner` that a method call on a
    /// receiver of type `receiver` reaches, where one of its impls is for a
    /// reference (`impl Describe for &Point` beside `Point`'s), as rustc's
    /// probe finds it: each type of the receiver's autoderef in turn, by
    /// value, then borrowed, then mutably borrowed, is the method's
    /// receiver type of the first impl that takes it. `None` where no impl
    /// is for a reference, which `self_typed_function` selects among, or
    /// where none takes the receiver.
    pub(super) fn probed_reference_function(
        &mut self,
        owner: type_def::Id,
        member: &str,
        receiver: &Ty,
    ) -> Option<method::Definition> {
        let definitions = self.models.trait_functions(owner, member)?.to_vec();
        if !for_references(&definitions) {
            return None;
        }
        let mut step = self.inference.resolve(receiver);
        loop {
            let borrowed = |mutable| Ty::Reference {
                mutable,
                target: Box::new(step.clone()),
            };
            for adjusted in [step.clone(), borrowed(false), borrowed(true)] {
                let fitting = definitions
                    .iter()
                    .filter(|definition| self.takes_receiver(definition, &adjusted))
                    .cloned()
                    .collect::<Vec<_>>();
                match &fitting[..] {
                    [] => continue,
                    [definition] => return Some(definition.clone()),
                    // `Foo { value: 1 }` of `Foo<i32>` and `Foo<i64>`.
                    _ => {
                        let fallback = super::generics::substitute(&adjusted, &literal_fallback);
                        let mut fitting = fitting
                            .into_iter()
                            .filter(|definition| self.takes_receiver(definition, &fallback));
                        return match (fitting.next(), fitting.next()) {
                            (Some(definition), None) => Some(definition),
                            _ => None,
                        };
                    }
                }
            }
            step = match step {
                Ty::Reference { target, .. } | Ty::Boxed(target) => self.inference.resolve(&target),
                _ => return None,
            };
        }
    }

    /// Whether `definition`'s method, of its impl at any of its
    /// parameters, takes a receiver of type `receiver`: `&Self` of `&self`.
    fn takes_receiver(&mut self, definition: &method::Definition, receiver: &Ty) -> bool {
        let probe = definition
            .generics()
            .iter()
            .map(|generic| (generic.name.text.clone(), self.inference.fresh()))
            .collect();
        let self_ty = impl_self_ty(definition, &probe);
        let takes = match definition.receiver() {
            Some(rawr_runtime::receiver::Mode::Shared) => Ty::Reference {
                mutable: false,
                target: Box::new(self_ty),
            },
            Some(rawr_runtime::receiver::Mode::Mutable) => Ty::Reference {
                mutable: true,
                target: Box::new(self_ty),
            },
            Some(rawr_runtime::receiver::Mode::Owned) | None => self_ty,
        };
        self.unifies(&takes, receiver)
    }

    /// The one of `definitions` whose impl's Self type is `self_ty`'s, as
    /// rustc selects it: through its references, unless one of them is
    /// for a reference.
    pub(super) fn fitting_impl(
        &mut self,
        definitions: Vec<method::Definition>,
        self_ty: &Ty,
    ) -> Option<method::Definition> {
        let self_ty = self.impl_self_of(&definitions, self_ty);
        let fitting = self.fitting_impls(definitions, &self_ty);
        if let [definition] = &fitting[..] {
            return Some(definition.clone());
        }
        // `Foo { value: 1 }` of `Foo<i32>` and `Foo<i64>`: the literal is
        // an `i32`, as rustc's fallback makes it before it selects.
        let fallback = super::generics::substitute(&self_ty, &literal_fallback);
        if fallback == self_ty {
            return None;
        }
        match &self.fitting_impls(fitting, &fallback)[..] {
            [definition] => Some(definition.clone()),
            _ => None,
        }
    }

    /// The inherent function `member` of `owner` whose impl's Self type is
    /// `self_ty`'s (through its references), of two impls for its instances
    /// that each give it (`Models::self_typed_methods`): `Foo<i32>`'s
    /// `name` beside `Foo<i64>`'s. `self_ty` is `None` for a path that
    /// writes no arguments (`Foo::make()`). rustc's E0034 where both fit,
    /// as an unsuffixed literal's type does, and the first where none does,
    /// which the call's types then refuse. `None` where one impl gives it.
    pub(super) fn self_typed_method(
        &mut self,
        owner: type_def::Id,
        member: &str,
        self_ty: Option<&Ty>,
        member_span: Span,
    ) -> Result<Option<method::Definition>, Error> {
        let Some(definitions) = self.models.self_typed_methods.get(&(owner, member.into())) else {
            return Ok(None);
        };
        let definitions = definitions.to_vec();
        let first = definitions[0].clone();
        let fitting = match self_ty {
            Some(self_ty) => {
                let self_ty = self.unreferenced(self_ty);
                self.fitting_impls(definitions, &self_ty)
            }
            None => definitions,
        };
        match &fitting[..] {
            [] => Ok(Some(first)),
            [definition] => Ok(Some(definition.clone())),
            _ => Err(Error::StdPath {
                code: "E0034",
                message: "multiple applicable items in scope".into(),
                label: Some(format!("multiple `{member}` found").into()),
                note: None,
                reference: Span::new(member_span.start(), text_end(member_span.start(), member)),
            }),
        }
    }

    /// The Self type of `definitions`' impls that `ty` is: `ty` through
    /// its references, unless one of them is for a reference.
    pub(super) fn impl_self_of(&self, definitions: &[method::Definition], ty: &Ty) -> Ty {
        if for_references(definitions) {
            self.inference.resolve(ty)
        } else {
            self.unreferenced(ty)
        }
    }

    /// `ty` through its references.
    pub(super) fn unreferenced(&self, ty: &Ty) -> Ty {
        let mut ty = self.inference.resolve(ty);
        while let Ty::Reference { target, .. } = ty {
            ty = self.inference.resolve(&target);
        }
        ty
    }

    /// Each of `definitions` whose impl's Self type, its parameters any
    /// type, unifies with `self_ty`.
    fn fitting_impls(
        &mut self,
        definitions: Vec<method::Definition>,
        self_ty: &Ty,
    ) -> Vec<method::Definition> {
        definitions
            .into_iter()
            .filter(|definition| {
                let probe = definition
                    .generics()
                    .iter()
                    .map(|generic| (generic.name.text.clone(), self.inference.fresh()))
                    .collect();
                let owner = impl_self_ty(definition, &probe);
                self.unifies(&owner, self_ty)
            })
            .collect()
    }

    /// rawr's refusal where a value of `ty` reaches the impls of
    /// `trait_name<arguments>` by its runtime type, as a generic
    /// parameter's does in a body no instance lowers, and two of them are
    /// for Self types the runtime type doesn't tell apart: `Foo<i32>`'s and
    /// `Foo<i64>`'s, or `f32`'s and `f64`'s. A call where the type is known
    /// selects its impl (`self_typed_function`), an instance's call reads
    /// its types (D1115), and a trait object's value carries its type's key
    /// (`trait_object.rs`).
    pub(super) fn untold_impls(
        &mut self,
        ty: &Ty,
        trait_name: &str,
        arguments: &[Ty],
        span: Span,
    ) -> Option<Error> {
        let mut ty = self.inference.resolve(ty);
        while let Ty::Reference { target, .. } = ty {
            ty = self.inference.resolve(&target);
        }
        let owner = owner_id(&ty)?;
        if owner.builtin_code() == Some(rawr_resolve::BLANKET_OWNER) {
            return None;
        }
        let definitions = self
            .models
            .trait_functions_of(owner)
            .flat_map(|(_, definitions)| definitions)
            .filter(|definition| {
                definition
                    .trait_name()
                    .is_some_and(|name| name == trait_name)
            })
            .cloned()
            .collect::<Vec<_>>();
        let mut selves = BTreeSet::new();
        for definition in &definitions {
            let written = definition.trait_arguments();
            let instance = written.len() == arguments.len()
                && written.iter().zip(arguments).all(|(written, argument)| {
                    mentions_parameter(written)
                        || self.unifies(&Ty::from_resolved(written), argument)
                });
            if instance {
                selves.insert(impl_self_ty(definition, &BTreeMap::new()).name(&self.models));
            }
        }
        let mut selves = selves.into_iter();
        let (Some(first), Some(second)) = (selves.next(), selves.next()) else {
            return None;
        };
        Some(Error::UnsupportedNominalSyntax {
            construct: format!(
                "telling `{first}`'s impl of `{trait_name}` from `{second}`'s through a generic \
                 parameter or a trait object"
            )
            .into(),
            source: span,
        })
    }

    /// Whether the trait of `definition`, a trait impl's function, is in
    /// scope where the method is called, as Rust's probe asks of a trait
    /// method: declared in this module or a block around the call, imported
    /// into either, or the trait of the impl or the trait default the call
    /// is in, as rustc puts the trait being implemented in scope in its
    /// impl. A std trait counts as in scope.
    pub(super) fn trait_in_scope(&self, definition: &method::Definition) -> bool {
        let Some(trait_name) = definition.trait_name() else {
            return true;
        };
        // The inherent methods a crate module whose generic code rawr runs
        // gives one of its crate's own types are inherent: in scope
        // wherever the type is (`crate_source`).
        if rawr_runtime::naming::is_inherent(trait_name) {
            return true;
        }
        // A dependency's trait the program implements (`impl
        // canvas::Program<Message> for Grid`) has no declaration here: a
        // `use` that binds it puts it in scope, or the impl the call is in.
        // Elsewhere the probe passes it by, and `grid.update(message)` is
        // the inherent function, as game_of_life's is.
        // A crate trait is known by its path, as rustc identifies a trait:
        // a module's `use` of its root's `ViewFn` leaves its own
        // `widgets::ViewFn` out of scope, though both are `ViewFn`.
        let Some((_, declared)) = self.models.traits.get(trait_name.as_str()) else {
            return self.models.trait_imported(trait_name)
                || self.impl_trait.as_ref() == Some(trait_name)
                || self.param_env_names(trait_name);
        };
        if self.models.runs(trait_name.as_str()) || declared.std.is_some() {
            return true;
        }
        // A facade trait (iced's `canvas::Program`) is declared at the root
        // for the whole crate; only its import puts it in scope.
        if declared.declaration.is_some() {
            return self.models.import(trait_name).is_some();
        }
        // A default body sees its trait's supertraits too, as its generic
        // `Self` does.
        let implemented = self.impl_trait.as_ref() == Some(trait_name)
            || self.default_trait.as_ref().is_some_and(|(_, provider)| {
                provider == trait_name || supertraits(&self.models, provider).contains(trait_name)
            });
        implemented || self.models.crate_trait_in_scope(trait_name)
    }

    /// Whether a bound of this instance's param-env names the crate trait
    /// `trait_name`, by its path: a where-clause puts its trait's methods
    /// in scope for the bounded parameter, as rustc's probe finds `update`
    /// of `update: impl crate::UpdateFn<S, M>` in a module that imports no
    /// `UpdateFn`.
    #[cfg(feature = "rust-import")]
    fn param_env_names(&self, trait_name: &str) -> bool {
        let Some(identity) = self.models.trait_identity(trait_name) else {
            return false;
        };
        self.param_env().is_some_and(|bounds| {
            bounds.iter().any(|(_, bound)| {
                bound
                    .opaque_trait()
                    .and_then(|path| self.models.trait_identity(path))
                    == Some(identity)
            })
        })
    }

    #[cfg(not(feature = "rust-import"))]
    #[expect(
        clippy::unused_self,
        reason = "a param-env holds crate traits only with rust-import"
    )]
    const fn param_env_names(&self, _trait_name: &str) -> bool {
        false
    }

    /// rustc's E0599 for `value.member(..)` on `receiver`, of `owner`, where
    /// no inherent function of `owner` has `member` and the trait of each
    /// impl function that has it is out of scope (`trait_in_scope`): rustc
    /// suggests importing the trait.
    pub(super) fn unscoped_method(
        &self,
        owner: type_def::Id,
        member: &str,
        receiver: &Ty,
        member_span: Span,
    ) -> Option<Error> {
        if self
            .models
            .methods
            .get(&(owner, member.into()))
            .is_some_and(|inherent| self.models.sees(inherent))
        {
            return None;
        }
        let definitions = self.models.trait_functions(owner, member)?;
        if definitions
            .iter()
            .any(|definition| self.trait_in_scope(definition))
        {
            return None;
        }
        let trait_name = definitions.first()?.trait_name()?;
        let path = self.models.trait_import_path(trait_name)?;
        let receiver = self.inference.resolve(receiver);
        let kind = match &receiver {
            Ty::Reference { .. } => "reference",
            Ty::Script(id, _) => match self.models.definition(*id) {
                Nominal::Struct { .. } => "struct",
                Nominal::Enum { .. } => "enum",
            },
            _ => "type",
        };
        Some(Error::UnscopedMethod {
            kind,
            owner: receiver.name(&self.models),
            member: member.into(),
            path: path.into(),
            at: Span::new(member_span.start(), text_end(member_span.start(), member)),
            placement: self.models.use_placement(),
        })
    }

    /// The type rustc's E0599 names for `receiver`, a value of the
    /// program's `owner` or a reference to one: a reference as found, a
    /// struct or enum by its declared parameters, its definition marked.
    pub(super) fn receiver(&self, owner: type_def::Id, receiver: &Ty) -> rawr_resolve::Receiver {
        let receiver = self.inference.resolve(receiver);
        let model = self.models.definition(owner);
        // The found type's lifetimes are elided, first, as rustc writes
        // them: `R<'_, i32>` of `R<'a, T>`, and `&R<'_>`.
        let lifetimes = model.lifetimes();
        let found = receiver.name(&self.models);
        let found: ImmutableString = if lifetimes.is_empty() {
            found
        } else {
            let elided = vec!["'_"; lifetimes.len()].join(", ");
            match found.split_once('<') {
                Some((name, arguments)) => format!("{name}<{elided}, {arguments}"),
                None => format!("{found}<{elided}>"),
            }
            .into()
        };
        let kind = match (&receiver, model) {
            (Ty::Reference { mutable: true, .. }, _) => "mutable reference",
            (Ty::Reference { .. }, _) => "reference",
            (_, Nominal::Struct { .. }) => "struct",
            (_, Nominal::Enum { .. }) => "enum",
        };
        if matches!(receiver, Ty::Reference { .. }) {
            return rawr_resolve::Receiver {
                kind,
                declared: found.clone(),
                found: Some(found),
                definition: None,
                found_for: Box::default(),
            };
        }
        // Lifetimes first, as declared: `R<'a, T>`.
        let parameters: Vec<String> = lifetimes
            .iter()
            .map(|lifetime| format!("'{lifetime}"))
            .chain(
                model
                    .generics()
                    .iter()
                    .map(|generic| generic.name.text.to_string()),
            )
            .collect();
        let declared = if parameters.is_empty() {
            model.name().into()
        } else {
            format!("{}<{}>", model.name(), parameters.join(", ")).into()
        };
        rawr_resolve::Receiver {
            kind,
            declared,
            found: Some(found),
            definition: self.models.name_declared_here(model),
            found_for: Box::default(),
        }
    }

    /// The instances of the supertrait `parent` that `dyn sub<..>` has:
    /// `[[i64]]` of `Convert` for `dyn Both<i64>` (`trait Both<T>:
    /// Convert<T>`).
    pub(super) fn dyn_supertrait_instances(
        &self,
        sub: &str,
        bindings: &[(ImmutableString, Ty)],
        object: &Ty,
        parent: &str,
    ) -> Vec<Vec<Ty>> {
        let Some((_, declared)) = self.models.traits.get(sub) else {
            return Vec::new();
        };
        let mut substitution: BTreeMap<ImmutableString, Ty> = declared
            .generics
            .iter()
            .map(|generic| generic.name.text.clone())
            .zip(dyn_arguments(bindings))
            .collect();
        substitution.insert("Self".into(), object.clone());
        declared
            .supertrait_arguments
            .iter()
            .filter(|(name, _)| name == parent)
            .map(|(_, arguments)| {
                arguments
                    .iter()
                    .map(|ty| instantiate(&Ty::from_resolved(ty), &substitution))
                    .collect()
            })
            .collect()
    }

    /// The arguments the trait `sub` gives its supertrait `parent` in the
    /// impl being lowered: its parameters are the impl's arguments and
    /// `Self` its owner (`[C]` of `trait Ord2: PartialOrd2<Self>` in `impl
    /// Ord2 for C`).
    pub(super) fn supertrait_instances(&self, sub: &str, parent: &str) -> Vec<Vec<Ty>> {
        let Some((_, declared)) = self.models.traits.get(sub) else {
            return Vec::new();
        };
        let mut substitution = self.trait_parameters.clone();
        if let Some(self_ty) = &self.self_ty {
            substitution.insert("Self".into(), self_ty.clone());
        }
        declared
            .supertrait_arguments
            .iter()
            .filter(|(name, _)| name == parent)
            .map(|(_, arguments)| {
                arguments
                    .iter()
                    .map(|ty| instantiate(&Ty::from_resolved(ty), &substitution))
                    .collect()
            })
            .collect()
    }

    /// The function `member` of the one generic trait whose impls for
    /// `owner` give it more than once (`Convert<i64>` and
    /// `Convert<String>`), with that trait's name.
    pub(super) fn generic_trait_method(
        &self,
        owner: type_def::Id,
        member: &str,
    ) -> Option<(ImmutableString, item::Function)> {
        let definitions = self.models.trait_functions(owner, member)?;
        let trait_name = definitions.first()?.trait_name()?;
        if definitions.len() < 2
            || definitions
                .iter()
                .any(|definition| definition.trait_name() != Some(trait_name))
        {
            return None;
        }
        let (_, declared) = self.models.traits.get(trait_name)?;
        if declared.generics.is_empty() {
            return None;
        }
        let function = declared
            .functions
            .iter()
            .find(|function| function.name.text == member)?;
        Some((trait_name.clone(), function.clone()))
    }

    /// The function `member` of the blanket impl (`impl<T: Bound> Trait
    /// for T`) whose where-clauses hold for `ty`, as rustc's probe finds it
    /// for a type no other impl gives `member`.
    pub(super) fn blanket_method(&mut self, ty: &Ty, member: &str) -> Option<method::Definition> {
        let mut fitting = self.blanket_methods(ty, member);
        let definition = fitting.pop()?;
        fitting.is_empty().then_some(definition)
    }

    /// The function `member` of the blanket impl of `trait_name` whose
    /// where-clauses hold for `ty`, a type no impl of its own gives the
    /// trait: `make` of `impl<T: Default> Make for T` for `Vec<u8>`.
    pub(super) fn blanket_function(
        &mut self,
        ty: &Ty,
        trait_name: &str,
        member: &str,
    ) -> Option<method::Definition> {
        // A parameter bounded by the trait has its impl through its
        // witness; one bounded by what the blanket impl needs has the
        // blanket's.
        if matches!(ty, Ty::Param(..) | Ty::Projection(..)) && self.type_implements(ty, trait_name)
            || owner_id(ty).is_some_and(|id| self.models.implements(trait_name, id))
        {
            return None;
        }
        let mut fitting = self.blanket_methods(ty, member);
        fitting.retain(|definition| {
            definition
                .trait_name()
                .is_some_and(|name| name == trait_name)
        });
        let definition = fitting.pop()?;
        fitting.is_empty().then_some(definition)
    }

    /// Each function `member` of a blanket impl whose where-clauses hold
    /// for `ty`.
    pub(super) fn blanket_methods(&mut self, ty: &Ty, member: &str) -> Vec<method::Definition> {
        let owner = type_def::Id::builtin(rawr_resolve::BLANKET_OWNER);
        let Some(definitions) = self
            .models
            .trait_functions(owner, member)
            .map(<[_]>::to_vec)
        else {
            return Vec::new();
        };
        definitions
            .into_iter()
            .filter(|definition| self.blanket_fits(definition, ty, None))
            .collect()
    }

    /// Whether a blanket impl of `trait_name` at `arguments` holds for
    /// `ty`: its where-clauses do (rustc's E0277 where none does).
    pub(super) fn blanket_implements(
        &mut self,
        ty: &Ty,
        trait_name: &str,
        arguments: &[Ty],
    ) -> bool {
        let owner = type_def::Id::builtin(rawr_resolve::BLANKET_OWNER);
        if !self.models.implements(trait_name, owner) {
            return false;
        }
        let definitions = self
            .models
            .trait_functions_of(owner)
            .flat_map(|(_, definitions)| definitions)
            .filter(|definition| {
                definition
                    .trait_name()
                    .is_some_and(|name| name == trait_name)
            })
            .cloned()
            .collect::<Vec<_>>();
        definitions
            .iter()
            .any(|definition| self.blanket_fits(definition, ty, Some(arguments)))
    }

    /// Whether the blanket impl of `definition` applies to `ty`, and to the
    /// trait's `arguments` when given: its owner, a parameter, takes `ty`
    /// and its bounds hold; an owner bounded by `IntoIterator<Item = X>` is
    /// the iterator of `X` (`resolve::erase_iterator_owner`), which `ty`
    /// is when Rust's `IntoIterator` walks it with items of `X`.
    fn blanket_fits(
        &mut self,
        definition: &method::Definition,
        ty: &Ty,
        arguments: Option<&[Ty]>,
    ) -> bool {
        let checkpoint = self.inference.checkpoint();
        let substitution = definition
            .generics()
            .iter()
            .map(|generic| (generic.name.text.clone(), self.inference.fresh()))
            .collect::<BTreeMap<_, _>>();
        let ty = self.inference.resolve(ty);
        let owner = impl_self_ty(definition, &substitution);
        let mut fits = match &owner {
            Ty::Iter(item, _, _) => self
                .iterable_item(&ty)
                .is_some_and(|found| self.unify_type(item, &found)),
            owner => self.unify_type(owner, &ty),
        };
        if let Some(arguments) = arguments {
            let written = definition
                .trait_arguments()
                .iter()
                .map(|argument| instantiate(&Ty::from_resolved(argument), &substitution))
                .collect::<Vec<_>>();
            fits = fits
                && written.len() == arguments.len()
                && written
                    .iter()
                    .zip(arguments)
                    .all(|(written, argument)| self.unify_type(written, argument));
        }
        let trait_name = definition.trait_name().cloned();
        for generic in definition.generics() {
            if !fits {
                break;
            }
            let bounded = self.inference.resolve(&substitution[&generic.name.text]);
            if matches!(bounded, Ty::Infer(_)) {
                continue;
            }
            fits = bound_kinds(generic.bounds).all(|kind| self.type_provides(&bounded, kind))
                && generic
                    .traits
                    .iter()
                    .filter(|bound| trait_name.as_ref() != Some(&bound.text))
                    .all(|bound| {
                        let lists = generic
                            .trait_arguments
                            .iter()
                            .filter(|(name, _)| *name == bound.text)
                            .map(|(_, arguments)| {
                                arguments
                                    .iter()
                                    .map(|ty| instantiate(&Ty::from_resolved(ty), &substitution))
                                    .collect::<Vec<_>>()
                            })
                            .collect::<Vec<_>>();
                        if lists.is_empty() {
                            return self.type_implements_with(&bounded, &bound.text, &[]);
                        }
                        lists
                            .iter()
                            .all(|list| self.type_implements_with(&bounded, &bound.text, list))
                    });
        }
        self.inference.rollback(checkpoint);
        fits
    }

    /// The items Rust's `IntoIterator` gives for `ty`: an iterator's, a
    /// range's, an array's or a collection's, and a borrowed one's by
    /// reference.
    pub(super) fn iterable_item(&self, ty: &Ty) -> Option<Ty> {
        Some(match self.inference.resolve(ty) {
            Ty::Iter(item, _, _) => *item,
            range if let Some(item) = self.stepped_item(&range) => item,
            Ty::Array { element, .. } => *element,
            Ty::Keyed(kind, arguments) => keyed::keyed_item(kind, &arguments, None),
            Ty::Reference { mutable, target } => match self.inference.resolve(&target) {
                Ty::Array { element, .. } => Ty::Reference {
                    mutable,
                    target: element,
                },
                Ty::Keyed(kind, arguments) => keyed::keyed_item(kind, &arguments, Some(mutable)),
                _ => return None,
            },
            _ => return None,
        })
    }

    /// Whether `ty` implements the crate trait `trait_name`: a script type
    /// with an impl of it, or a generic parameter bounded by it.
    pub(super) fn type_implements(&self, ty: &Ty, trait_name: &str) -> bool {
        if let Some(parameter) = self.assumed(ty)
            && self.type_implements(&parameter, trait_name)
        {
            return true;
        }
        match ty {
            Ty::Dyn(name, ..) => {
                name == trait_name
                    || supertraits(&self.models, name)
                        .iter()
                        .any(|parent| parent == trait_name)
            }
            // The program's impl, where its own bounds hold of the type's
            // arguments.
            Ty::Script(id, arguments) if self.models.implements(trait_name, *id) => {
                self.impl_holds(trait_name, *id, arguments)
            }
            // Rawr's iterator type: a `Range`, a chain, `impl Iterator`.
            Ty::Iter(..) if is_iterator_trait(trait_name) => true,
            // std's range of integers or chars, as itertools'
            // `Product<I, RangeInclusive<isize>>` holds: std's `Iterator`.
            range if is_iterator_trait(trait_name) && self.stepped_item(range).is_some() => true,
            // An imported type the crate implements `Iterator`,
            // `PartialOrd`, `Ord` or `std::error::Error` for.
            Ty::Host { proof, .. }
                if match trait_name {
                    "Iterator" => Some(capability::Kind::Iterator),
                    "Error" if self.models.std_error_trait() => Some(capability::Kind::Error),
                    "PartialOrd" | "Ord" => capability::Kind::from_derive(trait_name),
                    _ => None,
                }
                .is_some_and(|kind| proof.definition.capabilities().contains(kind)) =>
            {
                true
            }
            // std's impl of its trait for a type its facade holds without
            // parameters, from the std table: `DefaultHasher: Hasher`.
            Ty::Host {
                proof, arguments, ..
            } if arguments.is_empty()
                && self.std_trait(trait_name)
                && let Some(held) = proof
                    .definition
                    .path()
                    .strip_prefix(rawr_runtime::std_facade::ROOT)
                    .and_then(|path| path.strip_prefix("::"))
                && let Some(item) = rawr_runtime::std_table::any(&format!("std::{held}"))
                && let Some(definition) = rawr_resolve::std_trait::anywhere(trait_name) =>
            {
                rawr_runtime::std_table::impls(definition, item.definition)
                    .next()
                    .is_some()
            }
            // A bound or one of its supertraits: `E: Error` is `Display`.
            Ty::Param(..) | Ty::Projection(..) => self.bound_traits(ty).iter().any(|bound| {
                bound == trait_name
                    || supertraits(&self.models, bound)
                        .iter()
                        .any(|parent| parent == trait_name)
            }),
            // Rust's own `Display` impls.
            Ty::Int(_)
            | Ty::Float(_)
            | Ty::String
            | Ty::Str
            | Ty::Char
            | Ty::Bool
            | Ty::ParseError(_)
                if trait_name == "Display" && self.models.runs(trait_name) =>
            {
                true
            }
            // std's other `Display` impls, from the std table: `Rc<T>`,
            // `Box<T>`, `&T` and `Cow<'_, B>` where what they hold is.
            ty if trait_name == "Display"
                && self.models.runs(trait_name)
                && self.std_declared(ty) =>
            {
                std_impl::holds(
                    &mut std_impl::Probe(self),
                    "core::fmt::Display",
                    ty,
                    &[],
                    true,
                    0,
                )
                .is_ok()
            }
            // `impl<T: For + Copy> For for &T` forwarding to `T`'s impl
            // (`resolve::forward`): `&T` implements it where `T` does and
            // has its other bounds.
            Ty::Reference { mutable, target } => {
                let target = self.inference.resolve(target);
                if self.reference_impl_holds(trait_name, &target, *mutable) {
                    return true;
                }
                self.models
                    .traits
                    .get(trait_name)
                    .into_iter()
                    .flat_map(|(_, declared)| declared.reference_forwards.iter())
                    .filter(|forward| forward.mutable == *mutable)
                    .any(|forward| {
                        self.type_implements(&target, trait_name)
                            && bound_kinds(forward.bounds)
                                .all(|kind| self.type_provides(&target, kind))
                            && forward
                                .traits
                                .iter()
                                .all(|bound| self.type_implements(&target, &bound.text))
                    })
            }
            // Rust's own operator impls on numbers (`i64: Add`, `f64: Neg`),
            // `bool: Not`, and `String: Add<&str>` / `AddAssign<&str>`.
            ty if self.models.runs(trait_name) && builtin_operator(ty, trait_name) => true,
            // Rust's own `PartialOrd` and `Ord` impls.
            ty if matches!(trait_name, "PartialOrd" | "Ord")
                && self.models.runs(trait_name)
                && self.std_ordered(ty, trait_name == "PartialOrd") =>
            {
                true
            }
            // A crate trait's impl for a builtin type.
            ty => owner_id(ty).is_some_and(|id| self.models.implements(trait_name, id)),
        }
    }

    /// Whether `ty` implements the generic trait `trait_name` with the
    /// type arguments `arguments` (`C: Convert<i64>`); without arguments,
    /// `type_implements`.
    pub(super) fn type_implements_with(
        &mut self,
        ty: &Ty,
        trait_name: &str,
        arguments: &[Ty],
    ) -> bool {
        if arguments.is_empty() && self.type_implements(ty, trait_name) {
            return true;
        }
        // The core's future is std's `Future` of its output (D511.3), and so
        // is a box of one, as `Pin<Box<F>>` is.
        if arguments.is_empty()
            && self.std_trait(trait_name)
            && rawr_resolve::std_trait::anywhere(trait_name) == Some("core::future::future::Future")
            && self.polled_future(ty).is_some()
        {
            return true;
        }
        if let Some(parameter) = self.assumed(ty)
            && self.type_implements_with(&parameter, trait_name, arguments)
        {
            return true;
        }
        // A blanket impl whose where-clauses hold for `ty`.
        if self.blanket_implements(ty, trait_name, arguments) {
            return true;
        }
        if arguments.is_empty() {
            let resolved = self.inference.resolve(ty);
            return self.std_implements(&resolved, trait_name, arguments);
        }
        // `PartialEq<Self>` and `PartialOrd<Self>`, their `Rhs = Self`
        // filled in: a derive or a builtin's comparison is with its own
        // type, and so is a bound's supertrait written without its `Rhs`
        // (`PartialOrd` of `T: Ord`).
        if let [argument] = arguments
            && let Some(kind) = capability::Kind::from_derive(trait_name)
            && self.unifies(argument, ty)
            && (self.type_provides(ty, kind) || self.type_implements(ty, trait_name))
        {
            return true;
        }
        // The prelude's blanket impls: `impl<T> From<T> for T`, its builtin
        // conversions, and `impl<T, U: From<T>> Into<U> for T`.
        let resolved = self.inference.resolve(ty);
        // `impl<T> From<T> for T` holds for a type parameter too: `T:
        // Into<T>` of `fn conv<T>(t: T) -> impl Into<T> { t }`.
        if let [argument] = arguments
            && matches!(resolved, Ty::Param(..) | Ty::Projection(..))
            && self.prelude_trait(trait_name)
            && self.inference.resolve(argument) == resolved
        {
            return true;
        }
        if let [argument] = arguments
            && !matches!(resolved, Ty::Param(..) | Ty::Projection(..))
            && self.prelude_trait(trait_name)
        {
            let argument = self.inference.resolve(argument);
            // `T: From<S>` for the `From` bound, `S: Into<T>` for `Into`.
            let (target, source) = match trait_name {
                "From" => (resolved, argument),
                _ => (argument, resolved),
            };
            if self.prelude_from(&target, &source) {
                return true;
            }
            // A script's own `impl From<Shade> for iced::Color`, of a script
            // type into a crate's.
            let script_from = self.models.conversions.values().flatten().any(|method| {
                method
                    .builtin_owner()
                    .zip(method.conversion())
                    .is_some_and(|(owner, from)| {
                        self.inference.resolve(&Ty::from_resolved(owner)) == target
                            && self.inference.resolve(&Ty::from_resolved(from)) == source
                    })
            });
            if script_from {
                return true;
            }
            // `impl Into<Length>` of a number: a library type's own
            // `from` of it.
            if self.host_from(&target, &source) {
                return true;
            }
            // A crate's `impl From<Its> for PathBuf`, of its type into a
            // std type Rawr's std holds: the `into` it gives `Its`, which a
            // generic so bounded runs where it is compiled at `Its`
            // (`imported::instanced`).
            if conversion::held_std(&target) && self.source_into(&target, &source) {
                return true;
            }
            if trait_name != "From" {
                return self.type_implements_with(&target, "From", &[source]);
            }
        }
        // Rust's own operator impls take their own type: `i64: Add<i64>`,
        // and `String: Add<&str>`.
        let resolved = self.inference.resolve(ty);
        if let [argument] = arguments
            && self.models.runs(trait_name)
            && builtin_operator(&resolved, trait_name)
        {
            let argument = self.inference.resolve(argument);
            let text = argument == Ty::Str
                || matches!(argument, Ty::Reference { ref target, .. }
                    if self.inference.resolve(target).is_text());
            return if resolved == Ty::String {
                text
            } else {
                self.unifies(&resolved, &argument)
            };
        }
        if self.std_implements(&resolved, trait_name, arguments) {
            return true;
        }
        let candidates: Vec<Vec<Ty>> = match self.inference.resolve(ty) {
            Ty::Dyn(name, bindings, _) if name == trait_name => vec![dyn_arguments(&bindings)],
            Ty::Dyn(name, bindings, _) => {
                self.dyn_supertrait_instances(&name, &bindings, ty, trait_name)
            }
            ty @ (Ty::Param(..) | Ty::Projection(..)) => self
                .bound_trait_arguments(&ty, trait_name)
                .iter()
                .map(|arguments| arguments.to_vec())
                .collect(),
            ty => match owner_id(&ty) {
                Some(id) => self.impl_candidates(trait_name, id, owner_arguments(&ty)),
                None => Vec::new(),
            },
        };
        candidates.iter().any(|candidate| {
            candidate.len() == arguments.len()
                && candidate
                    .iter()
                    .zip(arguments)
                    .all(|(candidate, argument)| self.unifies(candidate, argument))
        })
    }

    /// Whether std's impls of the std trait `trait_name` cover `resolved`,
    /// a type std declares, with `arguments`: `String: AsRef<str>`,
    /// `Box<u32>: AsMut<u32>`, `u8: FromStr` (D711 step 3). A bound's bare
    /// `str` reads as a `&str`, and is std's unsized `str`.
    fn std_implements(&mut self, resolved: &Ty, trait_name: &str, arguments: &[Ty]) -> bool {
        if !self.std_trait(trait_name) || !self.std_declared(resolved) {
            return false;
        }
        let Some(definition) = rawr_resolve::std_trait::anywhere(trait_name) else {
            return false;
        };
        let arguments = arguments
            .iter()
            .map(|argument| match self.inference.resolve(argument) {
                Ty::Str => Ty::UnsizedStr,
                argument => argument,
            })
            .collect::<Vec<_>>();
        // Matched by unification, so `Vec<{integer}>: BorrowMut<Vec<i32>>`
        // holds, and checked only: nothing it binds is kept.
        let checkpoint = self.inference.checkpoint();
        let holds = std_impl::holds(self, definition, resolved, &arguments, true, 0).is_ok();
        self.inference.rollback(checkpoint);
        holds
    }

    /// Whether std's `impl From<source> for target` holds (D711 step 3),
    /// one rawr runs (`std_impl::runs_from`).
    pub(super) fn prelude_from(&mut self, target: &Ty, source: &Ty) -> bool {
        let (target, source) = (
            self.inference.resolve(target),
            self.inference.resolve(source),
        );
        self.std_from(&target, &source) && std_impl::runs_from(&target, &source).is_some()
    }

    /// Whether `trait_name` is std's trait, not a crate trait of that name.
    pub(super) fn std_trait(&self, trait_name: &str) -> bool {
        self.models
            .traits
            .get(trait_name)
            .is_some_and(|(_, declared)| declared.name.span == Span::NONE)
    }

    /// Whether `trait_name` is the prelude's `From` or `Into`, not a crate
    /// trait of that name.
    pub(super) fn prelude_trait(&self, trait_name: &str) -> bool {
        matches!(trait_name, "From" | "Into")
            && self
                .models
                .traits
                .get(trait_name)
                .is_some_and(|(_, declared)| declared.name.span == Span::NONE)
    }

    /// The trait arguments of each impl of the generic trait `trait_name`
    /// for `owner`, each impl's own parameters fresh but those the owner's
    /// type arguments `owner_arguments` are: `impl<M> IntoView<M> for
    /// Content<M>` gives `Content<i64>` the arguments `[i64]`.
    pub(super) fn impl_candidates(
        &mut self,
        trait_name: &str,
        owner: type_def::Id,
        owner_arguments: &[Ty],
    ) -> Vec<Vec<Ty>> {
        let impls = self
            .models
            .impl_arguments
            .get(&(trait_name.into(), owner))
            .cloned()
            .unwrap_or_default();
        impls
            .iter()
            .map(|(parameters, owner_parameters, arguments)| {
                let mut substitution: BTreeMap<ImmutableString, Ty> = parameters
                    .iter()
                    .map(|name| (name.clone(), self.inference.fresh()))
                    .collect();
                for (parameter, argument) in owner_parameters.iter().zip(owner_arguments) {
                    if let Some(parameter) = parameter {
                        substitution.insert(parameter.clone(), argument.clone());
                    }
                }
                arguments
                    .iter()
                    .map(|ty| instantiate(&Ty::from_resolved(ty), &substitution))
                    .collect()
            })
            .collect()
    }

    /// `value.f(arguments)` for a hand-written std trait function `f`.
    pub(super) fn std_call(
        definition: &method::Definition,
        value: origin::Fragment,
        arguments: &[origin::Fragment],
    ) -> origin::Fragment {
        let mut call = value.surrounded("(", ")");
        call.push_text(format!(".{}(", method_name(definition)));
        call.push(origin::Fragment::join(arguments.iter().cloned(), ", "));
        call.push_text(")");
        call
    }

    /// `value.f(arguments)` for the hand-written std trait impl function
    /// `definition` on a value of `self_ty`: its instance at `self_ty`'s
    /// arguments where it is a template (D1115), given the witnesses its
    /// generics take (`impl<const N: usize> Display for Buf<N>`).
    pub(super) fn std_impl_call(
        &mut self,
        definition: &method::Definition,
        self_ty: &Ty,
        value: origin::Fragment,
        arguments: &[origin::Fragment],
    ) -> origin::Fragment {
        let substitution = definition
            .generics()
            .iter()
            .map(|generic| (generic.name.text.clone(), self.inference.fresh()))
            .collect::<BTreeMap<_, _>>();
        let self_ty = self.unreferenced(self_ty);
        let fits = self.unify_type(&impl_self_ty(definition, &substitution), &self_ty);
        assert!(fits, "a std impl's caller selected it for the value's type");
        // A crate-source impl's method compiled per instance (D1144.5) runs
        // at the value's type, as a `dyn` coercion binds its instance where
        // it coerces. One not collected yet reads on as its template.
        #[cfg(feature = "rust-import")]
        let bound = self
            .bind_method_instance(definition.clone(), &substitution, Span::NONE)
            .ok();
        #[cfg(feature = "rust-import")]
        let definition = bound.as_ref().unwrap_or(definition);
        let witnesses = self.witness_arguments(definition.generics(), &substitution, Span::NONE);
        let name = self.method_call_name(definition, &substitution, Span::NONE);
        let mut call = value.surrounded("(", ")");
        call.push_text(format!(".{name}("));
        call.push(origin::Fragment::join(
            arguments.iter().cloned().chain(witnesses),
            ", ",
        ));
        call.push_text(")");
        call
    }

    /// `value.f(arguments)` on a generic value through the std trait's
    /// dispatcher, which falls back to Rawr's own behaviour.
    pub(super) fn std_dispatch(
        trait_name: &str,
        function: &str,
        value: origin::Fragment,
        arguments: &[origin::Fragment],
    ) -> origin::Fragment {
        let mut call = value.surrounded("(", ")");
        call.push_text(format!(".{}(", trait_dispatcher_name(trait_name, function)));
        call.push(origin::Fragment::join(arguments.iter().cloned(), ", "));
        call.push_text(")");
        call
    }

    /// The function `member` of a user trait bounding the generic parameter
    /// `param`, with that trait's name.
    pub(super) fn generic_trait_function(
        &self,
        param: &str,
        member: &str,
        span: Span,
    ) -> Result<Option<(ImmutableString, item::Function)>, Error> {
        self.bound_trait_function(&Ty::param(param.into()), member, span)
    }

    /// The user trait bounds of a generic parameter or of an associated
    /// type (`type Output: Shape;`).
    pub(super) fn bound_traits(&self, ty: &Ty) -> Vec<ImmutableString> {
        match ty {
            // One trait bounding a parameter twice (`U: Convert<i64> +
            // Convert<String>`) is one trait here.
            Ty::Param(name, parameter) => {
                let mut traits = match parameter {
                    Parameter::Declared => self
                        .generic_traits
                        .get(name)
                        .map(|traits| traits.to_vec())
                        .unwrap_or_default(),
                    Parameter::Opaque(captured) => self
                        .opaque_bounds(&captured.opaque)
                        .map(|generic| {
                            generic
                                .traits
                                .iter()
                                .map(|name| name.text.clone())
                                .collect()
                        })
                        .unwrap_or_default(),
                };
                let mut seen = BTreeSet::new();
                traits.retain(|name| seen.insert(name.clone()));
                traits
            }
            Ty::Projection(_, trait_name, name) => self
                .associated_bounds(trait_name, name)
                .map(|(_, traits)| traits.iter().map(|name| name.text.clone()).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    /// Each associated type of a trait impl satisfies the bounds its trait
    /// declares for it (`type Output: Clone + Shape;`).
    pub(super) fn check_associated_bounds(
        &mut self,
        implementation: &item::Impl,
    ) -> Result<(), Error> {
        let Some(item::TraitImpl::User {
            name: trait_name,
            arguments: impl_arguments,
        }) = &implementation.trait_
        else {
            return Ok(());
        };
        self.read_generics(&implementation.generics);
        self.constants = const_generics(&implementation.generics);
        self.assumed = assumed_generics(&implementation.generics);
        // `impl Named for C` needs `C: Shape` for `trait Named: Shape`
        // (E0277).
        if let Some((_, declared)) = self.models.traits.get(&trait_name.text).cloned() {
            let (bounds, traits) = declared.supertraits.clone();
            let owner = Ty::from_resolved(&implementation.owner);
            let missing = bound_kinds(bounds)
                .find(|kind| !self.type_provides(&owner, *kind))
                .map(|kind| ImmutableString::from(kind.name()))
                .or_else(|| {
                    // A supertrait with arguments is proved at them, below.
                    traits
                        .iter()
                        .filter(|bound| {
                            !declared
                                .supertrait_arguments
                                .iter()
                                .any(|(parent, _)| *parent == bound.text)
                        })
                        .find(|bound| !self.type_implements(&owner, &bound.text))
                        .map(|bound| bound.text.clone())
                });
            if let Some(capability) = missing {
                return Err(Error::MissingCapability {
                    owner: owner.name(&self.models),
                    capability,
                    operation: trait_name.span,
                    derive: matches!(owner, Ty::Script(..)),
                    declared: self.declared_name(&owner),
                    required_by: None,
                    formatted: None,
                    chain: rawr_resolve::Chain::default(),
                });
            }
            // `impl Both<i64> for C` needs `C: Convert<i64>` for `trait
            // Both<T>: Convert<T>`, and `impl Ord2 for C` needs `C:
            // PartialOrd2<C>` for `trait Ord2: PartialOrd2<Self>`.
            let mut substitution: BTreeMap<ImmutableString, Ty> = declared
                .generics
                .iter()
                .map(|generic| generic.name.text.clone())
                .zip(impl_arguments.iter().map(Ty::from_resolved))
                .collect();
            substitution.insert("Self".into(), owner.clone());
            // A parameter the header leaves out is its default: `Rhs` of
            // `impl PartialOrd for C` is `C`.
            for generic in declared.generics.iter().skip(impl_arguments.len()) {
                if let Some(default) = &generic.default {
                    let default = instantiate(&Ty::from_resolved(default), &substitution);
                    substitution.insert(generic.name.text.clone(), default);
                }
            }
            for (parent, arguments) in declared.supertrait_arguments.iter() {
                let arguments = arguments
                    .iter()
                    .map(|ty| instantiate(&Ty::from_resolved(ty), &substitution))
                    .collect::<Vec<_>>();
                if !self.type_implements_with(&owner, parent, &arguments) {
                    let names = arguments
                        .iter()
                        .map(|ty| ty.name(&self.models).to_string())
                        .collect::<Vec<_>>()
                        .join(", ");
                    return Err(Error::MissingCapability {
                        owner: owner.name(&self.models),
                        capability: format!("{parent}<{names}>").into(),
                        operation: trait_name.span,
                        derive: matches!(owner, Ty::Script(..)),
                        declared: self.declared_name(&owner),
                        required_by: None,
                        formatted: None,
                        chain: rawr_resolve::Chain::default(),
                    });
                }
            }
            // `impl Show<Opaque> for A` needs `Opaque: Debug` for `trait
            // Show<T> where T: Debug`, at the trait path the header writes.
            for (generic, argument) in declared.generics.iter().zip(impl_arguments.iter()) {
                let ty = Ty::from_resolved(argument);
                let missing = bound_kinds(generic.bounds)
                    .find(|kind| !self.type_provides(&ty, *kind))
                    .and_then(|kind| {
                        let (_, bound) = generic
                            .written
                            .iter()
                            .find(|(written, _)| *written == kind)?;
                        Some((ImmutableString::from(kind.name()), *bound))
                    })
                    .or_else(|| {
                        generic
                            .traits
                            .iter()
                            .find(|bound| !self.type_implements(&ty, &bound.text))
                            .map(|bound| (bound.text.clone(), bound.span))
                    });
                let Some((capability, bound)) = missing else {
                    continue;
                };
                let header = impl_arguments.last().map_or(trait_name.span, |last| {
                    let mut end = last.span().end();
                    end.advance();
                    span(trait_name.span.start(), end)
                });
                let place = rawr_resolve::Bound {
                    bound,
                    callee: None,
                    argument: header,
                    similar: None,
                };
                return Err(Error::MissingCapability {
                    owner: ty.name(&self.models),
                    capability,
                    operation: header,
                    derive: matches!(ty, Ty::Script(..)),
                    declared: self.declared_name(&ty),
                    required_by: Some(rawr_resolve::Required {
                        item: trait_name.text.clone(),
                        place: Some(Box::new(place)),
                    }),
                    formatted: None,
                    chain: rawr_resolve::Chain::default(),
                });
            }
        }
        let owner = Ty::from_resolved(&implementation.owner);
        for (name, written) in &implementation.associated {
            let Some((bounds, traits)) = self
                .associated_bounds(&trait_name.text, &name.text)
                .cloned()
            else {
                continue;
            };
            let ty = Ty::from_resolved(written);
            // `type Item: Into<String>;`: the generic trait's instance, its
            // `Self` the impl's owner.
            let instances = self.associated_bound_instances(&trait_name.text, &name.text, &owner);
            let missing = bound_kinds(bounds)
                .find(|kind| !self.type_provides(&ty, *kind))
                .map(|kind| ImmutableString::from(kind.name()))
                .or_else(|| {
                    traits
                        .iter()
                        .filter(|bound| !instances.iter().any(|(name, _)| *name == bound.text))
                        .find(|bound| !self.type_implements(&ty, &bound.text))
                        .map(|bound| bound.text.clone())
                })
                .or_else(|| {
                    instances
                        .iter()
                        .find(|(bound, arguments)| {
                            !self.type_implements_with(&ty, bound, arguments)
                        })
                        .map(|(bound, arguments)| {
                            let names = arguments
                                .iter()
                                .map(|ty| ty.name(&self.models).to_string())
                                .collect::<Vec<_>>()
                                .join(", ");
                            format!("{bound}<{names}>").into()
                        })
                });
            if let Some(capability) = missing {
                return Err(Error::MissingCapability {
                    owner: ty.name(&self.models),
                    capability,
                    operation: name.span,
                    derive: matches!(ty, Ty::Script(..)),
                    declared: self.declared_name(&ty),
                    required_by: Some(rawr_resolve::Required::by(format!(
                        "{}::{}",
                        trait_name.text, name.text
                    ))),
                    formatted: None,
                    chain: rawr_resolve::Chain::default(),
                });
            }
            let arguments = impl_arguments
                .iter()
                .map(Ty::from_resolved)
                .collect::<Vec<_>>();
            let assigned = Assigned {
                name,
                ty: &ty,
                written: written.span(),
            };
            self.check_associated_equalities(&trait_name.text, &assigned, &owner, &arguments)?;
        }
        Ok(())
    }

    /// The impl's associated type `ty` for `name` has the types its trait's
    /// bound equalities name (rustc's E0271): `type Fore = Range<usize>;`
    /// for `type Fore: Iterator<Item = Self::For>;` needs `type For =
    /// usize;`. A generic trait's parameters are the impl's `arguments`.
    pub(super) fn check_associated_equalities(
        &mut self,
        trait_name: &ImmutableString,
        assigned: &Assigned<'_>,
        owner: &Ty,
        arguments: &[Ty],
    ) -> Result<(), Error> {
        let Assigned { name, ty, written } = *assigned;
        let Some(equalities) = self
            .inference
            .associated
            .equalities
            .get(&(trait_name.clone(), name.text.clone()))
            .cloned()
        else {
            return Ok(());
        };
        let mut substitution = BTreeMap::from([(ImmutableString::from("Self"), owner.clone())]);
        if let Some(parameters) = self.inference.associated.trait_parameters.get(trait_name) {
            substitution.extend(parameters.iter().cloned().zip(arguments.iter().cloned()));
        }
        for (bound, item, expected) in equalities.iter() {
            let expected = instantiate(&Ty::from_resolved(expected), &substitution);
            let actual = if is_iterator_trait(bound) && item == "Item" {
                // A program's own iterator type: its impl names its `Item`,
                // which its uses read.
                if matches!(self.inference.resolve(ty), Ty::Script(..)) {
                    continue;
                }
                // Rawr's iterator type stands for the projection
                // (`Inference::project`), so the impl's type must be one.
                let resolved = self.inference.resolve(ty);
                let item = match &resolved {
                    Ty::Iter(item, _, _) => Some((**item).clone()),
                    // std's range of a `Step` type, its own `Iterator`.
                    range => self.stepped_item(range),
                };
                let Some(item) = item else {
                    return Err(Error::UnsupportedNominalSyntax {
                        construct: rawr_resolve::Unsupported::said(format!(
                            "`{}` as an associated type bounded by `{bound}<Item = ..>` is not \
                             supported in Rawr yet: only Rust's own iterators (a `Range`, an \
                             iterator chain) are",
                            ty.name(&self.models)
                        )),
                        source: name.span,
                    });
                };
                item
            } else {
                Ty::Projection(Box::new(ty.clone()), bound.clone(), item.clone())
            };
            if !self.unify_type(&expected, &actual) {
                // rustc names each type forced trimmed here, `Range<u32>`.
                let (expected, actual) = (
                    self.inference.resolve(&expected).name(&self.models),
                    self.inference.resolve(&actual).name(&self.models),
                );
                let (expected, actual) = rawr_resolve::forced_trim::pair(&expected, &actual);
                let ty = ty.name(&self.models);
                let ty = rawr_resolve::forced_trim::trimmed(&ty);
                let message = if is_iterator_trait(bound) && item == "Item" {
                    format!(
                        "expected `{ty}` to be an iterator that yields `{expected}`, but it \
                         yields `{actual}`"
                    )
                } else {
                    format!("type mismatch resolving `<{ty} as {bound}>::{item} == {expected}`")
                };
                return Err(Error::StdPath {
                    code: "E0271",
                    message: message.into(),
                    label: Some(format!("expected `{expected}`, found `{actual}`").into()),
                    note: None,
                    reference: written,
                });
            }
        }
        Ok(())
    }

    /// The generic traits among the bounds of the associated type `name` of
    /// `trait_name`, with their arguments for the implementing type `base`:
    /// `(Into, [String])` of `type Item: Into<String>;`.
    pub(super) fn associated_bound_instances(
        &self,
        trait_name: &str,
        name: &str,
        base: &Ty,
    ) -> Vec<(ImmutableString, Vec<Ty>)> {
        let Some((_, declared)) = self.models.traits.get(trait_name) else {
            return Vec::new();
        };
        let Some(index) = declared
            .associated
            .iter()
            .position(|declared| declared.text == name)
        else {
            return Vec::new();
        };
        let substitution = BTreeMap::from([(ImmutableString::from("Self"), base.clone())]);
        declared
            .associated_bound_arguments
            .get(index)
            .into_iter()
            .flatten()
            .map(|(bound, arguments)| {
                let arguments = arguments
                    .iter()
                    .map(|ty| instantiate(&Ty::from_resolved(ty), &substitution))
                    .collect();
                (bound.clone(), arguments)
            })
            .collect()
    }

    /// The argument lists `ty` is bounded by for the generic trait
    /// `trait_name`: a parameter's bounds (`U: Convert<i64>`), or an
    /// associated type's (`type Item: Into<String>;`).
    pub(super) fn bound_trait_arguments(&self, ty: &Ty, trait_name: &str) -> Vec<Box<[Ty]>> {
        match ty {
            // `impl Into<T>` at its call's `T` (D1109).
            Ty::Param(_, Parameter::Opaque(captured)) => self
                .models
                .opaque_outputs
                .get(&captured.opaque)
                .into_iter()
                .flat_map(|output| {
                    let substitution = opaque_substitution(output, &captured.arguments);
                    output
                        .bounds
                        .trait_arguments
                        .iter()
                        .filter(|(bound, _)| bound == trait_name)
                        .map(move |(_, arguments)| {
                            arguments
                                .iter()
                                .map(|ty| instantiate(&Ty::from_resolved(ty), &substitution))
                                .collect()
                        })
                        .collect::<Vec<_>>()
                })
                .collect(),
            Ty::Param(name, _) => self
                .generic_trait_arguments
                .get(&(name.clone(), trait_name.into()))
                .cloned()
                .unwrap_or_default(),
            Ty::Projection(base, owner_trait, name) => self
                .associated_bound_instances(owner_trait, name, base)
                .into_iter()
                .filter(|(bound, _)| bound == trait_name)
                .map(|(_, arguments)| arguments.into_boxed_slice())
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The bounds of the associated type `name` of the trait `trait_name`:
    /// its capabilities and user traits (`type Output: Clone + Shape;`).
    pub(super) fn associated_bounds(
        &self,
        trait_name: &str,
        name: &str,
    ) -> Option<&(capability::Set, Box<[rawr_runtime::item::Name]>)> {
        let (_, declared) = self.models.traits.get(trait_name)?;
        let index = declared
            .associated
            .iter()
            .position(|declared| declared.text == name)?;
        declared.associated_bounds.get(index)
    }

    /// The function `member` of a user trait bounding `bounded`, a generic
    /// parameter or an associated type, with that trait's name.
    pub(super) fn bound_trait_function(
        &self,
        bounded: &Ty,
        member: &str,
        span: Span,
    ) -> Result<Option<(ImmutableString, item::Function)>, Error> {
        let param = bounded.name(&self.models);
        let mut found = None;
        // A bound's supertraits' functions too, as `T: Ord` has
        // `partial_cmp`.
        let mut traits = self.bound_traits(bounded);
        for trait_name in traits.clone() {
            for parent in supertraits(&self.models, &trait_name) {
                if !traits.contains(&parent) {
                    traits.push(parent);
                }
            }
        }
        for trait_name in &traits {
            let Some((_, declared)) = self.models.traits.get(trait_name) else {
                continue;
            };
            if let Some(function) = declared
                .functions
                .iter()
                .find(|function| function.name.text == member)
            {
                if found.is_some() {
                    return Err(Error::InvalidMethodCall {
                        owner: param,
                        method: member.into(),
                        reason: "multiple applicable items in scope: more than one bound \
                                 trait has it"
                            .into(),
                        call: span,
                    });
                }
                found = Some((trait_name.clone(), function.clone()));
            }
        }
        Ok(found)
    }

    /// `::ok` after `Result`, or `::trim` after `str`: the method a path
    /// names, called or not. A variant (`Option::Some`) or a path that goes
    /// on (`str::from_utf8::<..>`, `Result::Ok::<..>`) is not one.
    pub(super) fn std_method_member(&self) -> Option<ImmutableString> {
        let mut ahead = self.input.clone();
        if !matches!(ahead.next(), Some((Token::DoubleColon, _))) {
            return None;
        }
        let Some((Token::Identifier(member), _)) = ahead.next() else {
            return None;
        };
        if !member.starts_with(|c: char| c.is_ascii_lowercase())
            || matches!(
                ahead.peek(),
                Some((Token::DoubleColon | Token::LessThan, _))
            )
        {
            return None;
        }
        Some((*member).as_str().into())
    }

    /// How the std trait `trait_name`'s function `member` takes `self`, as
    /// std's table declares it: `Some(Some("&mut self"))` for
    /// `Iterator::next`, `Some(None)` for `FromStr::from_str`, `None` when
    /// the trait has no such function.
    pub(super) fn std_receiver(
        &self,
        trait_name: &str,
        member: &str,
    ) -> Option<Option<&'static str>> {
        Some(self.std_trait_function(trait_name, member)?.receiver())
    }

    /// Whether `member` is a method the program declares for the type
    /// `receiver` names through its references: its own, or its trait's.
    /// Whether `member` is a method the crate gives `receiver`'s host type.
    pub(super) fn host_method(&self, receiver: &Ty, member: &ImmutableString) -> bool {
        #[cfg(feature = "rust-import")]
        return self.host_has_member(receiver, member);
        #[cfg(not(feature = "rust-import"))]
        {
            let _ = (receiver, member);
            false
        }
    }

    /// Whether `member` is an inherent member of the crate type
    /// `receiver` is, or refers to, that the build holds no native code
    /// for: a call of it runs from source ([`Self::crate_source_method_call`]),
    /// its turbofish included, as `tree.diff_children::<M, T, R>(..)`.
    pub(super) fn crate_source_member(&self, receiver: &Ty, member: &ImmutableString) -> bool {
        #[cfg(feature = "rust-import")]
        {
            let mut receiver = self.inference.resolve(receiver);
            while let Ty::Reference { target, .. } = receiver {
                receiver = self.inference.resolve(&target);
            }
            let Ty::Host { proof, .. } = receiver else {
                return false;
            };
            let definition = &proof.definition;
            definition.inherent(rawr_runtime::tokenizer::unraw(member))
                && self
                    .models
                    .host_items(&format!("{}::{member}", definition.path()))
                    .is_none()
        }
        #[cfg(not(feature = "rust-import"))]
        {
            let _ = (receiver, member);
            false
        }
    }

    pub(super) fn program_method(&self, receiver: &Ty, member: &ImmutableString) -> bool {
        let mut receiver = self.inference.resolve(receiver);
        while let Ty::Reference { target, .. } | Ty::Boxed(target) = receiver {
            receiver = self.inference.resolve(&target);
        }
        owner_id(&receiver).is_some_and(|id| {
            self.models.method(id, member).is_some()
                || self.models.trait_functions(id, member).is_some()
        })
    }
}

/// The tag of an impl's self type `ty`, as `object::tag` tags the type a
/// program's value is coerced from (D872).
#[cfg(feature = "rust-import")]
fn implementor_tag(ty: &rawr_runtime::host::type_ref::Type) -> Option<String> {
    use rawr_import_vocabulary::classify::representability::convert::{Builtin, Type};
    use rawr_runtime::host::type_ref::{Builtin as Host, Shape};
    let converted = match ty.shape() {
        Shape::Builtin(builtin) => Type::Builtin(match builtin {
            Host::Bool => Builtin::Bool,
            Host::Char => Builtin::Char,
            Host::F64 => Builtin::F64,
            Host::F32 => Builtin::F32,
            Host::I64 => Builtin::I64,
            Host::I8 => Builtin::I8,
            Host::I16 => Builtin::I16,
            Host::I32 => Builtin::I32,
            Host::Isize => Builtin::Isize,
            Host::U8 => Builtin::U8,
            Host::U16 => Builtin::U16,
            Host::U32 => Builtin::U32,
            Host::U64 => Builtin::U64,
            Host::Usize => Builtin::Usize,
            Host::Arguments => Builtin::Arguments,
            _ => return None,
        }),
        Shape::Imported {
            identity,
            arguments,
        } if arguments.is_empty() => Type::Nominal {
            definition: rawr_identity::Definition::authenticated(*identity.as_bytes()),
            arguments: Box::default(),
        },
        _ => return None,
    };
    rawr_import_vocabulary::classify::representability::object::tag(&converted)
}

/// An impl's associated type: its name, its type, and where the impl
/// writes the type.
#[derive(Clone, Copy)]
pub(super) struct Assigned<'a> {
    pub(super) name: &'a rawr_runtime::item::Name,
    pub(super) ty: &'a Ty,
    pub(super) written: Span,
}

/// Whether one of `definitions` is of an impl for a reference (`impl
/// Describe for &Point`), whose Self type its referent's references don't
/// reach through.
pub(super) fn for_references(definitions: &[method::Definition]) -> bool {
    definitions
        .iter()
        .any(|definition| definition.reference_self().is_some())
}
