//! The crate uses a body collects: imported operations and calls, the
//! instances they need, and the script functions that fill their callable
//! slots.

use super::*;

impl<'a> Parser<'a> {
    #[cfg(feature = "rust-import")]
    pub(super) fn retain_imported(
        &mut self,
        items: Option<usize>,
        bytes: Option<usize>,
    ) -> Result<(), Error> {
        self.imported
            .as_mut()
            .expect("imported evidence retains its allocation context")
            .retain_checked(items, bytes)
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn imported_entries<T>(&mut self, count: usize) -> Result<Vec<T>, Error> {
        self.imported
            .as_mut()
            .expect("imported evidence retains its allocation context")
            .entries(count)
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn reserve_imported_use(
        &mut self,
        path_bytes: usize,
        selector: &rawr_identity::Selector,
    ) -> Result<usize, Error> {
        let retained = std::mem::size_of::<ImportedUse>()
            .checked_add(path_bytes)
            .and_then(|bytes| bytes.checked_add(selector.retained_bytes()?));
        let result = self
            .imported
            .as_mut()
            .expect("only an imported compilation reserves imported uses")
            .allocation
            .retain_checked(Some(1), retained);
        if let Err(error) = result {
            self.imported
                .as_mut()
                .expect("guard proves an imported allocation context")
                .failure
                .replace(rawr_resolve::imported_refusal(error));
            return Err(Error::LoweringUnavailable {
                item: "<imported allocation>".into(),
                body: Span::NONE,
            });
        }
        let context = self
            .imported
            .as_mut()
            .expect("guard proves an imported allocation context");
        if context.uses.try_reserve_exact(1).is_err() {
            context
                .failure
                .replace(rawr_import_vocabulary::Error::Allocation);
            return Err(Error::LoweringUnavailable {
                item: "<imported allocation>".into(),
                body: Span::NONE,
            });
        }
        Ok(context.uses.len())
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn push_imported_op(
        &mut self,
        path: &str,
        selector: &rawr_identity::Selector,
        operation: Option<ImportedOperation>,
        span: Span,
    ) -> Result<String, Error> {
        if self.imported.is_some() {
            let helper = self.collect_imported_op(path, selector, operation.as_ref(), span)?;
            if self.symbolic_only {
                return Ok(helper);
            }
        }
        let Some(operation) = operation else {
            return Ok(String::new());
        };
        Ok(self.push_op(Op::Imported {
            path: path.into(),
            selector: selector.clone(),
            operation,
            span,
        }))
    }

    /// The path a use of the item at `path` that `selector` names is
    /// recorded at, which a runner's build must hold byte for byte: an
    /// associated const by its type's one path, as a struct's field is,
    /// since the floor's binding names it in the type's own module and a
    /// body may name it through its crate root's re-export
    /// (`iced_core::Size::ZERO` is `iced_core::size::Size::ZERO`), and
    /// any other item by `path` itself.
    #[cfg(feature = "rust-import")]
    fn used_path(&self, path: &str, selector: &rawr_identity::Selector) -> ImmutableString {
        if !matches!(selector, rawr_identity::Selector::AssociatedConstant { .. }) {
            return path.into();
        }
        path.rsplit_once("::")
            .and_then(|(owner, name)| {
                let route = self.models.host.imported_type_path(owner)?;
                Some(format!("{route}::{name}").into())
            })
            .unwrap_or_else(|| path.into())
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn collect_imported_op(
        &mut self,
        path: &str,
        selector: &rawr_identity::Selector,
        operation: Option<&ImportedOperation>,
        span: Span,
    ) -> Result<String, Error> {
        if let Some(operation) = operation {
            operation.collect_dependencies(
                self.imported
                    .as_mut()
                    .expect("imported lowering retains its dependency ledger")
                    .dependencies,
            );
        }
        // A use whose selector names no item, as a type's variant or field,
        // is told apart from another item's by its path, which a runner's
        // build must hold byte for byte. The compile a runner is built for
        // and the runner's own compile reach a re-exported item through
        // different registries, which can each take another route to it,
        // so each names the type by its one path: `iced::theme::Mode::
        // Light` is the variant of the one `Mode` whatever route it took.
        // A row the runner holds for the type at another crate's path is
        // that one, as the floor's `__rawr_source_iced_core::Shadow` is
        // the program's `iced::Shadow` through iced_winit's `core`.
        let path: ImmutableString = match selector {
            rawr_identity::Selector::Declaration
            | rawr_identity::Selector::StructConstructor(_)
            | rawr_identity::Selector::StructField(_)
            | rawr_identity::Selector::EnumVariant { .. } => self
                .models
                .host
                .structural_route(path, selector)
                .map_or_else(|| path.into(), Into::into),
            _ => self.used_path(path, selector),
        };
        let index = self.reserve_imported_use(path.len(), selector)?;
        let context = self
            .imported
            .as_mut()
            .expect("imported lowering retains its allocation context");
        if let Some(operation) = operation {
            let types = operation.instance(&self.inference);
            if !types.is_empty() {
                self.pending_structural.push((index, types, span));
            }
        }
        let selector = match selector.try_clone() {
            Ok(selector) => selector,
            Err(error) => {
                context.failure.replace(error.into());
                return Err(Error::LoweringUnavailable {
                    item: "<imported allocation>".into(),
                    body: Span::NONE,
                });
            }
        };
        context.uses.push(ImportedUse {
            source: context.source,
            path,
            definition: None,
            selector,
            types: Box::default(),
            open: false,
            beyond_class: false,
            unlent: false,
            constants: Box::default(),
            functions: Box::default(),
            mappers: Box::default(),
            callable: false,
            slots: Box::default(),
            fillers: Box::default(),
            application: None,
            stand_in_row: false,
            span,
        });
        Ok(format!("{SENTINEL}{index}"))
    }

    /// Keep the row the runner's stand-in `stand_in` of the crate trait
    /// `trait_name` holds a native value of `hidden` by, a program
    /// callable's output it converts at `span`, as the body's use
    /// (`ImportedUse::stand_in_row`, D1200.2).
    #[cfg(feature = "rust-import")]
    pub(super) fn stand_in_row(
        &mut self,
        trait_name: &str,
        stand_in: rawr_import_vocabulary::classify::representability::convert::Type,
        hidden: rawr_import_vocabulary::classify::representability::convert::Type,
        span: Span,
    ) -> Result<(), Error> {
        let selector = rawr_identity::Selector::Unavailable;
        self.reserve_imported_use(trait_name.len(), &selector)?;
        let context = self
            .imported
            .as_mut()
            .expect("imported lowering retains its allocation context");
        context.uses.push(ImportedUse {
            source: context.source,
            path: trait_name.into(),
            definition: None,
            selector,
            types: Box::new([stand_in, hidden]),
            open: false,
            beyond_class: false,
            unlent: false,
            constants: Box::default(),
            functions: Box::default(),
            mappers: Box::default(),
            callable: false,
            slots: Box::default(),
            fillers: Box::default(),
            application: None,
            stand_in_row: true,
            span,
        });
        Ok(())
    }

    /// The native uses a template's generic read reached at types that
    /// are the crates' alone (`all_native`), which every instance of the
    /// template makes: its calls collected so far and its structural uses
    /// whose types are settled. A read stops at the first thing it can't
    /// lower generically, so what it reached is what it gives.
    #[cfg(feature = "rust-import")]
    pub(super) fn all_native_uses(&mut self) -> Vec<ImportedUse> {
        self.reached_uses(|using| {
            using
                .types
                .iter()
                .all(rawr_import_vocabulary::classify::representability::convert::Type::all_native)
                && using.functions.is_empty()
                && using.mappers.is_empty()
                && using.slots.is_empty()
                && !using.callable
        })
    }

    /// The native uses a demand read reached at settled types (decision
    /// 3): the runner's stand-ins for the program's types among them, as
    /// `crate::Message`, and a call that takes a closure, whose adapter
    /// takes it whatever it is. One that fills a slot or takes one of the
    /// program's functions is the program's to make.
    #[cfg(feature = "rust-import")]
    pub(super) fn demanded_uses(&mut self) -> Vec<ImportedUse> {
        self.reached_uses(demanded)
    }

    /// The uses a read reached that `keep` keeps: its calls collected so
    /// far and its structural uses whose types are settled.
    #[cfg(feature = "rust-import")]
    fn reached_uses(&mut self, keep: impl Fn(&ImportedUse) -> bool) -> Vec<ImportedUse> {
        let ops = std::mem::take(&mut self.ops);
        for op in &ops {
            if let Op::Intrinsic { operation } = op
                && operation.item.imported_identity().is_some()
            {
                let _ = self.collect_imported_call(operation);
            }
        }
        // Types settle in place, and the uses leave: their identities go.
        self.members.forget();
        let mut unsettled = BTreeSet::new();
        for (index, instance, span) in std::mem::take(&mut self.pending_structural) {
            let Some(context) = self.imported.as_mut() else {
                break;
            };
            let types = instance
                .iter()
                .map(|ty| imported_surface_type(&self.inference, &self.models, ty, span, context))
                .collect::<Result<Box<[_]>, _>>();
            match types {
                Ok(types) => context.uses[index].types = types,
                Err(_) => {
                    unsettled.insert(index);
                }
            }
        }
        let Some(context) = self.imported.as_mut() else {
            return Vec::new();
        };
        std::mem::take(&mut *context.uses)
            .into_iter()
            .enumerate()
            .filter(|(index, using)| !unsettled.contains(index) && keep(using))
            .map(|(_, using)| using)
            .collect()
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn finish_structural_instances(&mut self) -> Result<(), Error> {
        self.finish_projections();
        for (parameter, default, span) in std::mem::take(&mut self.structural_defaults) {
            if matches!(self.inference.resolve(&parameter), Ty::Infer(_)) {
                self.require_type(&parameter, &default, span)?;
            }
        }
        // Types settle in place: the uses' identities go with them.
        self.members.forget();
        let Some(context) = self.imported.as_mut() else {
            return Ok(());
        };
        for (index, instance, span) in std::mem::take(&mut self.pending_structural) {
            let mut types = Vec::with_capacity(instance.len());
            for ty in instance.iter() {
                types.push(imported_surface_type(
                    &self.inference,
                    &self.models,
                    ty,
                    span,
                    context,
                )?);
            }
            context.uses[index].types = types.into_boxed_slice();
        }
        Ok(())
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn validate_profile_mapper_output(
        &self,
        invocation: &rawr_runtime::host::item::Definition,
        owner: &rawr_runtime::host::facade::Dependency,
        mapper_output: &Ty,
        output: &Ty,
        span: Span,
    ) -> Result<(), Error> {
        // The call gives a crate type of the message the program's function
        // builds, as iced's `TextInput<Message>` from `on_input`; any other
        // shape is a use Rawr can't carry yet.
        let carried = matches!(mapper_output, Ty::Script(..))
            && matches!(
                self.inference.resolve(output),
                Ty::Host { proof, arguments }
                    if proof.owner.as_ref() == Some(owner)
                        && matches!(
                            arguments.as_ref(),
                            [Ty::ProfileMessage { script, seal, .. }]
                                if script.as_ref() == mapper_output && *seal != [0; 16]
                        )
            );
        if carried {
            Ok(())
        } else {
            Err(Error::InvalidHostOperation {
                item: invocation.path().into(),
                reason: UNSUPPORTED_MESSAGE_FUNCTION.into(),
                operation: span,
            })
        }
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn collect_imported_ops(&mut self, ops: &[Op]) -> Result<(), Error> {
        if self.imported.is_some() {
            for op in ops {
                if let Op::Intrinsic { operation } = op {
                    if operation.item.imported_identity().is_some() {
                        // A demand read keeps each call it can settle: one
                        // on a parameter it leaves open adds nothing.
                        match self.collect_imported_call(operation) {
                            Err(_) if self.demand.is_some() => {}
                            collected => collected?,
                        }
                    } else if self.symbolic_only {
                        self.collect_symbolic_call(operation);
                    }
                }
            }
        }
        Ok(())
    }

    /// A crate value a call of the body takes or gives whose type still
    /// holds a variable now the body's types are settled, as the message of
    /// a `Row<'_, _>` no use fixes: rustc can't infer it either, so it is
    /// rustc's E0282 at the first `let` whose type holds the variable, or
    /// at the call for the item's parameter that holds it, never a runner
    /// that names `_` where cargo refuses it (#1404).
    #[cfg(feature = "rust-import")]
    pub(super) fn refuse_open_crate_values(&self, ops: &[Op]) -> Result<(), Error> {
        if self.imported.is_none() {
            return Ok(());
        }
        for op in ops {
            let Op::Intrinsic { operation } = op else {
                continue;
            };
            if operation.item.imported_identity().is_none() {
                continue;
            }
            let values = operation
                .operands
                .iter()
                .map(|(ty, at, _)| (ty, *at))
                .chain([(&operation.output, operation.span)]);
            for (ty, at) in values {
                let ty = self.inference.resolve(ty);
                if !matches!(ty, Ty::Host { .. }) {
                    continue;
                }
                let Some(unknown) = first_inference(&ty) else {
                    continue;
                };
                return Err(self.unsettled(&unknown, at, None).unwrap_or_else(|| {
                    let parameter = operation
                        .requirements
                        .iter()
                        .find(|(_, ty, _)| {
                            contains(&self.inference.resolve(ty), &|inner| *inner == unknown)
                        })
                        .map_or_else(
                            || ty.name(&self.models),
                            // As rustc spells it, as `impl Into<Size>`.
                            |(name, ..)| operation.item.signature().shown(name).into(),
                        );
                    Error::TypeAnnotationsNeeded {
                        parameter,
                        reference: at,
                    }
                }));
            }
        }
        Ok(())
    }

    /// Symbolic lowering keeps no ops, so it records the facade dependencies the
    /// executable call to a facade item would carry.
    #[cfg(feature = "rust-import")]
    pub(super) fn collect_symbolic_call(&mut self, operation: &IntrinsicOperation) {
        let dependencies = &mut *self
            .imported
            .as_mut()
            .expect("imported lowering retains its dependency ledger")
            .dependencies;
        dependencies.insert(operation.owner.clone());
        for (ty, _, _) in operation.operands.iter() {
            if !ty.is_imported_static_operand() {
                self.inference
                    .resolve(ty)
                    .collect_dependencies(dependencies);
            }
        }
        self.inference
            .resolve(&operation.output)
            .collect_dependencies(dependencies);
    }

    /// The trait's arguments a call of its method over its `Self`
    /// (`surface::member`) on `receiver` leaves open, from the body's
    /// param-env, as rustc selects `W: Widget<Message, ..>` for
    /// `self.content.size()` in an instance at `W = Text`.
    #[cfg(feature = "rust-import")]
    fn fix_member_by_param_env(
        &mut self,
        item: &rawr_runtime::host::item::Definition,
        ordered: &[&(ImmutableString, Ty, rawr_runtime::capability::Set)],
        receiver: Option<&Ty>,
    ) {
        let path = item.path();
        let (Some((trait_path, _)), Some(receiver)) =
            (path.rsplit_once("::__rawr_self::"), receiver)
        else {
            return;
        };
        let Some(header) = rawr_runtime::host::path::Path::parse(trait_path)
            .ok()
            .and_then(|path| self.models.host.trait_header(&path).cloned())
        else {
            return;
        };
        let Some(arguments) = header
            .parameters()
            .iter()
            .map(|name| {
                ordered
                    .iter()
                    .find(|(candidate, ..)| candidate == name)
                    .map(|(_, ty, _)| ty.clone())
            })
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let mut receiver = self.inference.resolve(receiver);
        while let Ty::Reference { target, .. } = receiver {
            receiver = self.inference.resolve(&target);
        }
        self.fix_by_param_env(&receiver, header.identity(), &arguments);
    }

    /// The parameters a crate impl's own method on `receiver` leaves open
    /// that none of its inputs or its output names, from the body's
    /// param-env, as rustc's generic body calls `self.content.draw(..)`
    /// under `W: Widget<Message, ..>` at the program's `Message` where the
    /// instance's `W` is iced's `Text`, whose impl is at any `Message`.
    /// The impl's header gives its trait's arguments at the impl's own
    /// parameters.
    #[cfg(feature = "rust-import")]
    fn fix_impl_member_by_param_env(
        &mut self,
        item: &rawr_runtime::host::item::Definition,
        ordered: &[&(ImmutableString, Ty, rawr_runtime::capability::Set)],
        receiver: Option<&Ty>,
    ) {
        let (Some(identity), Some(receiver)) = (item.trait_of().copied(), receiver) else {
            return;
        };
        if !ordered
            .iter()
            .any(|(_, ty, _)| contains_inference(&self.inference.resolve(ty)))
        {
            return;
        }
        // The receiver after each autoderef step, innermost first: a `&str`
        // impl's `self` is the string's `&str` itself, as rustc's probe
        // stops at the `&str` for `impl Widget<..> for &str`.
        let mut receivers = vec![self.inference.resolve(receiver)];
        while let Some(Ty::Reference { target, .. }) = receivers.last() {
            let target = self.inference.resolve(target);
            receivers.push(target);
        }
        // A string a text member takes `&mut` as a `String` (`surface::
        // text`) is the `&str` a bound names too: Rawr's string is one type
        // for both.
        if receivers.last() == Some(&Ty::String) {
            receivers.push(Ty::Str);
        }
        for receiver in receivers.into_iter().rev() {
            if self.fix_impl_member_at(identity, ordered, &receiver) {
                return;
            }
        }
    }

    /// [`Self::fix_impl_member_by_param_env`] at one `receiver`: whether
    /// the body's param-env bounds it by the trait `identity` and one of
    /// the trait's impl headers fits it.
    #[cfg(feature = "rust-import")]
    fn fix_impl_member_at(
        &mut self,
        identity: [u8; 32],
        ordered: &[&(ImmutableString, Ty, rawr_runtime::capability::Set)],
        receiver: &Ty,
    ) -> bool {
        let receiver = receiver.clone();
        let Some(given) = self.param_env_arguments(&receiver, identity) else {
            return false;
        };
        let headers = self
            .models
            .host
            .owned_impl_headers(identity)
            .map(|(header, owner)| (header.clone(), owner.cloned()))
            .collect::<Vec<_>>();
        let mut fitting = Vec::new();
        for (header, owner) in headers {
            let Some(mut parameters) = impl_parameters(header.parameters(), ordered) else {
                continue;
            };
            let Ok(self_type) = self.instantiate_host_type(
                header.self_type(),
                &mut parameters,
                "impl",
                Span::NONE,
                owner.as_ref(),
                None,
            ) else {
                continue;
            };
            // An impl for `&str` is Rawr's string's, whichever of its
            // types the call holds it as (`surface::text`).
            let text = self.inference.resolve(&self_type).is_text() && receiver.is_text();
            if !text && !self.unifies(&self_type, &receiver) {
                continue;
            }
            let Ok(arguments) = header
                .arguments()
                .iter()
                .map(|argument| {
                    self.instantiate_host_type(
                        argument,
                        &mut parameters,
                        "impl",
                        Span::NONE,
                        owner.as_ref(),
                        None,
                    )
                })
                .collect::<Result<Vec<_>, _>>()
            else {
                continue;
            };
            // Each facade that holds the impl gives its header: one impl.
            let arguments = arguments
                .iter()
                .map(|argument| self.inference.resolve(argument))
                .collect::<Vec<_>>();
            if !fitting.contains(&arguments) {
                fitting.push(arguments);
            }
        }
        let Ok([arguments]) = <[_; 1]>::try_from(fitting) else {
            return false;
        };
        if given.len() == arguments.len()
            && given
                .iter()
                .zip(&arguments)
                .all(|(given, argument)| self.unifies(given, argument))
        {
            for (given, argument) in given.iter().zip(&arguments) {
                let _ = self.unify_type(given, argument);
            }
        }
        true
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn collect_imported_call(
        &mut self,
        operation: &IntrinsicOperation,
    ) -> Result<(), Error> {
        let IntrinsicOperation {
            item,
            owner,
            requirements,
            operands,
            output,
            span,
            stand_ins,
            coerced,
            ..
        } = operation;
        let span = *span;
        let arguments = operands.iter().filter(|(_, _, receiver)| !*receiver);
        {
            let dependencies = &mut *self
                .imported
                .as_mut()
                .expect("imported lowering retains its dependency ledger")
                .dependencies;
            dependencies.insert(owner.clone());
            for (_, ty, _) in requirements.iter() {
                self.inference
                    .resolve(ty)
                    .collect_dependencies(dependencies);
            }
            for (ty, _, _) in operands.iter() {
                self.inference
                    .resolve(ty)
                    .collect_dependencies(dependencies);
            }
            self.inference
                .resolve(output)
                .collect_dependencies(dependencies);
        }
        let selector = item
            .imported_identity()
            .expect("guard proves an imported selector");
        let path = self.used_path(&item.path(), selector);
        self.reserve_imported_use(path.len(), selector)?;
        let mapper_count = arguments
            .clone()
            .filter(|(ty, _, _)| {
                matches!(self.inference.resolved_ref(ty), Ty::ProfileMapper { .. })
            })
            .count();
        let mut mappers = self.imported_entries(mapper_count)?;
        for (position, (ty, argument_span, _)) in arguments.clone().enumerate() {
            let Ty::ProfileMapper {
                output: mapper_output,
                seal,
                ..
            } = self.inference.resolve(ty)
            else {
                continue;
            };
            self.validate_profile_mapper_output(
                item,
                owner,
                &mapper_output,
                output,
                *argument_span,
            )?;
            mappers.push(ImportedMapperUse {
                position: u32::try_from(position).expect("a call's argument count fits in u32"),
                seal,
                span: *argument_span,
            });
        }
        if mappers.len() > 1 {
            return Err(Error::InvalidHostOperation {
                item: item.path().into(),
                reason: "passing more than one of the program's functions that build its \
                         message to one call is not supported in Rawr yet"
                    .into(),
                operation: span,
            });
        }
        // The instance's types in the item's declared parameter order, and
        // its const lengths (#1330).
        let constants = self
            .imported_constants(item, requirements)
            .ok_or_else(|| unknown_const_argument(item, span))?;
        let ordered = instance_parameters(item, requirements);
        // A demand read takes them as the program's check does, so its
        // uses are the ones a later instance's check makes (decision 3).
        if !self.collecting_instances || self.demand.is_some() {
            let receiver = operands.first().map(|(ty, ..)| ty);
            self.fix_member_by_param_env(item, &ordered, receiver);
            self.fix_impl_member_by_param_env(item, &ordered, receiver);
        }
        // A demand read's call through a bound on a parameter it leaves
        // open binds the native impls' members before its own use, which
        // the open parameter keeps from crossing.
        if self.demand.is_some() {
            self.bind_exact_instances(item, (requirements, coerced), span);
        }
        let mut types = self.imported_entries(ordered.len())?;
        // A parameter the crate declares that the check leaves open and
        // none of the item's inputs names, as `M` of `walked<M>(item: impl
        // Diffed<M>)`: the runner's adapter has no argument for rustc to
        // infer it from (D1120.2). One an input names is rustc's to infer
        // from that argument, and an argument's `impl Trait` the importer
        // erases, as `impl IntoIterator` given an opaque iterator, is the
        // adapter's own.
        let open = ordered.iter().any(|(name, ty, _)| {
            matches!(self.inference.resolve(ty), Ty::Infer(_))
                && item.signature().shown(name) == name.as_str()
                && !item
                    .signature()
                    .parameters()
                    .iter()
                    .any(|input| input.mentions_parameter(name))
        });
        let beyond_class = ordered
            .iter()
            .any(|(name, ty, requirements)| self.beyond_class(item, name, ty, *requirements));
        for (name, ty, _) in ordered {
            if reaches_param(&self.inference.resolve(ty)) {
                self.reaches_host = true;
            }
            // A trait's argument the call of the trait's method leaves open
            // that none of the method's inputs or its output names, as `M`
            // of `<Label as Diffed<_>>::label(&mut self)`, is one rustc
            // can't infer where the runner calls the method either (E0282).
            if matches!(self.inference.resolve(ty), Ty::Infer(_))
                && !self.collecting_instances
                && rawr_import_vocabulary::surface::member::declared(&item.path())
                && !item
                    .signature()
                    .parameters()
                    .iter()
                    .chain(std::iter::once(item.signature().output()))
                    .any(|ty| ty.mentions_parameter(name))
            {
                return Err(Error::InvalidHostOperation {
                    item: rawr_import_vocabulary::surface::member::written(&item.path()).into(),
                    reason: format!(
                        "type annotations needed: cannot infer type of the type parameter \
                         `{}` (E0282)",
                        item.signature().shown(name)
                    )
                    .into(),
                    operation: span,
                });
            }
            let length = self.related_array_length(item, name, ty);
            let convert = if fixed_parameter(item, name) {
                fixed_surface_type
            } else {
                imported_surface_type
            };
            let surface = convert(
                &self.inference,
                &self.models,
                ty,
                span,
                self.imported
                    .as_mut()
                    .expect("imported lowering retains allocation authority"),
            )
            .map_err(|error| match error {
                // Which of the item's parameters it is.
                Error::InvalidHostOperation {
                    reason, operation, ..
                } => Error::InvalidHostOperation {
                    item: format!("{}'s `{name}`", item.path()).into(),
                    reason,
                    operation,
                },
                error => error,
            })?;
            let mut surface = super::object_stand_in::standing_in(surface, name, stand_ins);
            fix_array_length(&mut surface, length);
            types.push(surface);
        }
        let types = types.into_boxed_slice();
        let function_count = arguments
            .clone()
            .filter(|(ty, _, _)| {
                matches!(
                    self.inference.resolved_ref(ty),
                    Ty::ImportedFunctionItem { item: Some(_), .. }
                )
            })
            .count();
        let mut functions = self.imported_entries(function_count)?;
        for (position, (ty, _, _)) in arguments.enumerate() {
            let Ty::ImportedFunctionItem {
                item: Some(function),
                ..
            } = self.inference.resolved_ref(ty)
            else {
                continue;
            };
            let selector = function
                .item
                .imported_identity()
                .expect("function-item proof retains an imported selector");
            let bytes = function
                .item
                .imported_path_len()
                .and_then(|bytes| bytes.checked_add(selector.retained_bytes()?));
            self.imported
                .as_mut()
                .expect("imported lowering retains allocation authority")
                .retain_checked(Some(0), bytes)?;
            let mut instance = Vec::new();
            if instance
                .try_reserve_exact(function.parameters.len())
                .is_err()
            {
                return Err(self
                    .imported
                    .as_mut()
                    .expect("imported lowering retains allocation authority")
                    .allocation_failure(rawr_import_vocabulary::Error::Allocation));
            }
            for (name, ty) in &function.parameters {
                instance.push(
                    imported_surface_type(
                        &self.inference,
                        &self.models,
                        ty,
                        function.span,
                        self.imported
                            .as_mut()
                            .expect("imported lowering retains allocation authority"),
                    )
                    .map_err(|error| match error {
                        Error::InvalidHostOperation {
                            reason, operation, ..
                        } => Error::InvalidHostOperation {
                            item: format!("{}'s `{name}`", function.item.path()).into(),
                            reason,
                            operation,
                        },
                        error => error,
                    })?,
                );
            }
            functions.push(ImportedFunctionUse {
                types: instance.into_boxed_slice(),
                position: u32::try_from(position).expect("a call's argument count fits in u32"),
                path: function.item.path().into(),
                selector: function
                    .item
                    .imported_identity()
                    .expect("function-item proof retains an imported selector")
                    .try_clone()
                    .map_err(|error| {
                        self.imported
                            .as_mut()
                            .expect("imported lowering retains allocation authority")
                            .failure
                            .replace(error.into());
                        Error::LoweringUnavailable {
                            item: item.path().into(),
                            body: span,
                        }
                    })?,
                span: function.span,
            });
        }
        let slots = self.crossing_slots(
            item,
            operands
                .iter()
                .filter(|(_, _, receiver)| !*receiver)
                .map(|(ty, _, _)| ty.clone()),
        );
        let unlent = self.unlent(&slots, operands);
        // A function pointer input takes a function item that coerces to
        // it, as rustc coerces one that captures nothing: a script function
        // Rawr knows by name, by its own slot (D594), or a crate's function
        // by its path, which is native and so passes its own pointer, as
        // `Subscription::run(rawr_hot::generations)` does. A value of a
        // function pointer type, or a closure that captures, has neither.
        for &position in item.signature().slotted() {
            let named = slots
                .iter()
                .any(|slot| slot.position() == position && !slot.is_closure() && !slot.is_native())
                || functions
                    .iter()
                    .any(|function| function.position == position);
            if !named {
                let operation = usize::try_from(position)
                    .ok()
                    .and_then(|position| {
                        operands
                            .iter()
                            .filter(|(_, _, receiver)| !*receiver)
                            .nth(position)
                    })
                    .map_or(span, |(_, argument_span, _)| *argument_span);
                return Err(Error::InvalidHostOperation {
                    item: item.path().into(),
                    reason: "passing anything but a named function that captures nothing \
                             where a crate function takes a function pointer is not supported \
                             in Rawr yet"
                        .into(),
                    operation,
                });
            }
        }
        let context = self
            .imported
            .as_mut()
            .expect("imported lowering retains its allocation context");
        let selector = selector.try_clone().map_err(|error| {
            context.failure.replace(error.into());
            Error::LoweringUnavailable {
                item: item.path().into(),
                body: span,
            }
        })?;
        context.uses.push(ImportedUse {
            source: context.source,
            path,
            definition: None,
            selector,
            types,
            open,
            beyond_class,
            unlent,
            constants,
            functions: functions.into_boxed_slice(),
            mappers: mappers.into_boxed_slice(),
            callable: item.signature().takes_callable(),
            slots: slots.iter().map(|slot| slot.served()).collect(),
            fillers: slots,
            application: item.application().copied(),
            stand_in_row: false,
            span,
        });
        if self.demand.is_none() {
            self.bind_exact_instances(item, (requirements, coerced), span);
            if !self.models.crate_source() {
                for ty in operands
                    .iter()
                    .map(|(ty, ..)| ty)
                    .chain(std::iter::once(output))
                {
                    self.expose_private_fields(ty, span)?;
                }
            }
        }
        Ok(())
    }

    /// Each private field of the crate struct instance `ty` names, through
    /// any borrows, as a use of the field's place at that instance, so the
    /// runner holds the field's read, lenders and store from its first
    /// build (D1193.3). A native call that takes or gives such a value
    /// exposes it, as `MinHeap::<(u64, usize)>::new()` gives the heap a
    /// save may then run `decrease_key` on from the crate's source, which
    /// reaches `self.data` with nothing rebuilt (D1197.3, #2807). An
    /// instance the body leaves open exposes nothing.
    #[cfg(feature = "rust-import")]
    fn expose_private_fields(&mut self, ty: &Ty, span: Span) -> Result<(), Error> {
        let mut ty = self.inference.resolve(ty);
        while let Ty::Reference { target, .. } = ty {
            ty = self.inference.resolve(&target);
        }
        let Ty::Host { proof, arguments } = ty else {
            return Ok(());
        };
        let definition = &proof.definition;
        let rawr_runtime::host::type_def::Shape::Struct { fields, .. } = definition.shape() else {
            return Ok(());
        };
        let private = fields
            .iter()
            .filter(|field| !field.public())
            .filter_map(rawr_runtime::host::type_def::Field::imported_identity)
            .collect::<Vec<_>>();
        if private.is_empty() {
            return Ok(());
        }
        let Some(context) = self.imported.as_mut() else {
            return Ok(());
        };
        let Ok(types) = arguments
            .iter()
            .map(|argument| {
                imported_surface_type(&self.inference, &self.models, argument, span, context)
            })
            .collect::<Result<Box<[_]>, _>>()
        else {
            return Ok(());
        };
        if !types
            .iter()
            .all(rawr_import_vocabulary::classify::representability::convert::Type::all_native)
        {
            return Ok(());
        }
        let owner = definition.path();
        for selector in private {
            let path: ImmutableString = self
                .models
                .host
                .structural_route(&owner, selector)
                .map_or_else(|| owner.as_str().into(), Into::into);
            self.reserve_imported_use(path.len(), selector)?;
            let context = self
                .imported
                .as_mut()
                .expect("imported lowering retains its allocation context");
            let selector = selector.try_clone().map_err(|error| {
                context.failure.replace(error.into());
                Error::LoweringUnavailable {
                    item: owner.as_str().into(),
                    body: span,
                }
            })?;
            context.uses.push(ImportedUse {
                source: context.source,
                path,
                definition: None,
                selector,
                types: types.clone(),
                open: false,
                beyond_class: false,
                unlent: false,
                constants: Box::default(),
                functions: Box::default(),
                mappers: Box::default(),
                callable: false,
                slots: Box::default(),
                fillers: Box::default(),
                application: None,
                stand_in_row: false,
                span,
            });
        }
        Ok(())
    }

    /// Whether rule C's test (a) fails the use of `item` whose parameter
    /// `name` is `ty`, with `requirements` (D1125.2(a), D1136): `ty` is a
    /// program type the runner holds as its class, and a bound asks of it
    /// what no value of it gives, as `Default` or `FromStr` make a value
    /// from none, or what the class doesn't forward, as `Copy` (D1124.3) or
    /// `Hash`. A structural bound, which a tuple or a crate type has of its
    /// parts, fails at any type that holds a program type.
    #[cfg(feature = "rust-import")]
    fn beyond_class(
        &self,
        item: &rawr_runtime::host::item::Definition,
        name: &ImmutableString,
        ty: &Ty,
        requirements: capability::Set,
    ) -> bool {
        use capability::Kind;
        let ty = self.inference.resolve(ty);
        let classed = |ty: &Ty| {
            matches!(ty, Ty::Script(definition, _)
                if self.models.holder(*definition).is_proxy())
        };
        // What the class lacks of the std traits the runner's generator
        // implements for it (`CLASS_TRAITS`, D1137.4).
        let lacks =
            |kind: &Kind| !rawr_import_vocabulary::class::CLASS_TRAITS.contains(&kind.name());
        let structural = [
            Kind::Copy,
            Kind::Clone,
            Kind::Debug,
            Kind::PartialEq,
            Kind::Eq,
            Kind::PartialOrd,
            Kind::Ord,
            Kind::Hash,
        ];
        let made_by_relation = || {
            item.signature().relations().iter().any(|relation| {
                relation.parameter() == name.as_str()
                    && relation
                        .std_trait()
                        .and_then(|path| path.rsplit("::").next())
                        .is_some_and(asks_beyond_class)
            })
        };
        if classed(&ty)
            && (requirements
                .iter()
                .any(|kind| asks_beyond_class(kind.name()))
                || made_by_relation())
        {
            return true;
        }
        // The program's impl the bound selects, through a crate's impl for
        // a borrow of it too, as `canvas(self)` of a `&self` view takes.
        let owned = self.inference.resolve(without_references(&ty));
        if let Ty::Script(definition, _) = &owned
            && classed(&owned)
            && self.associated_beyond_class(item, name, *definition)
        {
            return true;
        }
        structural
            .iter()
            .filter(|kind| lacks(kind))
            .any(|kind| requirements.contains(*kind))
            && contains(&ty, &classed)
    }

    /// Whether the bound of `item`'s parameter `name` on a crate trait is
    /// met at the program type `definition` only by a program impl the
    /// runner can't write (`surface::associated_beyond_class`), as
    /// `canvas(program)`'s `P: Program` at a program whose `type State`
    /// the trait bounds by `Default` (D1136, D1137.3).
    #[cfg(feature = "rust-import")]
    fn associated_beyond_class(
        &self,
        item: &rawr_runtime::host::item::Definition,
        name: &ImmutableString,
        definition: rawr_runtime::type_def::Id,
    ) -> bool {
        let host = &self.models.host;
        item.signature()
            .relations()
            .iter()
            .filter(|relation| relation.parameter() == name.as_str())
            .filter_map(|relation| relation.trait_identity())
            .any(|identity| {
                self.models.script_impls.iter().any(|implementation| {
                    matches!(&implementation.owner, resolved::Type::Path(resolved::Path {
                        target: resolved::Target::Script { definition: owner, .. },
                        ..
                    }) if *owner == definition)
                        && rawr_resolve::crate_trait_identity(host, &implementation.path)
                            == Some(identity)
                        && surface::associated_beyond_class(&self.models, implementation)
                })
            })
    }

    /// The script functions that fill `item`'s callable parameters as
    /// slots (D594): each named function or closure that captures nothing,
    /// by its position among the call's arguments. A closure that captures
    /// crosses as a Rust closure that holds what it captured, in a slot of
    /// its own kind ([`Slot::closure`]).
    ///
    /// [`Slot::closure`]: rawr_import_vocabulary::surface::instance::Slot::closure
    #[cfg(feature = "rust-import")]
    pub(super) fn crossing_slots(
        &self,
        item: &rawr_runtime::host::item::Definition,
        arguments: impl Iterator<Item = Ty>,
    ) -> Box<[rawr_import_vocabulary::surface::instance::Slot]> {
        let crossing = item.signature().crossing();
        // A parameter's callable, or a borrow of one, as the `&self` of a
        // trait's method over a callable `Self` takes the function that
        // fills it (`UpdateFn::update` of a blanket impl over `Fn`).
        let callable = |shape: &rawr_runtime::host::type_ref::Shape| match shape {
            rawr_runtime::host::type_ref::Shape::Reference { target, .. } => matches!(
                target.shape(),
                rawr_runtime::host::type_ref::Shape::Callable { .. }
            ),
            shape => matches!(shape, rawr_runtime::host::type_ref::Shape::Callable { .. }),
        };
        // An item of one callable parameter takes a closure that captures
        // in its one closure class; one of several, as iced's `Task::sip`,
        // in a slot of its own kind at each parameter, as the classifier
        // has no one class for it.
        let several = item
            .signature()
            .parameters()
            .iter()
            .filter(|parameter| callable(parameter.shape()))
            .count()
            > 1;
        arguments
            .enumerate()
            .filter_map(|(position, ty)| {
                // A crate's own callable value fills the parameter as
                // itself, boxed (`Slot::native`).
                let ty = match self.inference.resolve(&ty) {
                    Ty::Reference { target, .. } => *target,
                    ty => ty,
                };
                if self.native_callable(&ty).is_some()
                    && item
                        .signature()
                        .parameters()
                        .get(position)
                        .is_some_and(|parameter| callable(parameter.shape()))
                {
                    return Some(rawr_import_vocabulary::surface::instance::Slot::native(
                        u32::try_from(position).unwrap_or(u32::MAX),
                    ));
                }
                if !crossing {
                    return None;
                }
                let Ty::Callable {
                    item: Some(function),
                    ..
                } = self.inference.resolve(&ty)
                else {
                    return None;
                };
                let captures = self
                    .lifted
                    .iter()
                    .find(|closure| closure.key == *function.key())
                    .is_some_and(|closure| !closure.captures.is_empty());
                // A borrowed callable, as the `&self` of a trait's method
                // over a callable `Self`, is no closure class's: one that
                // captures takes a slot of its own kind.
                let borrowed =
                    item.signature()
                        .parameters()
                        .get(position)
                        .is_some_and(|parameter| {
                            matches!(
                                parameter.shape(),
                                rawr_runtime::host::type_ref::Shape::Reference { .. }
                            )
                        });
                if captures && !several && !borrowed {
                    return None;
                }
                let position = u32::try_from(position).unwrap_or(u32::MAX);
                Some(if captures {
                    rawr_import_vocabulary::surface::instance::Slot::closure(position)
                } else {
                    rawr_import_vocabulary::surface::instance::Slot::new(
                        position,
                        &format!("{:?}", function.key()),
                    )
                })
            })
            .collect()
    }

    /// Whether a script function one of `slots` names takes a borrow of a
    /// value no slot lends it (`rawr_import_vocabulary::lends::slot_lends`), among
    /// the call's `operands` (each with whether it is the receiver), as a
    /// program's `show(&i64)` fills `pump`'s `Fn(&F::Unit)` at a `Unit` of
    /// `i64`: no runner holds the use (D1120.2).
    #[cfg(feature = "rust-import")]
    fn unlent(
        &self,
        slots: &[rawr_import_vocabulary::surface::instance::Slot],
        operands: &[(Ty, Span, bool)],
    ) -> bool {
        let mut arguments = operands.iter().filter(|(_, _, receiver)| !*receiver);
        let mut at = 0;
        slots
            .iter()
            .filter(|slot| !slot.is_native())
            .filter_map(|slot| {
                let position = usize::try_from(slot.position()).ok()?;
                let skipped = position.checked_sub(at)?;
                at = position + 1;
                arguments.nth(skipped).map(|argument| (slot, argument))
            })
            .any(|(slot, (ty, _, _))| {
                let Ty::Callable { inputs, .. } = self.inference.resolve(ty) else {
                    return false;
                };
                // A closure in a slot of its own kind takes what a Rust
                // closure the generator writes takes (`closure_lends`).
                let lends = if slot.is_closure() {
                    rawr_import_vocabulary::lends::closure_lends
                } else {
                    rawr_import_vocabulary::lends::slot_lends
                };
                inputs.iter().any(|input| {
                    let Ty::Reference { mutable, target } = self.inference.resolve(input) else {
                        return false;
                    };
                    surface::instance_surface_type(&self.inference, &self.models, &target)
                        .is_some_and(|ty| !lends(mutable, &ty))
                })
            })
    }

    /// The crate functions `arguments` pass, each by its input's position
    /// and its selector's fingerprint, as `.style(theme::text::base)`
    /// passes one: its instance's own, as the generated adapter keys it
    /// (`instance::key_with_items`).
    #[cfg(feature = "rust-import")]
    pub(super) fn function_items(
        &self,
        arguments: impl Iterator<Item = Ty>,
    ) -> Box<[(u32, [u8; 32])]> {
        arguments
            .enumerate()
            .filter_map(|(position, ty)| {
                let Ty::ImportedFunctionItem {
                    item: Some(function),
                    ..
                } = self.inference.resolve(&ty)
                else {
                    return None;
                };
                let selector = function.item.imported_identity()?.fingerprint();
                Some((u32::try_from(position).unwrap_or(u32::MAX), selector))
            })
            .collect()
    }
}

/// Whether a bound of the std trait `name` on a parameter a program type
/// fills asks of it what the runner's class can't answer (rule C (a),
/// D1125.2(a), D1136): its members make `Self` from no value of it, as
/// `Default`, `FromStr` and `From`, or observe its identity, as `Any`,
/// where the class doesn't implement it (`CLASS_TRAITS`, D1137.4). A check
/// asks it of each use at the use's types, and a start of each crate
/// function the program calls from its signature, before any check
/// (D1156.4).
#[cfg(feature = "rust-import")]
pub fn asks_beyond_class(name: &str) -> bool {
    const MADE: [&str; 9] = [
        "Default",
        "Iterator",
        "Error",
        "From",
        "FromStr",
        "FromIterator",
        "Sum",
        "Product",
        "Any",
    ];
    MADE.contains(&name) && !rawr_import_vocabulary::class::CLASS_TRAITS.contains(&name)
}

/// The types an impl member's call gives the parameters of its impl's
/// header, `declared` in the impl's order, from the member's own
/// (`ordered`): each by its name, or, where the member's signature names
/// it by its index (`signature::argument_impl_name`), as a member names a
/// parameter its receiver's type doesn't give, the next of those by
/// index. `None` when they don't pair one to one.
#[cfg(feature = "rust-import")]
fn impl_parameters(
    declared: &[ImmutableString],
    ordered: &[&(ImmutableString, Ty, rawr_runtime::capability::Set)],
) -> Option<BTreeMap<ImmutableString, Ty>> {
    let mut unnamed = ordered
        .iter()
        .filter_map(|(name, ty, _)| {
            let index =
                rawr_import_vocabulary::classify::representability::signature::argument_impl_index(
                    name,
                )?;
            Some((index, ty))
        })
        .collect::<Vec<_>>();
    unnamed.sort_by_key(|(index, _)| *index);
    let mut unnamed = unnamed.into_iter().map(|(_, ty)| ty);
    let mut parameters = BTreeMap::new();
    for name in declared {
        let ty = match ordered.iter().find(|(own, ..)| own == name) {
            Some((_, ty, _)) => ty,
            None => unnamed.next()?,
        };
        parameters.insert(name.clone(), ty.clone());
    }
    unnamed.next().is_none().then_some(parameters)
}

/// Whether a demand read keeps `using` (`Parser::demanded_uses`).
#[cfg(feature = "rust-import")]
pub(super) fn demanded(using: &ImportedUse) -> bool {
    using
        .types
        .iter()
        .all(rawr_import_vocabulary::classify::representability::convert::Type::settled)
        && using.functions.is_empty()
        && using.mappers.is_empty()
        && using.slots.is_empty()
}
