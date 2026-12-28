//! Crate items used in a body: calls of crate functions, methods and
//! macros, crate values and members, and the fields of crate structs.

use super::*;

impl<'a> Parser<'a> {
    pub(super) fn push_intrinsic(
        &mut self,
        item: rawr_runtime::host::item::Definition,
        owner: Option<rawr_runtime::host::facade::Dependency>,
        receiver: Option<&ParsedExpr>,
        arguments: &mut Vec<ParsedExpr>,
        output: Ty,
        requirements: Box<[(ImmutableString, Ty, capability::Set)]>,
        call: Span,
    ) -> Result<String, Error> {
        let owner = owner.ok_or_else(|| Error::InvalidHostOperation {
            item: item.path().into(),
            reason: "calling it by this path is not supported in Rawr yet".into(),
            operation: call,
        })?;
        let facade = owner.fingerprint().clone();
        #[cfg(feature = "rust-import")]
        self.check_into_arguments(&item, &requirements, arguments)?;
        #[cfg(feature = "rust-import")]
        if self.imported.is_some() {
            let count = arguments
                .iter()
                .filter(|argument| argument.ty.is_imported_static_operand())
                .count();
            self.retain_imported(
                Some(count),
                count.checked_mul(std::mem::size_of::<(Ty, Span, bool)>()),
            )?;
        }
        #[cfg(feature = "rust-import")]
        let stand_ins = self.stand_in_arguments(&item, &requirements, arguments, call)?;
        let mut operands = Vec::with_capacity(arguments.len() + usize::from(receiver.is_some()));
        if let Some(receiver) = receiver {
            operands.push((receiver.ty.clone(), receiver.span, true));
        }
        // Imported static operands leave the argument list; there are none
        // without the importer. Each moves into the pending operation, whose
        // instance key holds the crate function it passes whether or not
        // native uses are collected. Final inference must settle before
        // native-use evidence is materialized.
        arguments.retain_mut(|argument| {
            if argument.ty.is_imported_static_operand() {
                #[cfg(feature = "rust-import")]
                {
                    let ty = std::mem::replace(&mut argument.ty, Ty::Unknown);
                    operands.push((ty, argument.span, false));
                }
                false
            } else {
                // A program's iterator is its step function at run time.
                #[cfg(feature = "rust-import")]
                let ty = self
                    .steps
                    .get(argument.source.as_str())
                    .unwrap_or(&argument.ty)
                    .clone();
                #[cfg(not(feature = "rust-import"))]
                let ty = argument.ty.clone();
                operands.push((ty, argument.span, false));
                true
            }
        });
        #[cfg(feature = "rust-import")]
        self.fix_bounds_by_impls(&item, &requirements, &operands, call)?;
        self.keep_host_bounds(&item, &requirements, call);
        #[cfg(feature = "rust-import")]
        self.keep_stand_ins(stand_ins, self.ops.len(), usize::from(receiver.is_some()));
        Ok(self.push_op(Op::Intrinsic {
            operation: Box::new(IntrinsicOperation {
                facade,
                owner,
                item,
                requirements,
                operands: operands.into_boxed_slice(),
                output,
                span: call,
                stand_ins: Box::default(),
                #[cfg(feature = "rust-import")]
                coerced: Box::default(),
                #[cfg(feature = "rust-import")]
                lent: 0,
            }),
        }))
    }

    /// Keeps each type argument of the call of `item` at `call` that a
    /// bound holds of, with the bound's trait (`host_bounds`): a std
    /// trait its requirements name, as the `S: Default` a derived
    /// `Default` impl puts on `Rgb<S, T>`, or a crate trait its relations
    /// name, as iced's `Theme: Catalog` of `button`. A trait impl's member
    /// takes its bounds from the impl's where-clause.
    fn keep_host_bounds(
        &mut self,
        item: &rawr_runtime::host::item::Definition,
        requirements: &[(ImmutableString, Ty, capability::Set)],
        call: Span,
    ) {
        #[cfg(feature = "rust-import")]
        let nested = item.trait_of().is_some();
        #[cfg(not(feature = "rust-import"))]
        let nested = false;
        for (_, ty, required) in requirements {
            if let Some(capability) = required
                .iter()
                .find(|capability| *capability != capability::Kind::Static)
            {
                self.host_bounds.push(scope::HostBound {
                    ty: ty.clone(),
                    bound: capability.name().into(),
                    call,
                    nested,
                });
            }
        }
        #[cfg(feature = "rust-import")]
        for (name, ty, _) in requirements {
            if let Some(outlived) = item.signature().outlived(name) {
                let path = item.path();
                let item = match item.kind() {
                    rawr_runtime::host::item::Kind::Function => {
                        path.rsplit("::").next().unwrap_or(&path).into()
                    }
                    _ => path.into(),
                };
                self.outlived_arguments.push(scope::OutlivedArgument {
                    ty: ty.clone(),
                    outlived,
                    call,
                    item,
                });
            }
        }
        #[cfg(feature = "rust-import")]
        for relation in item.signature().relations() {
            let Some((_, ty, _)) = requirements
                .iter()
                .find(|(name, ..)| name.as_str() == relation.parameter())
            else {
                continue;
            };
            let path = match (relation.std_trait(), relation.trait_identity()) {
                (Some(path), _) => Some(ImmutableString::from(path)),
                (None, Some(identity)) => self.models.host.trait_name(&identity),
                (None, None) => None,
            };
            if let Some(path) = path {
                self.host_bounds.push(scope::HostBound {
                    ty: ty.clone(),
                    bound: path.rsplit("::").next().unwrap_or(&path).into(),
                    call,
                    nested,
                });
            }
        }
        #[cfg(not(feature = "rust-import"))]
        let _ = item;
    }

    pub(super) fn symbolic_expr(
        &mut self,
        value: rawr_runtime::item::Value,
        inputs: Box<[Ty]>,
        output: Ty,
        expression: Span,
        captures: Vec<origin::Fragment>,
    ) -> ParsedExpr {
        // A lifted closure that changes what it captures holds each capture
        // in a cell, so the native function that calls it again sees what
        // the last call changed, as an `FnMut` owns its captures.
        let changes = !captures.is_empty()
            && self
                .flow()
                .closure(value.key())
                .is_some_and(|closure| closure.mutable);
        let helper = self.push_op(Op::Symbolic {
            value: value.clone(),
            captures: u32::try_from(captures.len()).unwrap_or(u32::MAX),
            changes,
        });
        ParsedExpr {
            prelude: origin::Fragment::default(),
            source: origin::Fragment::call(&helper, captures),
            ty: Ty::Callable {
                inputs,
                output: Box::new(output),
                item: Some(Box::new(value)),
            },
            span: expression,
            lvalue: None,
            outcome: rawr_runtime::host::usage::Outcome::Conservative,
            evaluation: rawr_runtime::host::usage::Evaluation::Required,
        }
        .retain_origin()
    }

    /// A script function passed as a callable: `imported` when an imported
    /// item takes it, whose output may be a tuple (`owned_symbolic_type`).
    pub(super) fn symbolic_function(
        &mut self,
        function: &ScriptFunction,
        imported: bool,
        expression: Span,
    ) -> Result<ParsedExpr, Error> {
        let inputs = function
            .definition
            .parameters
            .iter()
            .map(|parameter| {
                symbolic_input_type(&parameter.ty).ok_or_else(|| Error::InvalidMethodCall {
                    owner: ImmutableString::new(),
                    method: function.definition.name.text.clone(),
                    reason: "symbolic callable inputs must be owned, runtime-supported types"
                        .into(),
                    call: expression,
                })
            })
            .collect::<Result<Box<[_]>, _>>()?;
        let output = function
            .definition
            .output
            .as_ref()
            .map_or(Some(Ty::Unit), |output| {
                if imported {
                    owned_symbolic_type(output)
                } else {
                    exact_symbolic_type(output)
                }
            })
            .ok_or_else(|| Error::InvalidMethodCall {
                owner: ImmutableString::new(),
                method: function.definition.name.text.clone(),
                reason: "symbolic callable output must be one owned, runtime-supported type".into(),
                call: expression,
            })?;
        let value = rawr_runtime::item::Value::new(
            function.key.clone(),
            rawr_runtime::item::Kind::Function,
            None,
            None,
            rawr_runtime::signature::Fingerprint::function(
                false,
                None,
                function
                    .definition
                    .parameters
                    .iter()
                    .map(|parameter| &parameter.ty),
                function.definition.output.as_ref(),
            ),
            capability::Fingerprint::default(),
        );
        Ok(self.symbolic_expr(value, inputs, output, expression, Vec::new()))
    }

    /// An associated function named as a value (`Db::new`, or `Db::from`
    /// of an `impl From<T> for Db`): a function item that calls it, which
    /// coerces to a `fn` pointer as a named function does.
    pub(super) fn associated_value(
        &mut self,
        definition: &method::Definition,
        expression: Span,
    ) -> Result<ParsedExpr, Error> {
        let substitution = self.method_substitution(definition, None, expression)?;
        let inputs: Box<[Ty]> = definition
            .parameters()
            .iter()
            .map(|parameter| instantiate(&Ty::from_resolved(&parameter.ty), &substitution))
            .collect();
        let output = instantiate(&Ty::from_resolved(definition.output()), &substitution);
        let parameters = (0..inputs.len())
            .map(|index| format!("__rawr_argument_{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let source = origin::Fragment::plain(format!(
            "(|{parameters}| {}({parameters}))",
            method_name(definition)
        ));
        Ok(self.operator_expr(
            source,
            Ty::FnItem {
                key: Box::new(definition.key().clone()),
                inputs,
                output: Box::new(output),
            },
            expression,
        ))
    }

    pub(super) fn symbolic_associated(
        &mut self,
        definition: &method::Definition,
        imported: bool,
        expression: Span,
    ) -> Result<ParsedExpr, Error> {
        // Any number of inputs, as a hand-written `Default`'s `State::default`
        // that `application(State::default, ..)` takes has none.
        let inputs = definition
            .parameters()
            .iter()
            .map(|parameter| {
                symbolic_input_type(&parameter.ty).ok_or_else(|| Error::InvalidMethodCall {
                    owner: definition.owner_name().into(),
                    method: definition.name().into(),
                    reason: "symbolic callable inputs must be owned, runtime-supported types"
                        .into(),
                    call: expression,
                })
            })
            .collect::<Result<Box<[_]>, _>>()?;
        let output = if imported {
            owned_symbolic_type(definition.output())
        } else {
            exact_symbolic_type(definition.output())
        };
        let output = output.ok_or_else(|| Error::InvalidMethodCall {
            owner: definition.owner_name().into(),
            method: definition.name().into(),
            reason: "symbolic callable output must be one owned, runtime-supported type".into(),
            call: expression,
        })?;
        let owner = definition.owner_identity().clone();
        let value = rawr_runtime::item::Value::new(
            definition.key().clone(),
            rawr_runtime::item::Kind::AssociatedFunction,
            Some(owner),
            None,
            definition.fingerprint().clone(),
            self.models
                .definition(definition.owner())
                .capabilities()
                .fingerprint(),
        );
        Ok(self.symbolic_expr(value, inputs, output, expression, Vec::new()))
    }

    pub(super) fn parse_host_function(
        &mut self,
        items: Box<[rawr_runtime::host::item::Definition]>,
        owner: Option<rawr_runtime::host::facade::Dependency>,
        name_span: Span,
    ) -> Result<ParsedExpr, Error> {
        // A call the verdict runs from source lowers to the program's
        // declaration of its item; every other call of it stays native
        // (D1186.2).
        //
        // A crate macro's expansion stands wholly at the macro's place, so
        // two calls in it, as log's `trace!` makes of the native
        // `max_level()` and the from-source `__private_api::log(..)`, share
        // one place: the declaration kept there is this call's only when it
        // declares the item this call names.
        #[cfg(feature = "rust-import")]
        if let Some(function) = items.first().and_then(|item| {
            let path = item.path();
            let name = path.rsplit("::").next()?;
            self.sourced_call_of(name_span.start(), name)
        }) {
            let name = function.definition.name.text.clone();
            return self.parse_script_call(name, Some(function), name_span);
        }
        // A call names the function where a macro has the same path, as
        // iced's `text` and `text!` do; `text![..]` names the macro.
        let callable = |item: &rawr_runtime::host::item::Definition| {
            matches!(
                item.kind(),
                rawr_runtime::host::item::Kind::Function
                    | rawr_runtime::host::item::Kind::IntrinsicFunction
                    | rawr_runtime::host::item::Kind::AssociatedFunction
            )
        };
        let items = if items.iter().any(|item| item.kind().is_macro()) && items.iter().any(callable)
        {
            items
                .into_vec()
                .into_iter()
                .filter(|item| !item.kind().is_macro())
                .collect()
        } else {
            items
        };
        let item = items
            .first()
            .expect("a host function has at least one declaration");
        if !matches!(
            item.kind(),
            rawr_runtime::host::item::Kind::Function
                | rawr_runtime::host::item::Kind::IntrinsicFunction
                | rawr_runtime::host::item::Kind::AssociatedFunction
        ) {
            return Err(Error::InvalidHostOperation {
                item: item.path().into(),
                reason: if item.kind().is_macro() {
                    format!(
                        "`{name}` is a macro here; write `{name}![..]`",
                        name = item.path_ref().name()
                    )
                } else {
                    format!(
                        "`{name}` is not a function; write it without `(..)`",
                        name = item.path_ref().name()
                    )
                }
                .into(),
                operation: name_span,
            });
        }
        self.hint_closures(&items, None);
        // An imported function that borrows a value mutably takes `&mut
        // place`, as pulldown-cmark's `push_html(&mut s, ..)` does.
        let borrowing = item.signature().parameters().iter().any(|parameter| {
            matches!(
                parameter.shape(),
                rawr_runtime::host::type_ref::Shape::Reference { mutable: true, .. }
            )
        });
        // The call's turbofish is its own, not an argument's call's, as
        // `relatched::<App>(latched(4))` writes it.
        let turbofish = self.pending_turbofish.take();
        let parsed = if borrowing {
            self.parse_borrowing_arguments("host function arguments")
        } else {
            self.parse_call_arguments("host function arguments")
        };
        self.pending_turbofish = turbofish;
        let (mut arguments, end) = parsed?;
        // The written arguments move into the call, as Rust's do.
        for argument in &mut arguments {
            self.move_local(argument)?;
        }
        let call = span(name_span.start(), end);
        let choice = arguments.iter().position(|argument| {
            matches!(self.inference.resolve(&argument.ty), Ty::FnChoice { .. })
        });
        match choice {
            Some(index) => self.dispatch_host_function(&items, owner, arguments, index, call),
            None => self.call_host_function(&items, owner, arguments, call),
        }
    }

    /// A facade function's call with its parsed `arguments`.
    pub(super) fn call_host_function(
        &mut self,
        items: &[rawr_runtime::host::item::Definition],
        owner: Option<rawr_runtime::host::facade::Dependency>,
        mut arguments: Vec<ParsedExpr>,
        call: Span,
    ) -> Result<ParsedExpr, Error> {
        self.supply_display_labeller(items, &mut arguments, call)?;
        self.deref_facade_strings(items, &mut arguments)?;
        // `Element::from(element)`: core's `impl<T> From<T> for T`, which
        // no crate lists among its own `From` impls, gives the value back.
        if let [argument] = arguments.as_slice()
            && matches!(self.inference.resolve(&argument.ty), Ty::Host { .. })
            && items.iter().all(|item| {
                item.path_ref().name() == "from"
                    && matches!(
                        item.kind(),
                        rawr_runtime::host::item::Kind::AssociatedFunction
                    )
            })
            && let Some(item) = items.first()
        {
            let checkpoint = self.inference.checkpoint();
            let reflexive = self
                .instantiate_host_signature(item, None, None, call)
                .is_ok_and(|signature| self.unify_type(&signature.output, &argument.ty));
            if reflexive {
                self.inference.commit(checkpoint);
                return Ok(arguments.pop().expect("one argument"));
            }
            self.inference.rollback(checkpoint);
            // `PathBuf::from(handle)`: a crate's `impl From<FileHandle> for
            // PathBuf`, which is the argument's own `into` (core's blanket
            // `Into`), as `f32::from(degrees)` is. A std type Rawr's std
            // holds lists only std's `from`s.
            let target = self
                .instantiate_host_signature(item, None, None, call)
                .map(|signature| signature.output);
            let source = self.inference.resolve(&argument.ty);
            if let Ok(target) = target
                && conversion::held_std(&target)
                && !self.host_from(&target, &source)
                && self.source_into(&target, &source)
            {
                let argument = arguments
                    .pop()
                    .expect("the call's one argument was matched above");
                let (forms, owner) = self.conversion_forms(&source).unwrap_or_default();
                let value = self.parse_target_into(argument, &source, forms, owner, call.end());
                self.unify_type(&value.ty, &target);
                return Ok(value);
            }
        }
        self.host_turbofish = self.pending_turbofish.take();
        self.host_owner = self.written_owners.get(&call.start()).cloned();
        let selected = self.select_host_signature(items, None, &mut arguments, false, call);
        self.host_turbofish = None;
        self.host_owner = None;
        let (item, signature) = selected?;
        #[cfg(feature = "rust-import")]
        self.host_calls
            .insert(call, (call.start(), item.path().into()));
        if signature.inputs.len() != arguments.len() {
            return Err(Error::argument_count(
                Callee::Function,
                item.path(),
                signature.inputs.len(),
                arguments.len(),
                call,
            ));
        }
        for (expected, argument) in signature.inputs.iter().zip(arguments.iter_mut()) {
            #[cfg(feature = "rust-import")]
            let profile_mapper = self.coerce_profile_mapper(&item, expected, argument)?;
            #[cfg(not(feature = "rust-import"))]
            let profile_mapper = false;
            // An array where the host takes a slice, as iced's
            // `pick_list(.., options: impl Borrow<[T]>, ..)`: Rust's
            // unsized coercion, or the array's own `Borrow<[T]>`.
            if let (
                Ty::Array {
                    kind: sequence::Kind::Vec,
                    ..
                },
                Ty::Array {
                    element,
                    kind: sequence::Kind::Array(_),
                },
            ) = (
                self.inference.resolve(expected),
                self.inference.resolve(&argument.ty),
            ) {
                argument.ty = Ty::Array {
                    element,
                    kind: sequence::Kind::Vec,
                };
            }
            self.collect_iterable(expected, argument);
            if !profile_mapper {
                self.fill_fn_bound(expected, argument);
                let coerced = self.coerce_crate_argument(expected, argument);
                // An argument of a crate type this compile runs from
                // source, as M1's `combo_box(&self.fruits, ..)` lends its
                // `combo_box::State<String>`, never crosses to the native
                // function: the call runs from source too, as the reveal
                // decides once it hears of it (D1143.1, D1186.2).
                #[cfg(feature = "rust-import")]
                if coerced.is_err() && self.holds_sourced_crate_type(&argument.ty) {
                    self.crate_sources.push((call.start(), item.path().into()));
                }
                coerced?;
            }
            self.lend_guarded_place(expected, argument)?;
            if item.imported_identity().is_some() && !argument.ty.is_imported_static_operand() {
                self.consume_imported_value(argument, &item.path(), call)?;
            }
        }
        let output = self.inference.resolve(&signature.output);
        self.reject_invocation(&output, call, "returned by a function")?;
        let outcome = item.outcome();
        let evaluation = item.evaluation();
        let ty = output.clone();
        let types = arguments
            .iter()
            .map(|argument| argument.ty.clone())
            .collect::<Vec<_>>();
        #[cfg(feature = "rust-import")]
        self.refuse_unlent_call(&item, call)?;
        let summary = self.host_summary(&item, None, &self.inference.resolve(&ty), &types);
        let opens = item.opens();
        let frame = item.frame();
        let helper = self.push_intrinsic(
            item,
            owner,
            None,
            &mut arguments,
            output,
            signature.requirements,
            call,
        )?;
        let mut places = copied_places(&self.inference, &signature.inputs, &arguments);
        places.retain(|place| !self.mutably_lent_fields.contains(place.source.as_str()));
        move_into_call(&self.inference, &signature.inputs, &mut arguments);
        let opens = opens && !self.lend_static_texts(frame, &mut arguments);
        let runtime_arguments = arguments
            .into_iter()
            .filter(|argument| !argument.ty.is_imported_static_operand());
        let (prelude, source) = self.private_call(&helper, runtime_arguments);
        let value = ParsedExpr {
            prelude,
            source,
            ty,
            span: call,
            lvalue: None,
            outcome,
            evaluation,
        }
        .retain_origin();
        let kept = self.inference.resolve(&value.ty);
        self.kept_by_call(call, &kept, None, &summary);
        self.scoped_call(value, opens, &places)
    }

    /// An iterator where the host takes an iterable, as iced's
    /// `column(sizes.map(|size| ..))` and iced_test's `simulate(click())`
    /// take `impl IntoIterator<Item = X>`: its items, collected where the
    /// call takes them. A lazy one's pipeline is collected, and a crate's,
    /// as the opaque `impl Iterator<Item = Event>` `click()` gives, is
    /// walked by its own `next` (#1679). rustc's check of the crate holds
    /// the parameter to one that takes an iterator.
    fn collect_iterable(&mut self, expected: &Ty, argument: &mut ParsedExpr) {
        if !matches!(
            self.inference.resolve(expected),
            Ty::Array {
                kind: sequence::Kind::Vec,
                ..
            }
        ) {
            return;
        }
        let (source, item) = match self.inference.resolve(&argument.ty) {
            // A runtime iterator's items are made as it is stepped.
            Ty::Iter(..) => {
                let Some((source, item)) = self.collected_items(argument) else {
                    return;
                };
                (source, Box::new(super::host_signature::lent_item(item)))
            }
            ty @ Ty::Host { .. } if self.type_implements(&ty, "Iterator") => {
                let Some((source, item)) = self.collected_items(argument) else {
                    return;
                };
                (source, Box::new(item))
            }
            _ => return,
        };
        *argument = self.operator_expr(
            source,
            Ty::Array {
                element: item,
                kind: sequence::Kind::Vec,
            },
            argument.span,
        );
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn coerce_profile_mapper(
        &mut self,
        invocation: &rawr_runtime::host::item::Definition,
        expected: &Ty,
        argument: &mut ParsedExpr,
    ) -> Result<bool, Error> {
        if invocation.imported_identity().is_none()
            || invocation.kind() != rawr_runtime::host::item::Kind::AssociatedFunction
        {
            return Ok(false);
        }
        let invocation_path = invocation.path();
        let Some((owner_path, _)) = invocation_path.rsplit_once("::") else {
            return Ok(false);
        };
        if self
            .models
            .host
            .type_(owner_path)
            .is_none_or(|owner| owner.identity().imported().is_none())
        {
            return Ok(false);
        }
        let Ty::ImportedFunctionItem {
            input: expected_input,
            output: expected_output,
            item: None,
        } = self.inference.resolve(expected)
        else {
            return Ok(false);
        };
        let Ty::Callable {
            inputs,
            output,
            item: Some(mapper),
        } = self.inference.resolve(&argument.ty)
        else {
            return Ok(false);
        };
        let [input] = &*inputs else {
            return Ok(false);
        };
        let input = Box::new(input.clone());
        let checkpoint = self.inference.checkpoint();
        if !self.unify_type(&expected_input, &input) {
            self.inference.rollback(checkpoint);
            return Ok(false);
        }
        let seal = rawr_runtime::digest::event_mapper(&mapper).map_err(|_| {
            Error::InvalidHostOperation {
                item: invocation.path().into(),
                reason: UNSUPPORTED_MESSAGE_FUNCTION.into(),
                operation: argument.span,
            }
        })?;
        let message = Ty::ProfileMessage {
            payload: input.clone(),
            script: output.clone(),
            seal,
        };
        if !self.unify_type(&expected_output, &message) {
            self.inference.rollback(checkpoint);
            return Ok(false);
        }
        self.inference.commit(checkpoint);
        argument.ty = Ty::ProfileMapper {
            input,
            output,
            item: mapper,
            seal,
        };
        argument.lvalue = None;
        Ok(true)
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn parse_imported_function_item(
        &mut self,
        items: Box<[rawr_runtime::host::item::Definition]>,
        owner: Option<rawr_runtime::host::facade::Dependency>,
        expression: Span,
    ) -> Result<ParsedExpr, Error> {
        // Both callers name one crate function, as Rust has no overloads.
        let [item] = items.as_ref() else {
            unreachable!("a crate function named as a value has one declaration")
        };
        assert!(
            item.imported_identity().is_some()
                && matches!(
                    item.kind(),
                    rawr_runtime::host::item::Kind::Function
                        | rawr_runtime::host::item::Kind::AssociatedFunction
                ),
            "only a crate function is named as a function item"
        );
        if owner.is_none() {
            return Err(Error::InvalidHostOperation {
                item: item.path().into(),
                reason: "naming it as a value by this path is not supported in Rawr yet".into(),
                operation: expression,
            });
        }
        let signature = self.instantiate_host_signature(item, None, None, expression)?;
        let owner = owner.expect("guard proves one imported function owner");
        // One input is itself; none is `()`, and several are their tuple,
        // as a host callable's are (`checkbox::primary(&Theme, Status)`).
        let input = match signature.inputs.as_slice() {
            [input] => input.clone(),
            [] => Ty::Unit,
            inputs => Ty::Tuple(inputs.into()),
        };
        // A generic function is reached at the types its use infers for its
        // parameters, which the runner writes as its turbofish.
        let declared = item
            .signature()
            .declared_type_parameters()
            .collect::<Vec<_>>();
        let mut parameters = declared
            .iter()
            .filter_map(|name| {
                signature
                    .requirements
                    .iter()
                    .find(|(candidate, _, _)| candidate == name)
                    .map(|(name, ty, _)| (name.clone(), ty.clone()))
            })
            .collect::<Vec<_>>();
        if parameters.len() != signature.requirements.len() {
            parameters = signature
                .requirements
                .iter()
                .map(|(name, ty, _)| (name.clone(), ty.clone()))
                .collect();
        }
        // A function item takes no space, as in Rust: the proof is its
        // type's, and its value is `()`, which a tuple or array holding it
        // reads before a member coerces to a `fn` pointer.
        Ok(ParsedExpr {
            prelude: origin::Fragment::default(),
            source: origin::Fragment::plain("()"),
            ty: Ty::ImportedFunctionItem {
                input: Box::new(input),
                output: Box::new(signature.output),
                item: Some(Box::new(ImportedFunctionProof {
                    item: item.clone(),
                    owner,
                    span: expression,
                    parameters: parameters.into_boxed_slice(),
                })),
            },
            span: expression,
            lvalue: None,
            outcome: item.outcome(),
            evaluation: item.evaluation(),
        }
        .retain_origin())
    }

    /// The program's declaration of a crate item the call that starts at
    /// `at` lowers to, when the verdict runs the call from source: the
    /// reveal's reading's own (`Parser::sourced`), else the lowered body's
    /// in the instance tables (`Instances::sourced`).
    #[cfg(feature = "rust-import")]
    pub(super) fn sourced_call(
        &self,
        at: rawr_runtime::Position,
    ) -> Option<super::models::ScriptFunction> {
        let declaration = self.sourced_declaration(at)?;
        self.models.function_by_key(declaration).cloned()
    }

    /// Whether `ty` holds a crate type the compile runs from source: a
    /// type a program module of a crate module declares (`naming::name`),
    /// at an instance whose types are all known, never at a generic
    /// body's own type parameters, which only an instance's lowering fixes.
    #[cfg(feature = "rust-import")]
    pub(super) fn holds_sourced_crate_type(&self, ty: &Ty) -> bool {
        let ty = self.inference.resolve(ty);
        if super::ty::contains_unsettled(&ty)
            || super::ty::contains(&ty, &|inner| matches!(inner, Ty::Param(..)))
        {
            return false;
        }
        super::ty::contains(&ty, &|inner| {
            let Ty::Script(id, _) = inner else {
                return false;
            };
            self.models
                .definition(*id)
                .definition()
                .key()
                .modules()
                .first()
                .is_some_and(|module| rawr_runtime::naming::is_name(module))
        })
    }

    /// The program's declaration of a crate type's inherent method the
    /// method call that ends at `end` lowers to, when the verdict runs the
    /// call from source (D1187.1): the method of the type's inherent impl
    /// a program module of its crate module gives it, which method lookup
    /// never finds in the native method's place. `None` when the call
    /// stays native.
    #[cfg(feature = "rust-import")]
    pub(super) fn sourced_method(&self, end: rawr_runtime::Position) -> Option<method::Definition> {
        let declaration = self.sourced_declaration(end)?;
        self.models.trait_function_keyed(declaration).cloned()
    }

    /// The program's method of a crate type a piece declares with its
    /// impls that the call kept at `at` lowers to, when the verdict runs
    /// the call from source (D1186 (d)): one of the type's inherent impl,
    /// by its key.
    #[cfg(feature = "rust-import")]
    pub(super) fn sourced_owned(&self, at: rawr_runtime::Position) -> Option<method::Definition> {
        let declaration = self.sourced_declaration(at)?;
        self.models
            .methods
            .values()
            .find(|definition| definition.key() == declaration)
            .cloned()
    }

    /// The declaration the call kept at `at` lowers to (`sourced_at`): the
    /// first of those kept there (`sourced_declarations`).
    #[cfg(feature = "rust-import")]
    fn sourced_declaration(&self, at: rawr_runtime::Position) -> Option<&rawr_runtime::item::Key> {
        self.sourced_declarations(at).first()
    }

    /// The declarations the calls kept at `at` lower to (`sourced_at`):
    /// the reveal's reading's own (`Parser::sourced`), else the lowered
    /// body's in the instance tables (`Instances::sourced`), else, in an
    /// instance (D629), its template's, whose generic body the reveal read
    /// and decided: a from-source `waked::<u8>` calls `Waker::new` with
    /// its closure where `waked`'s reading ran the call from source.
    /// Several calls of one crate macro's expansion share its place.
    #[cfg(feature = "rust-import")]
    fn sourced_declarations(&self, at: rawr_runtime::Position) -> &[rawr_runtime::item::Key] {
        let tables = &self.models.instances.sourced;
        self.sourced
            .get(&at)
            .or_else(|| tables.get(self.callable.as_ref()?)?.get(&at))
            .or_else(|| tables.get(self.template.as_ref()?)?.get(&at))
            .map_or(&[], Vec::as_slice)
    }

    /// The program's declaration the call of the crate function `name`
    /// that starts at `at` lowers to, when the verdict runs it from source:
    /// the one kept there of that name, as a crate macro's expansion keeps
    /// one for each of its calls at the macro's place. A native call
    /// beside a from-source call there finds none.
    #[cfg(feature = "rust-import")]
    pub(super) fn sourced_call_of(
        &self,
        at: rawr_runtime::Position,
        name: &str,
    ) -> Option<super::models::ScriptFunction> {
        self.sourced_declarations(at)
            .iter()
            .find(|declaration| declaration.name() == name)
            .and_then(|declaration| self.models.function_by_key(declaration))
            .cloned()
    }

    /// The crate function a bare call of `function` names, when
    /// `function` is a generic its crate module's program module declares
    /// and the build's facades declare the function at the crate module's
    /// path with its identity, with the facade that declares it (D1186.2):
    /// the verdict decides each call of it, and lowers one it runs from
    /// source to `function` again (`sourced_call`).
    #[cfg(feature = "rust-import")]
    pub(super) fn native_beside(
        &self,
        function: &super::models::ScriptFunction,
    ) -> Option<(
        Box<[rawr_runtime::host::item::Definition]>,
        Option<rawr_runtime::host::facade::Dependency>,
    )> {
        if function.definition.generics.is_empty() {
            return None;
        }
        let [module] = function.key.modules() else {
            return None;
        };
        let mut path = rawr_runtime::naming::path_of(module)?;
        path.push(function.key.name());
        let path = path.join("::");
        let items = self.models.host_items(&path)?;
        let native = items.iter().any(|item| {
            matches!(item.kind(), rawr_runtime::host::item::Kind::Function)
                && item.imported_identity().is_some()
        });
        native.then(|| (items.into(), self.models.item_owner(&path).cloned()))
    }

    pub(super) fn parse_host_function_or_item(
        &mut self,
        items: Box<[rawr_runtime::host::item::Definition]>,
        owner: Option<rawr_runtime::host::facade::Dependency>,
        expression: Span,
    ) -> Result<ParsedExpr, Error> {
        // A crate's function or method named as a value where a std method
        // Rawr runs takes a closure, as `message.map(canvas::Action::publish)`
        // or `.map(canvas::Action::and_capture)`: the closure that calls it,
        // which takes the types the method gives it (T327).
        #[cfg(feature = "rust-import")]
        if std::mem::take(&mut self.script_callable)
            && !matches!(self.peek(), Token::LeftParen | Token::Unit)
            && let [item] = items.as_ref()
            && item.imported_identity().is_some()
            && matches!(
                item.kind(),
                rawr_runtime::host::item::Kind::Function
                    | rawr_runtime::host::item::Kind::AssociatedFunction
                    | rawr_runtime::host::item::Kind::Method
            )
        {
            return self.host_function_value(item.clone(), expression);
        }
        // `let name: fn(&Look) -> &str = Look::name;`: a crate type's
        // method named without a call anywhere else is the same closure.
        #[cfg(feature = "rust-import")]
        if !matches!(self.peek(), Token::LeftParen | Token::Unit)
            && let [item] = items.as_ref()
            && item.imported_identity().is_some()
            && item.kind() == rawr_runtime::host::item::Kind::Method
        {
            return self.host_function_value(item.clone(), expression);
        }
        // `Look::mix(a, b)`: a crate type's method called by its path is
        // the method called on its first argument.
        if matches!(self.peek(), Token::LeftParen)
            && let [item] = items.as_ref()
            && item.kind() == rawr_runtime::host::item::Kind::Method
        {
            let member = item.path_ref().name().to_owned();
            if let Some(tokens) = self.path_method_call(&member, expression, None) {
                self.splice_tokens(tokens);
                return self.parse_primary();
            }
            return Err(Error::argument_count(
                Callee::AssociatedFunction,
                item.path(),
                item.signature().parameters().len() + 1,
                0,
                expression,
            ));
        }
        #[cfg(feature = "rust-import")]
        if !matches!(self.peek(), Token::LeftParen | Token::Unit)
            && items.len() == 1
            && items[0].imported_identity().is_some()
            && matches!(
                items[0].kind(),
                rawr_runtime::host::item::Kind::Function
                    | rawr_runtime::host::item::Kind::AssociatedFunction
            )
        {
            return self.parse_imported_function_item(items, owner, expression);
        }
        // `window::close`, `Theme::to_string`: a library function or method
        // named without a call is a function value, as in Rust.
        if !matches!(self.peek(), Token::LeftParen | Token::Unit)
            && let [item] = items.as_ref()
            && item.imported_identity().is_none()
            && matches!(
                item.kind(),
                rawr_runtime::host::item::Kind::Function
                    | rawr_runtime::host::item::Kind::AssociatedFunction
                    | rawr_runtime::host::item::Kind::Method
            )
        {
            return self.host_function_value(item.clone(), expression);
        }
        // `Default::default` takes nothing: a crate trait's `default(mode)`,
        // as iced's `theme::Base`'s, is no claim the type is `Default`.
        let default = items.iter().all(|item| {
            item.kind() == rawr_runtime::host::item::Kind::AssociatedFunction
                && item.path_ref().name() == "default"
                && item.signature().parameters().is_empty()
        });
        let value = self.parse_host_function(items, owner, expression)?;
        // `Seed::default()` exists only where the facade's type is `Default`,
        // as in Rust (a struct literal still starts from it).
        if default
            && let Ty::Host { proof, .. } = &value.ty
            && !proof
                .definition
                .capabilities()
                .contains(capability::Kind::Default)
        {
            return Err(Error::MissingCapability {
                owner: value.ty.name(&self.models),
                capability: "Default".into(),
                operation: expression,
                derive: matches!(value.ty, Ty::Script(..)),
                declared: self.declared_name(&value.ty),
                required_by: None,
                formatted: None,
                chain: rawr_resolve::Chain::default(),
            });
        }
        Ok(value)
    }

    /// A library function or method as a value: the closure that calls it,
    /// `|a, b| path(a, b)` or `|a: &Owner, b| a.method(b)`, read in its place
    /// so it takes the parameter types its use expects.
    pub(super) fn host_function_value(
        &mut self,
        item: rawr_runtime::host::item::Definition,
        expression: Span,
    ) -> Result<ParsedExpr, Error> {
        let path = item.path().to_string();
        let arity = item.signature().parameters().len();
        if item.kind() != rawr_runtime::host::item::Kind::Method {
            return self.function_value_closure(&path, arity, None, expression);
        }
        let (owner, member) = path.rsplit_once("::").expect("a method has an owner");
        // A receiver of a type without parameters is annotated, so the
        // value has a type where nothing expects one.
        let annotation = self
            .models
            .host
            .type_(owner)
            .filter(|definition| definition.parameters().is_empty())
            .map(|_| {
                let reference = match item.receiver() {
                    Some(receiver::Mode::Owned) => "",
                    Some(receiver::Mode::Mutable) => "&mut ",
                    _ => "&",
                };
                format!("{reference}{owner}")
            });
        self.function_value_closure(member, arity + 1, Some(annotation), expression)
    }

    /// Read `|a0, ..| path(a0, ..)` (or, for a method, `|a0, ..| a0.path(..)`)
    /// in place of a function named as a value.
    pub(super) fn function_value_closure(
        &mut self,
        path: &str,
        arity: usize,
        method: Option<Option<String>>,
        at: Span,
    ) -> Result<ParsedExpr, Error> {
        let position = at.start();
        let mut tokens = Vec::<Token>::new();
        let path_tokens = |path: &str, tokens: &mut Vec<Token>| {
            for (index, segment) in path.split("::").enumerate() {
                if index > 0 {
                    tokens.push(Token::DoubleColon);
                }
                tokens.push(Token::Identifier(Box::new(segment.into())));
            }
        };
        let name =
            |index: usize| Token::Identifier(Box::new(format!("__rawr_argument_{index}").into()));
        if arity == 0 {
            tokens.push(Token::Or);
        } else {
            tokens.push(Token::Pipe);
            for index in 0..arity {
                if index > 0 {
                    tokens.push(Token::Comma);
                }
                tokens.push(name(index));
                if index == 0
                    && let Some(Some(annotation)) = &method
                {
                    tokens.push(Token::Colon);
                    let mut annotation = annotation.as_str();
                    if let Some(rest) = annotation.strip_prefix("&mut ") {
                        tokens.push(Token::Ampersand);
                        tokens.push(Token::Mut);
                        annotation = rest;
                    } else if let Some(rest) = annotation.strip_prefix('&') {
                        tokens.push(Token::Ampersand);
                        annotation = rest;
                    }
                    path_tokens(annotation, &mut tokens);
                }
            }
            tokens.push(Token::Pipe);
        }
        let first = if method.is_some() {
            tokens.push(name(0));
            tokens.push(Token::Period);
            tokens.push(Token::Identifier(Box::new(path.into())));
            1
        } else {
            path_tokens(path, &mut tokens);
            0
        };
        tokens.push(Token::LeftParen);
        for index in first..arity {
            if index > first {
                tokens.push(Token::Comma);
            }
            tokens.push(name(index));
        }
        tokens.push(Token::RightParen);
        self.splice_tokens(tokens.into_iter().map(|token| (token, position)).collect());
        let value = self.parse_primary()?;
        Ok(self.path_value(value))
    }

    /// `value`, a closure read in place of a path to a function, kept as one.
    pub(super) fn path_value(&mut self, value: ParsedExpr) -> ParsedExpr {
        if let Ty::FnItem { key, .. } = &value.ty {
            self.path_values.insert((**key).clone());
        }
        value
    }

    pub(super) fn parse_host_value(
        &mut self,
        item: rawr_runtime::host::item::Definition,
        owner: Option<rawr_runtime::host::facade::Dependency>,
        name_span: Span,
    ) -> Result<ParsedExpr, Error> {
        if !matches!(
            item.kind(),
            rawr_runtime::host::item::Kind::Value | rawr_runtime::host::item::Kind::AssociatedValue
        ) {
            return Err(Error::InvalidHostOperation {
                item: item.path().into(),
                reason: format!(
                    "`{name}` is not a value; call it with `{name}(..)`",
                    name = item.path_ref().name()
                )
                .into(),
                operation: name_span,
            });
        }
        let signature = self.instantiate_host_signature(&item, None, None, name_span)?;
        assert!(
            signature.inputs.is_empty(),
            "a host value or constant takes no inputs"
        );
        self.reject_invocation(&signature.output, name_span, "read as a constant")?;
        let outcome = item.outcome();
        let evaluation = item.evaluation();
        let helper = self.push_intrinsic(
            item,
            owner,
            None,
            &mut Vec::new(),
            signature.output.clone(),
            signature.requirements,
            name_span,
        )?;
        Ok(ParsedExpr {
            prelude: origin::Fragment::default(),
            source: self.op_call(&helper, []),
            ty: signature.output,
            span: name_span,
            lvalue: None,
            outcome,
            evaluation,
        }
        .retain_origin())
    }

    pub(super) fn parse_host_macro(
        &mut self,
        items: Box<[rawr_runtime::host::item::Definition]>,
        owner: Option<rawr_runtime::host::facade::Dependency>,
        name_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let item = items
            .first()
            .expect("a host macro has at least one declaration");
        // A dependency's `macro_rules!` macro expands from its source. A
        // facade's own macro of the name wins on the facade path (D594.3).
        if !items
            .iter()
            .any(|item| item.kind() == rawr_runtime::host::item::Kind::IntrinsicMacro)
            && let Some(rules) = items
                .iter()
                .find_map(rawr_runtime::host::item::Definition::macro_rules_source)
        {
            return self.expand_macro_rules(rules, name_span);
        }
        if item.kind() != rawr_runtime::host::item::Kind::IntrinsicMacro {
            let error = Error::InvalidHostOperation {
                item: item.path().into(),
                reason: if matches!(
                    item.kind(),
                    rawr_runtime::host::item::Kind::Function
                        | rawr_runtime::host::item::Kind::IntrinsicFunction
                        | rawr_runtime::host::item::Kind::AssociatedFunction
                ) {
                    format!(
                        "`{name}` is a function here; write `{name}(..)`",
                        name = item.path_ref().name()
                    )
                } else {
                    format!("`{}` is not a macro", item.path_ref().name())
                }
                .into(),
                operation: name_span,
            };
            #[cfg(feature = "rust-import")]
            let error = self.macro_miss(&item.path(), error);
            return Err(error);
        }
        self.expect(Token::Bang, "'!' after an intrinsic macro name")?;
        // A macro taking one string reads `format!`'s arguments: iced's
        // `text!("{} items", n)`.
        let formats = items.iter().all(|item| {
            item.signature().parameters()
                == [rawr_runtime::host::type_ref::Type::builtin(
                    rawr_runtime::host::type_ref::Builtin::String,
                )]
        });
        if formats && matches!(self.peek(), Token::LeftParen) {
            let text = self.parse_format(name_span, false)?;
            let call = text.span;
            let mut arguments = vec![text];
            let (item, signature) =
                self.select_host_signature(&items, None, &mut arguments, true, call)?;
            let output = self.inference.resolve(&signature.output);
            let (outcome, evaluation) = (item.outcome(), item.evaluation());
            let helper = self.push_intrinsic(
                item,
                owner,
                None,
                &mut arguments,
                output.clone(),
                signature.requirements,
                call,
            )?;
            let (prelude, source) = self.private_call(&helper, arguments);
            return Ok(ParsedExpr {
                prelude,
                source,
                ty: output,
                span: call,
                lvalue: None,
                outcome,
                evaluation,
            }
            .retain_origin());
        }
        // As in Rust, a macro takes `[..]`, `(..)` or `{..}` alike.
        let close = match self.peek() {
            Token::LeftBracket => Token::RightBracket,
            Token::LeftParen => Token::RightParen,
            Token::LeftBrace => Token::RightBrace,
            _ => {
                return Err(Error::InvalidHostOperation {
                    item: item.path().into(),
                    reason: format!(
                        "write `{}![..]` with square brackets",
                        item.path_ref().name()
                    )
                    .into(),
                    operation: span(name_span.start(), self.position()),
                });
            }
        };
        self.next();
        let mut arguments = Vec::new();
        while !(self.peek() == close || matches!(self.peek(), Token::EOF)) {
            arguments.push(self.parse_expr()?);
            if matches!(self.peek(), Token::Comma) {
                self.next();
            } else if self.peek() != close {
                return Err(Error::InvalidHostOperation {
                    item: item.path().into(),
                    reason: "separate the elements with commas".into(),
                    operation: span(name_span.start(), self.position()),
                });
            }
        }
        let end = self.expect(
            close,
            "the closing delimiter after intrinsic macro elements",
        )?;
        let call = span(name_span.start(), end);
        self.lower_host_macro(&items, owner, arguments, call)
    }

    /// A list macro's call on `arguments`, each of its one repeated type.
    pub(super) fn lower_host_macro(
        &mut self,
        items: &[rawr_runtime::host::item::Definition],
        owner: Option<rawr_runtime::host::facade::Dependency>,
        mut arguments: Vec<ParsedExpr>,
        call: Span,
    ) -> Result<ParsedExpr, Error> {
        let (item, signature) =
            self.select_host_signature(items, None, &mut arguments, true, call)?;
        // Registration refuses any other (`InvalidIntrinsicMacroSignature`).
        let [expected] = signature.inputs.as_slice() else {
            unreachable!("an intrinsic list macro declares one repeated input")
        };
        for argument in &mut arguments {
            self.coerce_expr(expected, argument)?;
        }
        let output = self.inference.resolve(&signature.output);
        self.reject_invocation(&output, call, "returned by a macro")?;
        let outcome = item.outcome();
        let evaluation = item.evaluation();
        let helper = self.push_intrinsic(
            item,
            owner,
            None,
            &mut arguments,
            output.clone(),
            signature.requirements,
            call,
        )?;
        let (prelude, source) = self.private_call(&helper, arguments);
        Ok(ParsedExpr {
            prelude,
            source,
            ty: output,
            span: call,
            lvalue: None,
            outcome,
            evaluation,
        }
        .retain_origin())
    }

    pub(super) fn parse_host_method(
        &mut self,
        receiver: ParsedExpr,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        // A facade member is named as in Rust: `r#type` is `type`.
        let member: ImmutableString = match rawr_runtime::tokenizer::unraw(&member) {
            name if name.len() == member.len() => member,
            name => name.into(),
        };

        let turbofish = self.pending_turbofish.take();
        let resolved = self.inference.resolve(&receiver.ty);
        // `value.to_string()` of an imported type: Rust's blanket
        // `ToString` through its `Display`, which `cargo check` holds the
        // type to.
        #[cfg(feature = "rust-import")]
        if member.as_str() == "to_string"
            && self.pending_arguments.is_none()
            && matches!(self.peek(), Token::Unit)
            && let Ty::Host { proof, .. } = match &resolved {
                Ty::Reference { target, .. } => self.inference.resolve(target),
                ty => ty.clone(),
            }
            && proof.definition.identity().imported().is_some()
            && self.imported_member_owner(&resolved, &member).is_none()
        {
            let end = self.next().1;
            let source = self.prelude_op(PreludeOp::DisplayText, [receiver.rendered_source()]);
            return Ok(self.operator_expr(source, Ty::String, span(receiver.span.start(), end)));
        }
        #[cfg(feature = "rust-import")]
        let alias = resolved
            .host_alias()
            .cloned()
            .or_else(|| self.imported_member_owner(&resolved, &member));
        #[cfg(not(feature = "rust-import"))]
        let alias = resolved.host_alias().cloned();
        let Some(definition) = alias else {
            return Err(self.unsupported("host method receiver type"));
        };
        #[cfg(feature = "rust-import")]
        let definition = match self
            .models
            .host_items(&format!("{}::{member}", definition.path()))
        {
            Some(_) => definition,
            None => self
                .imported_member_elsewhere(&resolved, &member)
                .unwrap_or(definition),
        };
        #[cfg(feature = "rust-import")]
        let receiver =
            match self.crate_source_method_call(receiver, &definition, &member, member_span)? {
                Ok(call) => return Ok(call),
                Err(receiver) => receiver,
            };
        #[cfg(feature = "rust-import")]
        if let Some(error) = self.unread_inherent(&definition, &member, member_span) {
            return Err(self.native_miss(true, error));
        }
        let path = format!("{}::{member}", definition.path());
        let (member, path) = self.exported_member(&definition, member, path, member_span)?;
        // Distinct imported candidates at one path: which one Rust selects
        // depends on this call's receiver and lexical scope, which a
        // proof-backed application settles (D650).
        #[cfg(feature = "rust-import")]
        if self.models.host.pending_family(&path).is_some()
            && definition.identity().imported().is_some()
        {
            return self.parse_applied_method(
                receiver,
                &definition,
                member,
                &path,
                member_span,
                None,
            );
        }
        #[cfg(feature = "rust-import")]
        if let Some(error) = self.pending_family_call(&path, &member, member_span) {
            return Err(error);
        }
        // `*rotation.radians_mut() = angle`: a facade writes a `&mut`
        // accessor as the function that stores the value back.
        if let Some(base) = member.strip_suffix("_mut")
            && matches!(self.peek(), Token::Unit)
            && let Some(setters) = self.models.host_items(&path).filter(|items| {
                items.iter().all(|item| {
                    item.kind() == rawr_runtime::host::item::Kind::AssociatedFunction
                        && item.signature().parameters().len() == 2
                })
            })
        {
            let setters = setters.to_vec();
            let base: ImmutableString = base.into();
            return self.parse_host_accessor(receiver, &path, base, &setters, member_span);
        }
        // `value.clone()` of a library type that is `Clone`: the value, as
        // Rawr's library values are copied where they are used.
        if member.as_str() == "clone"
            && self.models.host_items(&path).is_none()
            && definition.capabilities().contains(capability::Kind::Clone)
            && self.pending_arguments.is_none()
            && matches!(self.peek(), Token::Unit)
        {
            let end = self.next().1;
            let owned = match resolved {
                Ty::Reference { target, .. } => *target,
                ty => ty,
            };
            // A copy of the handle, not a move of the receiver; a native
            // element's place is cloned now, by the element's own `Clone`,
            // since the element may change before the copy is used (D651).
            let source = self.prelude_op(PreludeOp::ValueClone, [receiver.rendered_source()]);
            return Ok(self.operator_expr(source, owned, span(receiver.span.start(), end)));
        }
        if self.models.host_items(&path).is_none()
            && let Some(erased) = self.erasure_with(&resolved, &member)
        {
            let mut receiver = receiver;
            self.coerce_expr(&erased, &mut receiver)?;
            return self.parse_host_method(receiver, member, member_span);
        }
        // A tuple variant's constructor shares its path with the reader a
        // pattern uses: a method call names the reader. A linked enum's
        // variant, as std's `io::SeekFrom::End`, is no method at all: its
        // reader is the pattern's alone (`host_read`).
        let variant = !std::mem::take(&mut self.reading_variant)
            && definition.identity().imported().is_none()
            && matches!(
                definition.shape(),
                rawr_runtime::host::type_def::Shape::Enum { variants, .. }
                    if variants.iter().any(|variant| variant.name() == member.as_str())
            );
        let items = self
            .models
            .host_items(&path)
            .filter(|_| !variant)
            .map(|items| {
                let methods = items
                    .iter()
                    .filter(|item| {
                        matches!(
                            item.kind(),
                            rawr_runtime::host::item::Kind::Method
                                | rawr_runtime::host::item::Kind::IntrinsicMethod
                        )
                    })
                    .cloned()
                    .collect::<Vec<_>>();
                if methods.is_empty() {
                    items.to_vec()
                } else {
                    methods
                }
            });
        let Some(items) = items else {
            let error = Error::UnknownMember {
                owner: definition.path().into(),
                member: member.clone(),
                reference: member_span,
            };
            #[cfg(feature = "rust-import")]
            let imported_miss = definition.identity().imported().is_some()
                && self.models.host.entry(&path).is_none();
            #[cfg(feature = "rust-import")]
            let error = self.native_miss(imported_miss, error);
            // A method of an imported type the facade does not hold: the
            // dependencies' intrinsic facts may prove which trait provides
            // it, with no new extraction (D609.6). Unproved, it is the
            // ordinary miss.
            #[cfg(feature = "rust-import")]
            if imported_miss
                && (self.pending_arguments.is_some()
                    || matches!(self.peek(), Token::LeftParen | Token::Unit))
            {
                // A name no inherent item, trait in scope or `Deref` step
                // can give is rustc's E0599 in the check, which asks the
                // crates for nothing (D1190).
                if self.imported.is_some()
                    && !self.models.crate_source()
                    && self.member_lookup(&definition, &member, member_span)
                        == super::member_lookup::Lookup::Absent
                {
                    return Err(Error::InvalidHostOperation {
                        item: path.into(),
                        reason: format!(
                            "no method named `{member}` found for `{}` in the current scope \
                             (E0599)",
                            definition.path()
                        )
                        .into(),
                        operation: member_span,
                    });
                }
                let start = receiver.span.start();
                return self.recover_miss(start, |parser| {
                    parser.parse_applied_method(
                        receiver,
                        &definition,
                        member,
                        &path,
                        member_span,
                        Some(error),
                    )
                });
            }
            return Err(error);
        };
        let owner = self.models.item_owner(&path).cloned();
        let item = items
            .first()
            .expect("a host method has at least one declaration");
        if items.iter().any(|item| {
            item.kind() != rawr_runtime::host::item::Kind::Method
                && item.kind() != rawr_runtime::host::item::Kind::IntrinsicMethod
        }) {
            return Err(Error::InvalidHostOperation {
                item: item.path().into(),
                reason: format!("`{}` is not a method", item.path_ref().name()).into(),
                operation: member_span,
            });
        }
        let scoped = definition.storage() == rawr_runtime::host::type_def::Storage::Invocation;
        if scoped
            && items
                .iter()
                .any(|item| item.receiver() != Some(receiver::Mode::Mutable))
        {
            return Err(Error::InvalidHostOperation {
                item: item.path().into(),
                reason: format!(
                    "calling `{member}` on the `{}` a callback receives is not supported in \
                     Rawr yet",
                    definition.path()
                )
                .into(),
                operation: member_span,
            });
        }
        if scoped {
            self.require_invocation_receiver(&receiver, member_span)?;
        }
        // `tree.size = size` and `self.shadow.offset.x = x`: a facade
        // field of a place is a place, set through the field's owned
        // builder, which returns the changed value.
        if self.pending_arguments.is_none()
            && !matches!(self.peek(), Token::LeftParen | Token::Unit)
            && receiver.lvalue.is_some()
            && items.iter().any(|item| {
                item.receiver() == Some(receiver::Mode::Owned)
                    && item.signature().parameters().len() == 1
            })
        {
            return self.parse_host_field_place(receiver, member, member_span);
        }
        // A facade type's field: a parameterless shared-receiver reader,
        // written `value.field` as in Rust.
        let written_field = self.pending_arguments.is_none()
            && !matches!(self.peek(), Token::LeftParen | Token::Unit);
        // A field read for a pattern (`let Radius { top_left, .. } = r`)
        // passes no arguments: the reader, when the field has one.
        let read = !written_field
            && self
                .pending_arguments
                .as_ref()
                .is_some_and(|(arguments, _)| arguments.is_empty())
            && items.iter().any(|item| {
                item.receiver() == Some(receiver::Mode::Shared)
                    && item.signature().parameters().is_empty()
            });
        if read {
            self.pending_arguments = None;
        }
        let field = written_field || read;
        let items = field_or_builder(items.clone(), field);
        if written_field
            && (definition.identity().imported().is_some()
                || items.iter().any(|item| {
                    item.receiver() != Some(receiver::Mode::Shared)
                        || !item.signature().parameters().is_empty()
                }))
        {
            return Err(Error::InvalidHostOperation {
                item: item.path().into(),
                reason: method_without_call(&member),
                operation: member_span,
            });
        }
        let (arguments, end) = if field {
            (Vec::new(), member_span.end())
        } else {
            self.hint_closures(&items, Some(&receiver.ty));
            // A method that borrows a value mutably, as std's
            // `read_line(&mut buf)` and `render_stateful_widget(&mut
            // state)` do (D558.5).
            if items.first().is_some_and(|item| {
                item.signature().parameters().iter().any(|parameter| {
                    matches!(
                        parameter.shape(),
                        rawr_runtime::host::type_ref::Shape::Reference { mutable: true, .. }
                    )
                })
            }) {
                self.parse_borrowing_arguments("host method arguments")?
            } else {
                self.parse_call_arguments("host method arguments")?
            }
        };
        // A call the verdict runs from source lowers to the program's
        // declaration of the method, or to the function over its owner a
        // piece declares for it (D1187.3); every other call of it stays
        // native (D1187.1).
        #[cfg(feature = "rust-import")]
        if !field && let Some(function) = self.sourced_member(end) {
            self.pending_turbofish = turbofish;
            return self.member_call(receiver, function, (arguments, end), member_span);
        }
        // A provided method the type's impl leaves to the trait, which the
        // build holds at no instance the call asks: the trait's own body,
        // its `Self` the receiver's type, which stays native (D1197.2,
        // D1156.1).
        #[cfg(feature = "rust-import")]
        if !field
            && let Some(function) = self.sourced_call(end).filter(|function| {
                rawr_runtime::naming::is_provided(&function.definition.name.text)
            })
        {
            if let Some(turbofish) = turbofish {
                let owned = match self.inference.resolve(&receiver.ty) {
                    Ty::Reference { target, .. } => self.inference.resolve(&target),
                    ty => ty,
                };
                self.pending_turbofish = Some(std::iter::once(owned).chain(turbofish).collect());
            }
            return self.member_call(receiver, function, (arguments, end), member_span);
        }
        #[cfg(feature = "rust-import")]
        if !field && self.sourced_method(end).is_some() {
            let owned = match self.inference.resolve(&receiver.ty) {
                Ty::Reference { target, .. } => self.inference.resolve(&target),
                ty => ty,
            };
            if let Some(owner) = owner_id(&owned) {
                self.pending_turbofish = turbofish;
                let owner_name = owned.name(&self.models);
                return match super::postfix::call_owner_method(
                    self,
                    receiver,
                    owner,
                    owner_name.clone(),
                    &member,
                    member_span,
                    arguments,
                    end,
                )? {
                    Ok(called) => Ok(called),
                    Err(_) => Err(Error::UnknownMember {
                        owner: owner_name,
                        member,
                        reference: member_span,
                    }),
                };
            }
        }
        let call = span(receiver.span.start(), end);
        let choice = arguments.iter().position(|argument| {
            matches!(self.inference.resolve(&argument.ty), Ty::FnChoice { .. })
        });
        // `value.method::<T>(..)`: the method's own parameters take the
        // turbofish, as a host function's do.
        let outer = std::mem::replace(&mut self.host_turbofish, turbofish);
        let finished = match choice {
            Some(index) => self.dispatch_host_method(
                receiver,
                &definition,
                &items,
                owner,
                scoped,
                member_span,
                arguments,
                index,
                call,
            ),
            None => self.finish_host_method(
                receiver,
                &definition,
                &items,
                owner,
                scoped,
                member_span,
                arguments,
                call,
            ),
        };
        self.host_turbofish = outer;
        finished
    }

    /// An app's exported type keeps fields and methods apart, as Rust does:
    /// `order.items` reads the field and `order.items()` calls the method.
    /// Using one as the other is rustc's error. Returns the member and path
    /// to look up.
    pub(super) fn exported_member(
        &mut self,
        definition: &rawr_runtime::host::type_def::Definition,
        member: ImmutableString,
        path: String,
        member_span: Span,
    ) -> Result<(ImmutableString, String), Error> {
        use rawr_runtime::host::EXPORTED_FIELD;
        if !self.models.host.is_exported(&definition.path()) || member.starts_with(EXPORTED_FIELD) {
            return Ok((member, path));
        }
        let field = format!("{}::{EXPORTED_FIELD}{member}", definition.path());
        let has_field = self.models.host_items(&field).is_some();
        let has_method = self.models.host_items(&path).is_some();
        let parenthesized = self.parenthesized_ahead();
        let called = self.pending_arguments.is_some() || parenthesized.is_some();
        let kind = |field| Error::MemberKind {
            owner: definition.path().into(),
            member: member.clone(),
            field,
            reference: member_span,
            arguments: parenthesized,
            receiver: None,
        };
        match (called, has_field, has_method) {
            (false, true, _) => Ok((format!("{EXPORTED_FIELD}{member}").into(), field)),
            (false, false, true) => Err(kind(false)),
            (true, true, false) => Err(kind(true)),
            _ => Ok((member, path)),
        }
    }

    /// `value.field` of a facade type as an assignment's target: a place
    /// whose reader is the field's reader and whose store is its owned
    /// builder, `value = value.field(new)`.
    pub(super) fn parse_host_field_place(
        &mut self,
        receiver: ParsedExpr,
        field: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let Some(lvalue) = receiver.lvalue.clone() else {
            return Err(self.unsupported("assignment target"));
        };
        let place = self.temporary("place");
        let stored = self.temporary("stored");
        let receiver_ty = receiver.ty.clone();
        let at = receiver.span;
        let local = self.operator_expr(
            origin::Fragment::plain(place.clone()),
            receiver_ty.clone(),
            at,
        );
        // The place's local has no lvalue, so this reads the field.
        let getter = self.parse_host_method(local.clone(), field.clone(), member_span)?;
        let ty = self.inference.resolve(&getter.ty);
        let operand = self.operator_expr(origin::Fragment::plain(stored.clone()), ty.clone(), at);
        self.pending_arguments = Some((vec![operand], member_span.end()));
        let setter = self.parse_host_method(local, field, member_span)?;
        let mut read = origin::Fragment::plain("{ ");
        read.push(getter.prelude.clone());
        read.push(getter.source.clone());
        read.push_text(" }");
        let mut store = origin::Fragment::plain("{ ");
        store.push(setter.prelude.clone());
        store.push(setter.source.clone());
        store.push_text(" }");
        let step = PlaceStep::Accessor {
            place: place.clone(),
            stored,
            read: read.clone(),
            store: lvalue::Store::Written(store),
        };
        let lvalue = match &lvalue {
            Lvalue::Binding { binding, .. } => Lvalue::Nested(Box::new(lvalue::Nested {
                binding: binding.clone(),
                base: origin::Fragment::plain(binding.to_string()),
                steps: vec![step],
                ty: ty.clone(),
            })),
            Lvalue::Slice(_) => return Err(self.unsupported("assignment target")),
            lvalue => nested_step(lvalue, step, ty.clone()),
        };
        let mut source = origin::Fragment::plain(format!("{{ let {place} = "));
        source.push(receiver.rendered_source());
        source.push_text("; ");
        source.push(read);
        source.push_text(" }");
        let mut value = self.operator_expr(source, ty, span(at.start(), member_span.end()));
        value.lvalue = Some(lvalue);
        Ok(value)
    }

    /// `value.name_mut()` of a facade type: a `&mut` place whose reader is
    /// `value.name()` and whose store is `Type::name_mut(value, new)`.
    pub(super) fn parse_host_accessor(
        &mut self,
        receiver: ParsedExpr,
        path: &str,
        base: ImmutableString,
        setters: &[rawr_runtime::host::item::Definition],
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let Some(lvalue) = receiver.lvalue.clone() else {
            return Err(Error::InvalidHostOperation {
                item: path.into(),
                reason: "lends a `&mut` only of a place, such as a field or a local".into(),
                operation: member_span,
            });
        };
        let place = self.temporary("place");
        let stored = self.temporary("stored");
        let receiver_ty = receiver.ty.clone();
        let at = receiver.span;
        let local = self.operator_expr(
            origin::Fragment::plain(place.clone()),
            receiver_ty.clone(),
            at,
        );
        let getter = self.parse_host_method(local, base, member_span)?;
        let ty = self.inference.resolve(&getter.ty);
        let owner = self.models.item_owner(path).cloned();
        let arguments = vec![
            self.operator_expr(origin::Fragment::plain(place.clone()), receiver_ty, at),
            self.operator_expr(origin::Fragment::plain(stored.clone()), ty.clone(), at),
        ];
        let setter = self.call_host_function(setters, owner, arguments, getter.span)?;
        let mut read = origin::Fragment::plain("{ ");
        read.push(getter.prelude.clone());
        read.push(getter.source.clone());
        read.push_text(" }");
        let mut store = origin::Fragment::plain("{ ");
        store.push(setter.prelude.clone());
        store.push(setter.source.clone());
        store.push_text(" }");
        let step = PlaceStep::Accessor {
            place: place.clone(),
            stored,
            read: read.clone(),
            store: lvalue::Store::Written(store),
        };
        let lvalue = match &lvalue {
            Lvalue::Binding { binding, .. } => Lvalue::Nested(Box::new(lvalue::Nested {
                binding: binding.clone(),
                base: origin::Fragment::plain(binding.to_string()),
                steps: vec![step],
                ty: ty.clone(),
            })),
            Lvalue::Slice(_) => {
                return Err(Error::InvalidHostOperation {
                    item: path.into(),
                    reason: "lends a `&mut` only of a place, such as a field or a local".into(),
                    operation: member_span,
                })
            }
            lvalue => nested_step(lvalue, step, ty.clone()),
        };
        let mut source = origin::Fragment::plain(format!("{{ let {place} = "));
        source.push(receiver.rendered_source());
        source.push_text("; ");
        source.push(read);
        source.push_text(" }");
        let mut value = self.operator_expr(
            source,
            Ty::Reference {
                mutable: true,
                target: Box::new(ty),
            },
            span(at.start(), getter.span.end()),
        );
        value.lvalue = Some(lvalue);
        Ok(value)
    }

    /// The call of `member` at `path` where several of the crate's impls
    /// give it the same inputs in Rawr's types, so the argument can't pick
    /// one as rustc does. Reported at the program's call, only when it is
    /// made.
    #[cfg(feature = "rust-import")]
    pub(super) fn pending_family_call(&self, path: &str, member: &str, at: Span) -> Option<Error> {
        let family = self.models.host.pending_family(path)?;
        Some(Error::InvalidHostOperation {
            item: path.into(),
            reason: format!(
                "calling `{member}` here, where {} impls of the crate provide it, is not \
                 supported in Rawr yet",
                family.len(),
            )
            .into(),
            operation: at,
        })
    }

    /// A call of something Rawr doesn't know, as a method an imported type
    /// has no member for, in a pass that asks the crates for every miss at
    /// once (#662): the miss is kept, the
    /// arguments the call did not read are passed over, and the call reads
    /// as `!`, which any place takes, so the body goes on to its next miss.
    /// The pass fails with the first miss it kept. Any other result is as
    /// it was. A miss `attempt` returns early from inside an inference
    /// checkpoint leaves that checkpoint open; the pass goes on, so the
    /// checkpoints the attempt opened are closed with what they bound.
    #[cfg(feature = "rust-import")]
    pub(super) fn recover_miss(
        &mut self,
        start: Position,
        attempt: impl FnOnce(&mut Self) -> Result<ParsedExpr, Error>,
    ) -> Result<ParsedExpr, Error> {
        let depth = self.inference.depth;
        let error = match attempt(self) {
            Err(error) => error,
            result => return result,
        };
        if !self.recovers(&error) {
            return Err(error);
        }
        let mut end = self.position();
        if matches!(self.peek(), Token::Unit) {
            end = self.next().1;
        } else if matches!(self.peek(), Token::LeftParen) {
            let mut depth = 0usize;
            loop {
                match self.next() {
                    (
                        Token::LeftBrace | Token::LeftParen | Token::LeftBracket | Token::MapStart,
                        _,
                    ) => {
                        depth += 1;
                    }
                    (Token::RightBrace | Token::RightParen | Token::RightBracket, position) => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            end = position;
                            break;
                        }
                    }
                    (Token::EOF, _) => return Err(error),
                    _ => {}
                }
            }
        }
        self.inference.depth = depth;
        if let Error::UnknownType { name, .. } = &error {
            self.recovered_types.push((start, name.clone()));
        }
        self.recovered.push(error);
        Ok(self.operator_expr(origin::Fragment::from("()"), Ty::Never, span(start, end)))
    }

    /// Whether this pass goes on past `error` (`recover_miss`): it asks the
    /// crates for every miss at once, `error` misses an item Rawr doesn't
    /// know, and no call is waiting for its arguments.
    #[cfg(feature = "rust-import")]
    fn recovers(&self, error: &Error) -> bool {
        let missed = match error {
            Error::UnknownMember { .. }
            | Error::NotInModule { .. }
            | Error::UnknownType { .. }
            | Error::UnknownImport { .. }
            | Error::UnknownImports { .. } => true,
            Error::ImportedApplicationRequired { miss, .. } => miss.is_some(),
            _ => false,
        };
        self.recover_misses && missed && self.pending_arguments.is_none()
    }

    /// `value?` whose error conversion misses a member Rawr doesn't know,
    /// as a crate error's `into` that the facade lacks, in a pass that
    /// asks the crates for every miss at once (#662, #2733): the miss is
    /// kept and the `?` reads as its `Ok` value `ok`, so the statements
    /// after it are read for their own misses in the same pass. Any other
    /// failure is as it was.
    #[cfg(feature = "rust-import")]
    pub(super) fn recover_conversion_miss(
        &mut self,
        error: Error,
        ok: Ty,
        expression: Span,
    ) -> Result<ParsedExpr, Error> {
        if !self.recovers(&error) {
            return Err(error);
        }
        self.recovered.push(error);
        Ok(self.operator_expr(origin::Fragment::from("()"), ok, expression))
    }

    /// Whether `ty` is a call a recovered miss stands for (`recover_miss`),
    /// which reads as `!` in a pass that goes on past its misses.
    #[cfg(feature = "rust-import")]
    pub(super) fn recovered_never(&self, ty: &Ty) -> bool {
        self.recover_misses
            && !self.recovered.is_empty()
            && matches!(self.inference.resolve(ty), Ty::Never)
    }

    /// `value.method(..)` of an imported type that only a proof-backed
    /// application settles: the call's receiver, arguments and lexical
    /// scope name the application, which the registry holds once it is
    /// proved, on the host and in a generated runner alike.
    #[cfg(feature = "rust-import")]
    pub(super) fn parse_applied_method(
        &mut self,
        receiver: ParsedExpr,
        definition: &rawr_runtime::host::type_def::Definition,
        member: ImmutableString,
        path: &str,
        member_span: Span,
        miss: Option<Error>,
    ) -> Result<ParsedExpr, Error> {
        // A call outside the closed rules is the ordinary miss, when it is
        // one; otherwise the rule it is outside of.
        let unsupported = |reason: &str| {
            miss.clone().unwrap_or_else(|| Error::InvalidHostOperation {
                item: path.into(),
                reason: reason.into(),
                operation: member_span,
            })
        };
        let identity = definition.identity().imported().ok_or_else(|| {
            unsupported(&format!(
                "no method named `{member}` found for `{}` (E0599)",
                definition.path()
            ))
        })?;
        if !definition.parameters().is_empty() {
            return Err(unsupported(&format!(
                "calling `{member}`, which a trait impl provides, on a generic type is not \
                 supported in Rawr yet"
            )));
        }
        if self.pending_arguments.is_none()
            && !matches!(self.peek(), Token::LeftParen | Token::Unit)
        {
            return Err(unsupported(&method_without_call(&member)));
        }
        // Without the method's signature, a closure argument has no
        // parameter types, as `with_translation(v, |renderer| ..)` lends
        // the receiver as the trait's `&mut Self`. An argument that can't be
        // read so is the miss: demanded, the member's signature gives the
        // closure its types, as rustc's selection does before checking it.
        let (arguments, end) = match self.parse_call_arguments("host method arguments") {
            Ok(parsed) => parsed,
            Err(error) => return Err(miss.unwrap_or(error)),
        };
        let call_span = span(receiver.span.start(), end);
        let mut types = Vec::with_capacity(arguments.len());
        for argument in &arguments {
            types.push(
                instance_surface_type(&self.inference, &self.models, &argument.ty).ok_or_else(
                    || {
                        unsupported(&format!(
                            "a `{}` passed to `{member}`, which a trait impl provides, is not \
                             supported in Rawr yet",
                            argument.ty.name(&self.models)
                        ))
                    },
                )?,
            );
        }
        let scope = match self.lexical_scope(member_span) {
            Ok(scope) => scope,
            Err(error) => return Err(miss.unwrap_or(error)),
        };
        let call = rawr_import_vocabulary::surface::application::Call {
            receiver: rawr_identity::Definition::authenticated(*identity.as_bytes()),
            receiver_arguments: Box::new([]),
            name: member.as_str().into(),
            // Rust selects a `&mut self` method of any receiver and checks
            // its mutability afterwards, as `finish_host_method` does.
            mutable: true,
            arguments: types.into_boxed_slice(),
            scope,
        }
        .canonical();
        let Some((item, owner)) = self.models.host.applied(&call.key()) else {
            // Only an imported compilation can have the call proved; any
            // other reports the miss as it is.
            if self.imported.is_none()
                && let Some(miss) = miss
            {
                return Err(miss);
            }
            return Err(Error::ImportedApplicationRequired {
                item: path.into(),
                call: serde_json::to_vec(&call)
                    .expect("an application call encodes as JSON")
                    .into_boxed_slice(),
                miss: miss.map(Box::new),
                operation: member_span,
            });
        };
        let (item, owner) = (item.clone(), owner.clone());
        // A kept check of this source holds while the registry answers the
        // call with the same application.
        self.read(super::kept::Read::application(call.key(), &item));
        self.finish_host_method(
            receiver,
            definition,
            &[item],
            Some(owner),
            false,
            member_span,
            arguments,
            call_span,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn finish_host_method(
        &mut self,
        receiver: ParsedExpr,
        definition: &rawr_runtime::host::type_def::Definition,
        items: &[rawr_runtime::host::item::Definition],
        owner: Option<rawr_runtime::host::facade::Dependency>,
        scoped: bool,
        member_span: Span,
        mut arguments: Vec<ParsedExpr>,
        call: Span,
    ) -> Result<ParsedExpr, Error> {
        self.deref_facade_strings(items, &mut arguments)?;
        let (item, signature) =
            self.select_host_signature(items, Some(&receiver.ty), &mut arguments, false, call)?;
        // `reader.config_mut().trim_text(true)`: a `&mut self` method of an
        // imported value reached through a method's `&mut` output, which
        // is read and stored as a borrow guard's place (D554, D558 slice 2).
        let through_guard = matches!(
            &receiver.lvalue,
            Some(Lvalue::Nested(nested)) if nested
                .steps
                .iter()
                .any(|step| matches!(step, PlaceStep::Cell { native: true, .. }))
        );
        if definition.identity().imported().is_some() && !scoped {
            match item.receiver() {
                Some(receiver::Mode::Shared) => {}
                Some(receiver::Mode::Mutable) if through_guard => {}
                Some(receiver::Mode::Mutable) => {
                    self.require_mutable_host_receiver(&receiver, member_span, &item)?;
                }
                Some(receiver::Mode::Owned) => {
                    self.consume_host_receiver(&receiver, member_span, &item)?;
                }
                None => {
                    return Err(Error::InvalidHostOperation {
                        item: item.path().into(),
                        reason: format!(
                            "`{name}` is an associated function, not a method; call it as \
                             `{path}(..)` (E0599)",
                            name = item.path_ref().name(),
                            path = item.path()
                        )
                        .into(),
                        operation: member_span,
                    });
                }
            }
        }
        if signature.inputs.len() != arguments.len() {
            return Err(Error::argument_count(
                Callee::Method,
                item.path(),
                signature.inputs.len(),
                arguments.len(),
                span(member_span.start(), call.end()),
            ));
        }
        for (expected, argument) in signature.inputs.iter().zip(arguments.iter_mut()) {
            // An array where the method takes a slice or an iterable, as
            // iced's `fonts([..])` takes `impl IntoIterator`, as a
            // function's argument is (`call_host_function`).
            if let (
                Ty::Array {
                    kind: sequence::Kind::Vec,
                    ..
                },
                Ty::Array {
                    element,
                    kind: sequence::Kind::Array(_),
                },
            ) = (
                self.inference.resolve(expected),
                self.inference.resolve(&argument.ty),
            ) {
                argument.ty = Ty::Array {
                    element,
                    kind: sequence::Kind::Vec,
                };
            }
            self.collect_iterable(expected, argument);
            self.fill_fn_bound(expected, argument);
            self.coerce_crate_argument(expected, argument)?;
            self.lend_guarded_place(expected, argument)?;
            if item.imported_identity().is_some() {
                self.consume_imported_value(argument, &item.path(), call)?;
            }
            self.move_local(argument)?;
        }
        let output = self.inference.resolve(&signature.output);
        self.reject_invocation(&output, call, "returned by a method")?;
        let outcome = item.outcome();
        let evaluation = item.evaluation();
        let ty = output.clone();
        let types = arguments
            .iter()
            .map(|argument| argument.ty.clone())
            .collect::<Vec<_>>();
        #[cfg(feature = "rust-import")]
        self.refuse_unlent_call(&item, call)?;
        let summary = self.host_summary(
            &item,
            Some(&receiver.ty),
            &self.inference.resolve(&ty),
            &types,
        );
        self.note_call(call.end(), summary);
        let mutable = item.receiver() == Some(receiver::Mode::Mutable);
        let shared = item.receiver() == Some(receiver::Mode::Shared);
        let guard = item.guard();
        let opens = item.opens();
        let mut places = copied_places(&self.inference, &signature.inputs, &arguments);
        places.retain(|place| !self.mutably_lent_fields.contains(place.source.as_str()));
        move_into_call(&self.inference, &signature.inputs, &mut arguments);
        let helper = self.push_intrinsic(
            item,
            owner,
            Some(&receiver),
            &mut arguments,
            output,
            signature.requirements,
            call,
        )?;
        // `animation.go_mut(..)` of a facade value in a place: a local is
        // changed where it is. Any other place is changed through a copy,
        // which is stored back, as a script `&mut self` method's receiver is.
        // A place below a `&mut` binding is reached through it without
        // `mut`, as iced's `state.editor.input.layout(..)` of `let state =
        // tree.state.downcast_mut::<Internal<..>>();` is
        // (`require_mutable_place`).
        if mutable
            && (definition.identity().imported().is_none() || through_guard)
            && !scoped
            && self.host_witnesses.is_empty()
            && let Some(lvalue) = receiver.lvalue.clone()
        {
            self.require_mutable_place(&lvalue, member_span)?;
            if let Some(mut source) = in_place(&receiver) {
                let (mut prelude, operands) = self.private_operands(&helper, arguments);
                source.push_text(format!(".{helper}("));
                source.push(origin::Fragment::join(operands, ", "));
                source.push_text(")");
                prelude.push(source);
                let value = ParsedExpr {
                    prelude: origin::Fragment::default(),
                    source: prelude.surrounded("{ ", " }"),
                    ty,
                    span: call,
                    lvalue: None,
                    outcome,
                    evaluation,
                }
                .retain_origin();
                let value = self.copied_places_back(value, &places)?;
                return Ok(self.guarded(value, guard));
            }
            let place = self.temporary("receiver");
            let result = self.temporary("result");
            let mut prelude = origin::Fragment::default();
            let operands = arguments
                .into_iter()
                .enumerate()
                .map(|(index, argument)| {
                    self.materialize(argument, &format!("{helper}_arg_{index}"), &mut prelude)
                })
                .collect::<Vec<_>>();
            let mut source = origin::Fragment::plain("{ ");
            source.push(prelude);
            source.push_text(format!("let {place} = "));
            source.push(receiver.rendered_source());
            source.push_text(format!("; let {result} = {place}.{helper}("));
            source.push(origin::Fragment::join(operands, ", "));
            source.push_text("); ");
            let store = self.store_lvalue(&lvalue, origin::Fragment::plain(place))?;
            source.push(store);
            source.push_text(format!(" {result} }}"));
            let value = ParsedExpr {
                prelude: origin::Fragment::default(),
                source,
                ty,
                span: call,
                lvalue: None,
                outcome,
                evaluation,
            }
            .retain_origin();
            // A guard the method gives through a guard's place, as
            // `builder.enable_io().enable_time()` gives, is a place too.
            let value = self.copied_places_back(value, &places)?;
            return Ok(self.guarded(value, guard));
        }
        // A `&self` receiver that is a local is lent where it is. It is
        // read after the arguments, which Rust's borrow of it keeps from
        // changing it. A local's field or element is lent where it is too,
        // as the receiver of a method call on that place.
        let place = in_place(&receiver).filter(|_| self.host_witnesses.is_empty());
        let (prelude, source) = if shared && self.normalize_private_calls && receiver.is_local() {
            let (prelude, operands) = self.private_operands(&helper, arguments);
            let source = self.op_call(&helper, std::iter::once(receiver.source).chain(operands));
            (prelude, source)
        } else if shared
            && self.normalize_private_calls
            && let Some(mut source) = place
        {
            let (prelude, operands) = self.private_operands(&helper, arguments);
            source.push_text(format!(".{helper}("));
            source.push(origin::Fragment::join(operands, ", "));
            source.push_text(")");
            (prelude, source)
        } else {
            self.private_call(&helper, std::iter::once(receiver).chain(arguments))
        };
        let value = ParsedExpr {
            prelude,
            source,
            ty,
            span: call,
            lvalue: None,
            outcome,
            evaluation,
        }
        .retain_origin();
        let value = self.scoped_call(value, opens, &places)?;
        Ok(self.guarded(value, guard))
    }

    /// `value`, a host method's output, as its borrow guard gives it
    /// (`guarded_output`), or itself for a method that gives none.
    fn guarded(
        &mut self,
        value: ParsedExpr,
        guard: Option<rawr_runtime::host::item::Guard>,
    ) -> ParsedExpr {
        match guard {
            None => value,
            Some(guard) => self.guarded_output(value, guard),
        }
    }

    /// An imported method's borrow guard output, as `state.read()` and
    /// `state.write()` give: `&T` of the copy a `Deref` guard's call gives,
    /// or `&mut T` of the place a `DerefMut` guard's call gives, read and
    /// stored as a `RefCell`'s `borrow_mut()` is. So `*state.write() += 1`
    /// reads the target and stores it back in one statement, and `let mut
    /// v = state.write();` keeps the place for `v`'s block.
    pub(super) fn guarded_output(
        &mut self,
        mut value: ParsedExpr,
        guard: rawr_runtime::host::item::Guard,
    ) -> ParsedExpr {
        let inner = value.ty.clone();
        match guard {
            rawr_runtime::host::item::Guard::OptionShared => {
                // `Some` of a copy of the target, typed as Rust's `Option<&T>`.
                if let Ty::Option(target) = self.inference.resolve(&inner) {
                    value.ty = Ty::Option(Box::new(Ty::Reference {
                        mutable: false,
                        target,
                    }));
                }
                return value;
            }
            rawr_runtime::host::item::Guard::OptionMutable => return self.optional_guard(value),
            rawr_runtime::host::item::Guard::Shared | rawr_runtime::host::item::Guard::Mutable => {}
        }
        if guard == rawr_runtime::host::item::Guard::Shared {
            value.ty = Ty::Reference {
                mutable: false,
                target: Box::new(inner),
            };
            return value;
        }
        let call = value.span;
        let borrow = value.rendered_source();
        let source = self.prelude_op(PreludeOp::CellGet, [borrow.clone()]);
        let mut expression = self.operator_expr(
            source,
            Ty::Reference {
                mutable: true,
                target: Box::new(inner.clone()),
            },
            call,
        );
        expression.outcome = value.outcome;
        expression.evaluation = value.evaluation;
        let place = self.temporary("cell");
        self.bindings.insert(
            place.as_str().into(),
            Binding {
                ty: Ty::Unknown,
                mutable: true,
                available: true,
                declaration: call,
                kind: BindingKind::Local,
            },
        );
        expression.lvalue = Some(Lvalue::Nested(Box::new(lvalue::Nested {
            binding: place.as_str().into(),
            base: borrow.clone(),
            steps: vec![PlaceStep::Cell {
                release: true,
                native: true,
            }],
            ty: inner.clone(),
        })));
        self.last_cell_borrow = Some(cell::CellBorrow {
            span: call,
            borrow,
            mutable: true,
            inner,
            native: true,
        });
        expression
    }

    /// A `&mut T` argument of a host call that is a place a crate method
    /// lent `&mut` (`guarded_output`), as `fill(buffer.get_mut(0), 7)`
    /// (#1318): its value is read out of the place before the statement,
    /// lent to the call, and set back into the place after it, so what
    /// the call writes reaches the crate's own value.
    pub(super) fn lend_guarded_place(
        &mut self,
        expected: &Ty,
        argument: &mut ParsedExpr,
    ) -> Result<(), Error> {
        if !matches!(
            self.inference.resolve(expected),
            Ty::Reference { mutable: true, .. }
        ) {
            return Ok(());
        }
        let Some(Lvalue::Nested(nested)) = &argument.lvalue else {
            return Ok(());
        };
        if !nested
            .steps
            .iter()
            .any(|step| matches!(step, PlaceStep::Cell { native: true, .. }))
        {
            return Ok(());
        }
        let nested = nested.clone();
        argument.source = self.nested_place(&nested)?;
        argument.prelude = origin::Fragment::default();
        argument.lvalue = None;
        Ok(())
    }

    /// An imported method's `Option<&mut T>` lent from its receiver, as
    /// iced's `pane_grid::State::get_mut(pane)`: the call gives `Some` of a place
    /// (`island::place::Place`) or `None`. The value is `Some` of a copy of
    /// the target, whose place a pattern's `&mut` binding reaches through
    /// the place at each use (`pattern_place`).
    pub(super) fn optional_guard(&mut self, value: ParsedExpr) -> ParsedExpr {
        let call = value.span;
        let target = match self.inference.resolve(&value.ty) {
            Ty::Option(target) => *target,
            other => other,
        };
        let slot = self.temporary("borrowed");
        self.field_entries.push((
            origin::Fragment::plain(format!("let {slot} = (); ")),
            origin::Fragment::default(),
        ));
        self.bindings.insert(
            slot.as_str().into(),
            Binding {
                ty: Ty::Unknown,
                mutable: true,
                available: true,
                declaration: call,
                kind: BindingKind::Local,
            },
        );
        let held = origin::Fragment::plain(slot.as_str());
        let present = self.prelude_op(PreludeOp::IsSome, [held.clone()]);
        let place = self.prelude_op(PreludeOp::Unwrap, [held]);
        let read = self.prelude_op(PreludeOp::CellGet, [place.clone()]);
        let some = self.prelude_op(PreludeOp::Some, [read]);
        let none = self.prelude_op(PreludeOp::None, []);
        // A pattern matching the value makes the call and reaches the place.
        let mut find = origin::Fragment::plain(format!("{slot} = "));
        find.push(value.rendered_source());
        find.push_text("; ");
        let missing = present.clone().surrounded("!(", ")");
        self.optional_subjects.insert(call, (find, missing));
        let mut source = origin::Fragment::plain(format!("{{ {slot} = "));
        source.push(value.rendered_source());
        source.push_text("; if ");
        source.push(present);
        source.push_text(" { ");
        source.push(some);
        source.push_text(" } else { ");
        source.push(none);
        source.push_text(" } }");
        let ty = Ty::Option(Box::new(Ty::Reference {
            mutable: true,
            target: Box::new(target.clone()),
        }));
        let mut parsed = self.operator_expr(source.surrounded("(", ")"), ty, call);
        parsed.outcome = value.outcome;
        parsed.evaluation = value.evaluation;
        parsed.lvalue = Some(Lvalue::Nested(Box::new(lvalue::Nested {
            binding: slot.as_str().into(),
            base: place,
            steps: vec![PlaceStep::Cell {
                release: false,
                native: true,
            }],
            ty: target,
        })));
        parsed
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn ambiguous_imported_member(
        &mut self,
        ty: &Ty,
        member: &str,
        member_span: Span,
        method: bool,
    ) -> Option<Error> {
        let (identity, owner, alias) = ty.imported_alias_context()?;
        if alias.is_some() {
            return None;
        }
        // `to_string()` is Rust's blanket `ToString`, through `Display`
        // (`parse_host_method`).
        if method && member == "to_string" && self.imported_member_owner(ty, member).is_none() {
            return None;
        }
        // `into()` is std's blanket `Into` over the target's `From`, which
        // the use site picks (`parse_host_into`), whatever alias names the
        // type.
        if method && member == "into" && matches!(self.peek(), Token::Unit) {
            return None;
        }
        // `Ord`'s provided `min`, `max` and `clamp` of a type whose crate
        // implements `Ord` are `Ord`'s (`parse_ord_method`), whatever path
        // names the type, as iced_core's `Shell::request_redraw_at` keeps
        // `self.redraw_request.min(..)`.
        if method && matches!(member, "min" | "max" | "clamp") && self.ord_type(ty).is_some() {
            return None;
        }
        // Every alias names the same Rust type: a method any alias has is
        // the type's own, and so is a field, as `frame.area().x` reads
        // `Rect::x` whichever path `Frame::area` names `Rect` by.
        if method && self.imported_member_owner(ty, member).is_some() {
            return None;
        }
        if !method && self.imported_field_owner(ty, member).is_some() {
            return None;
        }
        // An adaptor of std's `Iterator` on a crate's iterator, as `map` of
        // itertools' `Product`, is the program's own chain over its `next`
        // (`iterator_receiver`), and a method of a trait in scope that every
        // iterator has, as `cartesian_product`, is the trait's.
        if method
            && (self.iterator_receiver(ty, member)
                || self.type_implements(ty, "Iterator")
                    && std_method::iterator(member, |_| true).is_none()
                    && self.scoped_trait_member(member).is_some())
        {
            return None;
        }
        let paths = self
            .models
            .host
            .imported_type_paths(identity, owner, rawr_runtime::host::Reach::Every)?
            .collect::<Vec<_>>();
        let first = paths.first()?;
        // `Trait::method(value)` the trait answers over its `Self`
        // (`spliced_trait_call`) needs no member of the type's own.
        if method && self.spliced_trait_member(member, member_span).is_some() {
            return None;
        }
        // A method no alias has yet may come from a trait the type
        // implements: demand it through the first alias.
        if method
            && paths.iter().all(|path| {
                self.models
                    .host
                    .entry(&format!("{path}::{member}"))
                    .is_none()
            })
        {
            let error = Error::UnknownMember {
                owner: first.as_str().into(),
                member: member.into(),
                reference: member_span,
            };
            return Some(self.native_miss(true, error));
        }
        let item = if method {
            format!("{first}::{member}")
        } else {
            first.clone()
        };
        Some(Error::InvalidHostOperation {
            item: item.into(),
            reason: format!(
                "`{member}` is reachable from this value's type by several paths; name it by \
                 one of: {}",
                paths.join(", ")
            )
            .into(),
            operation: member_span,
        })
    }

    /// `Preset::to_string` of an imported type that has no `to_string` of
    /// its own: Rust's blanket `ToString` through its `Display`, as a
    /// function value `|value: &Preset| value.to_string()`. `None` for any
    /// other member, or a call.
    #[cfg(feature = "rust-import")]
    pub(super) fn imported_to_string_value(
        &mut self,
        definition: &rawr_runtime::host::type_def::Definition,
        facade: Option<rawr_runtime::host::facade::Dependency>,
        member: &str,
        owner_span: Span,
        member_span: Span,
    ) -> Result<Option<ParsedExpr>, Error> {
        if member != "to_string"
            || !definition.parameters().is_empty()
            || matches!(self.peek(), Token::Unit)
        {
            return Ok(None);
        }
        let ty = Ty::Host {
            proof: HostTyProof::new(definition.clone(), Some(definition.clone()), facade),
            arguments: Box::default(),
        };
        if self.imported_member_owner(&ty, member).is_some() {
            return Ok(None);
        }
        // `Look::to_string(&look)`: `look.to_string()`.
        if matches!(self.peek(), Token::LeftParen) {
            let Some(tokens) = self.path_method_call(member, member_span, None) else {
                return Err(Error::argument_count(
                    Callee::AssociatedFunction,
                    format!("{}::{member}", definition.path()),
                    1,
                    0,
                    span(owner_span.start(), member_span.end()),
                ));
            };
            self.splice_tokens(tokens);
            return self.parse_primary().map(Some);
        }
        let receiver = Ty::Reference {
            mutable: false,
            target: Box::new(ty),
        };
        self.method_value(member.into(), Box::new([receiver]), owner_span, member_span)
            .map(Some)
    }

    /// The first alias of an imported value's type that has `member`, for a
    /// value no alias names (a function's result). Every alias is the same
    /// Rust type, so the method is the same through each.
    #[cfg(feature = "rust-import")]
    pub(super) fn imported_member_owner(
        &self,
        ty: &Ty,
        member: &str,
    ) -> Option<rawr_runtime::host::type_def::Definition> {
        let (identity, owner, None) = ty.imported_alias_context()? else {
            return None;
        };
        self.models
            .host
            .imported_type_paths(identity, owner, rawr_runtime::host::Reach::Every)?
            .find(|path| {
                self.models
                    .host_items(&format!("{path}::{member}"))
                    .is_some()
            })
            .and_then(|path| self.models.host.type_(&path).cloned())
    }

    /// `path`, the member `member` of the imported type `definition` at
    /// the path the program writes, or the same member at another of the
    /// type's paths when only that one has it: a type is one type at every
    /// path that reaches it (`host::defined`), so `iced::Border::default` is
    /// the `default` a crate-source module bound at
    /// `__rawr_source_iced_widget::core::Border`.
    #[cfg(feature = "rust-import")]
    pub(super) fn imported_member_path(
        &self,
        definition: &rawr_runtime::host::type_def::Definition,
        path: String,
        member: &str,
    ) -> String {
        if self.models.host_items(&path).is_some() {
            return path;
        }
        let Some(identity) = definition.identity().imported() else {
            return path;
        };
        self.models
            .host
            .imported_type_paths_anywhere(identity, rawr_runtime::host::Reach::Every)
            .map(|owner| format!("{owner}::{member}"))
            .find(|other| self.models.host_items(other).is_some())
            .unwrap_or(path)
    }

    /// The imported type `ty` as another crate's facade names it, when only
    /// that facade has `member`: a trait of that crate gives it by an impl
    /// for this crate's type, as ratzilla's `impl<B> WebRenderer for
    /// Terminal<B>` gives ratatui's terminal `draw_web` (#1450).
    #[cfg(feature = "rust-import")]
    fn imported_member_elsewhere(
        &self,
        ty: &Ty,
        member: &str,
    ) -> Option<rawr_runtime::host::type_def::Definition> {
        let (identity, _, _) = ty.imported_alias_context()?;
        self.models
            .host
            .imported_type_paths_anywhere(identity, rawr_runtime::host::Reach::Every)
            .find(|path| {
                self.models
                    .host_items(&format!("{path}::{member}"))
                    .is_some()
            })
            .and_then(|path| self.models.host.type_(&path).cloned())
    }

    /// The path to demand an imported type's `member` at, as its `from`,
    /// when none of its paths has one yet: its crate's public path, as
    /// `events::conversions::Background`, before the hidden one.
    #[cfg(feature = "rust-import")]
    pub(super) fn imported_public_path(&self, ty: &Ty, member: &str) -> Option<ImmutableString> {
        let (identity, owner, _) = ty.imported_alias_context()?;
        // Each read takes the type's paths only as far as it needs them:
        // the hidden ones are found only once a read goes past the public.
        let paths = || {
            self.models
                .host
                .imported_type_paths(identity, owner, rawr_runtime::host::Reach::Every)
        };
        if paths()?.any(|path| {
            self.models
                .host_items(&format!("{path}::{member}"))
                .is_some()
        }) {
            return None;
        }
        let mut paths = paths()?.peekable();
        let first = paths.peek().cloned();
        paths
            .find(|path| !path.contains("::__rawr_crate_"))
            .or(first)
            .map(|path| path.as_str().into())
    }

    /// The inputs and output of a crate value whose type is an opaque
    /// `impl Fn(A..) -> B`, as iced's `Function::with` gives: its type's
    /// arguments the classifier marked as the bound's (`Definition::callable`).
    #[cfg(feature = "rust-import")]
    pub(super) fn native_callable(&self, ty: &Ty) -> Option<(Vec<Ty>, Ty)> {
        let Ty::Host { proof, arguments } = self.inference.resolve(ty) else {
            return None;
        };
        let callable = *rawr_import_vocabulary::surface::identity::callable().as_bytes();
        let argument = |name: &str| {
            proof
                .definition
                .associated(&callable, name)
                .and_then(|position| arguments.get(position).cloned())
        };
        let output = argument("Output")?;
        let inputs = (0..)
            .map_while(|index| argument(&format!("Input{index}")))
            .collect();
        Some((inputs, output))
    }

    /// Whether the crate gives the host type `ty` (or the type it refers
    /// to) a member `member` of its own.
    #[cfg(feature = "rust-import")]
    pub(super) fn host_has_member(&self, ty: &Ty, member: &str) -> bool {
        let resolved = match self.inference.resolve(ty) {
            Ty::Reference { target, .. } => self.inference.resolve(&target),
            ty => ty,
        };
        let member = rawr_runtime::tokenizer::unraw(member);
        resolved
            .host_alias()
            .cloned()
            .or_else(|| self.imported_member_owner(&resolved, member))
            .is_some_and(|definition| {
                self.models
                    .host_items(&format!("{}::{member}", definition.path()))
                    .is_some()
            })
    }

    /// Whether the method `member` of the crate type `ty` is one an opened
    /// module runs from source as the type's inherent method
    /// (`rawr_runtime::naming::is_inherent`): the crate's own item of the name is
    /// that same method.
    #[cfg(feature = "rust-import")]
    pub(super) fn source_inherent(&self, ty: &Ty, member: &str) -> bool {
        owner_id(ty).is_some_and(|owner| {
            self.models
                .trait_functions(owner, member)
                .is_some_and(|definitions| {
                    definitions.iter().any(|definition| {
                        definition
                            .trait_name()
                            .is_some_and(|name| rawr_runtime::naming::is_inherent(name))
                    })
                })
        })
    }

    /// Whether `definition`, an associated function of a crate type's
    /// inherent trait an opened module gives it, runs a call of it that
    /// starts at `at` from source (D1187.1): the build holds no native
    /// function of its name on the type, or the verdict runs the call from
    /// source. Every other call stays the native function's.
    #[cfg(feature = "rust-import")]
    pub(super) fn runs_from_source(
        &self,
        definition: &method::Definition,
        at: rawr_runtime::Position,
    ) -> bool {
        self.models
            .host_items(&format!(
                "{}::{}",
                definition.owner_name(),
                definition.name()
            ))
            .is_none()
            || self.sourced_method(at).as_ref() == Some(definition)
    }

    /// In a method of an opened module's inherent impl, the impl's `Self`
    /// and its function the next path segment names, when the impl's
    /// trait (`crate_source::inherent`) holds it, as `Self::new` in iced's
    /// `impl Tree` names its generic `new`.
    #[cfg(feature = "rust-import")]
    pub(super) fn source_inherent_function(&mut self) -> Option<(Ty, method::Definition)> {
        let trait_name = self.impl_trait.clone()?;
        if !rawr_runtime::naming::is_inherent(&trait_name) {
            return None;
        }
        let Token::Identifier(member) = self.peek_second() else {
            return None;
        };
        let self_ty = self.self_ty.clone()?;
        let definition = self
            .source_inherent_member(owner_id(&self_ty)?, member.as_str())
            .filter(|definition| definition.trait_name() == Some(&trait_name))?;
        Some((self_ty, definition))
    }

    /// The generic function or method `member` an opened module's
    /// inherent impl (`crate_source::inherent`) gives the crate type
    /// `owner`, as iced's tree module gives `Tree` its generic `new`: the
    /// crate's own item of the name is that same function, run from source
    /// at the call's types. The module's concrete functions aren't the
    /// impl's.
    #[cfg(feature = "rust-import")]
    pub(super) fn source_inherent_member(
        &self,
        owner: type_def::Id,
        member: &str,
    ) -> Option<method::Definition> {
        self.models
            .trait_functions(owner, member)?
            .iter()
            .find(|definition| {
                definition
                    .trait_name()
                    .is_some_and(|name| rawr_runtime::naming::is_inherent(name))
            })
            .cloned()
    }

    /// The first step of Rust's method probe (`receiver_rank`) at which
    /// the crate type `ty` has an inherent method `member` of its own, not
    /// one of a trait's impl: Text's builder `size(self, ..)` beside its
    /// `Widget::size(&self)`.
    pub(super) fn host_inherent_rank(&self, ty: &Ty, member: &str) -> Option<u8> {
        #[cfg(feature = "rust-import")]
        {
            let resolved = self.inference.resolve(ty);
            let member = rawr_runtime::tokenizer::unraw(member);
            let definition = resolved
                .host_alias()
                .cloned()
                .or_else(|| self.imported_member_owner(&resolved, member))?;
            self.models
                .host_items(&format!("{}::{member}", definition.path()))?
                .iter()
                .filter(|item| item.trait_member().is_none())
                .filter_map(rawr_runtime::host::item::Definition::receiver)
                .map(super::op::receiver_rank)
                .min()
        }
        #[cfg(not(feature = "rust-import"))]
        {
            let _ = (ty, member);
            None
        }
    }

    /// `receiver.member(..)`, a call of a method a crate type declares
    /// inherently that the running build holds no native code for, as a
    /// from-source `Container::diff` calls iced_core's generic
    /// `Tree::diff_children`: it runs from source at every instance, so it
    /// lowers to the function over its owner the reveal's piece declares
    /// (D1186.2, D1187.3). While no piece declares it, the call is kept for
    /// the reveal by the type's path and the member, which find its source
    /// whatever path the body wrote the type by, and the receiver comes
    /// back for the miss.
    #[cfg(feature = "rust-import")]
    pub(super) fn crate_source_method_call(
        &mut self,
        receiver: ParsedExpr,
        definition: &rawr_runtime::host::type_def::Definition,
        member: &str,
        member_span: Span,
    ) -> Result<Result<ParsedExpr, ParsedExpr>, Error> {
        let calls = self.pending_arguments.is_some()
            || matches!(self.peek(), Token::LeftParen | Token::Unit);
        // A body of the crate's own run from source may call the type's
        // private inherent method too, as heaps's `decrease_key` calls
        // `self.position(old)`, which no facade lists: its source is found
        // by its path, or the miss stands (D1197.2, #2791).
        let inherent = definition.inherent(rawr_runtime::tokenizer::unraw(member))
            || self.models.crate_source();
        if !calls
            || !inherent
            || self
                .models
                .host_items(&format!("{}::{member}", definition.path()))
                .is_some()
        {
            return Ok(Err(receiver));
        }
        let at = member_span.start();
        let Some(function) = self.sourced_member(at) else {
            self.crate_sources
                .push((at, format!("{}::{member}", definition.path()).into()));
            return Ok(Err(receiver));
        };
        // Each argument may lend a place to a `&mut` parameter of the
        // function over the owner, as `std::slice::from_mut(&mut
        // self.content)` lends its one element.
        let (arguments, end) = match self.pending_arguments.take() {
            Some(pending) => pending,
            None if matches!(self.peek(), Token::Unit) => (Vec::new(), self.next().1),
            None => self.parse_borrowing_arguments("method arguments")?,
        };
        self.member_call(receiver, function, (arguments, end), member_span)
            .map(Ok)
    }

    /// The miss of `definition::member` when `member` names a public
    /// inherent item of the crate type `definition` and no inherent item of
    /// it was read: rustc takes the type's inherent item over any trait's,
    /// so the check takes no trait's in its place (D1127.2).
    #[cfg(feature = "rust-import")]
    pub(super) fn unread_inherent(
        &self,
        definition: &rawr_runtime::host::type_def::Definition,
        member: &str,
        reference: Span,
    ) -> Option<Error> {
        let member = rawr_runtime::tokenizer::unraw(member);
        if !definition.inherent(member) {
            return None;
        }
        let read = self
            .models
            .host_items(&format!("{}::{member}", definition.path()))
            .is_some_and(|items| items.iter().any(|item| item.trait_member().is_none()));
        (!read).then(|| Error::UnknownMember {
            owner: definition.path().into(),
            member: member.into(),
            reference,
        })
    }

    /// The first alias of an imported type with no alias of its own whose
    /// struct has the field `member`.
    #[cfg(feature = "rust-import")]
    pub(super) fn imported_field_owner(
        &self,
        ty: &Ty,
        member: &str,
    ) -> Option<rawr_runtime::host::type_def::Definition> {
        let (identity, owner, None) = ty.imported_alias_context()? else {
            return None;
        };
        self.models
            .host
            .imported_type_paths(identity, owner, rawr_runtime::host::Reach::Every)?
            .filter_map(|path| self.models.host.type_(&path))
            .find(|definition| {
                matches!(definition.shape(), rawr_runtime::host::type_def::Shape::Struct { fields, .. }
                    if fields.iter().any(|field| field.name() == member && self.names_field(field)))
            })
            .cloned()
    }

    /// Whether a call whose output borrows what it takes besides a
    /// receiver (`frame`) takes only text lent at `'static` and scalars: a
    /// string literal is `&'static str`, so rustc types
    /// `Slot::from("Verified")` a `Slot<'static, _>` that borrows nothing of
    /// the program's. Each such
    /// text is then marked (`PreludeOp::StaticText`), so the call pins it
    /// for the runner's life and gives a plain value, and no scope frame
    /// opens for it. A borrow of a local (`name.as_str()`) keeps its frame.
    pub(super) fn lend_static_texts(
        &mut self,
        frame: Option<rawr_runtime::host::item::Frame>,
        arguments: &mut [ParsedExpr],
    ) -> bool {
        if frame != Some(rawr_runtime::host::item::Frame::Inputs) {
            return false;
        }
        let texts = arguments
            .iter()
            .map(|argument| self.static_text(argument))
            .collect::<Vec<_>>();
        let scalar = |parser: &Self, argument: &ParsedExpr| {
            matches!(
                parser.inference.resolve(&argument.ty),
                Ty::Int(_) | Ty::Float(_) | Ty::Bool | Ty::Char
            )
        };
        if !texts.contains(&true)
            || arguments
                .iter()
                .zip(&texts)
                .any(|(argument, text)| !text && !scalar(self, argument))
        {
            return false;
        }
        for (argument, _) in arguments.iter_mut().zip(texts).filter(|(_, text)| *text) {
            argument.source = self.prelude_op(PreludeOp::StaticText, [argument.rendered_source()]);
            argument.prelude = origin::Fragment::default();
        }
        true
    }

    /// Whether `argument` is text that borrows nothing of the body, as a
    /// string literal or a `const` of `&str` is: `&'static str`.
    pub(super) fn static_text(&self, argument: &ParsedExpr) -> bool {
        matches!(self.inference.resolve(&argument.ty), Ty::Str)
            && self
                .flow()
                .origins(argument.span)
                .is_some_and(<[_]>::is_empty)
    }

    /// `value`, a call of a `&mut self` method changing its receiver where
    /// it is, with each of its `&mut` array or string arguments (`places`)
    /// stored back from what it gives, as std's `Cursor::read_line(&mut
    /// self, buf: &mut String)` changes both.
    fn copied_places_back(
        &mut self,
        mut value: ParsedExpr,
        places: &[ParsedExpr],
    ) -> Result<ParsedExpr, Error> {
        if !places.is_empty() {
            value.source = self.copied_call(value.rendered_source(), places)?;
            value.prelude = origin::Fragment::default();
        }
        Ok(value)
    }

    /// A host call whose value borrows what it takes (`opens`, D558 tier
    /// 1), or that copies `&mut` arrays in and back out (`places`). A call
    /// that doesn't open a scope frame gives its value and then each copy.
    /// One that does is bound by a `let` at the start of the statement it
    /// is in, so the statement runs inside the frame. Its copies come back
    /// when the frame ends, and are stored after the statement, where its
    /// value no longer borrows them, as rustc's borrow of them ends.
    pub(super) fn scoped_call(
        &mut self,
        mut value: ParsedExpr,
        opens: bool,
        places: &[ParsedExpr],
    ) -> Result<ParsedExpr, Error> {
        if !opens {
            if places.is_empty() {
                return Ok(value);
            }
            value.source = self.copied_call(value.rendered_source(), places)?;
            value.prelude = origin::Fragment::default();
            return Ok(value);
        }
        if self.frames.is_empty() {
            return Err(
                self.unsupported("a call whose value borrows what it takes, outside a statement")
            );
        }
        // The frame opens ahead of the statement: a call or assignment
        // written before this call in it, outside it, would run after it.
        let start = value.span.start();
        if let Some((statement, effects)) = self.frame_effects.last_mut() {
            effects.retain(|(at, _)| *at < start);
            // The calls of an array's earlier elements, bound ahead of the
            // frame (`FrameArray`).
            let depth = self.frames.len();
            if let Some(array) = self
                .frame_arrays
                .last_mut()
                .filter(|array| array.depth == depth && array.start >= *statement)
            {
                let (element, index, mark) = array.element;
                if !effects.is_empty()
                    && effects
                        .iter()
                        .all(|(_, noted)| (array.noted..element).contains(noted))
                {
                    effects.clear();
                    if array.bound.last().is_none_or(|(last, _)| *last != index) {
                        array.bound.push((index, mark));
                    }
                }
            }
        }
        // `x.f().g(&self.field)`: the receiver whose call ran is bound
        // ahead of the frame, so it runs first, as rustc evaluates it.
        self.bind_receiver_ahead(start);
        if let Some((statement, effects)) = self.frame_effects.last()
            && let Some(&(earlier, _)) = effects.first()
        {
            let line = statement.line().unwrap_or_default();
            return Err(Error::UnsupportedNominalSyntax {
                construct: rawr_resolve::Unsupported::said(format!(
                    "a call or assignment run before a call whose value borrows a local it \
                     takes, in the statement at line {line}, is not supported in Rawr yet"
                )),
                source: point_span(earlier),
            });
        }
        let made = self.temporary("frame");
        let mut frame = Frame {
            drops: self.drop_use(&value.ty) != drops::DropUse::None,
            ..Frame::default()
        };
        let bound = if places.is_empty() {
            frame.inner.push_text(format!("let {made} = "));
            frame.inner.push(value.rendered_source());
            frame.inner.push_text("; ");
            made.to_string()
        } else {
            // `made` keeps the frame the call made, and `frame` opens it.
            let opened = self.temporary("opened");
            frame.outer.push_text(format!("let {made} = (); "));
            frame.inner.push_text(format!("{made} = "));
            frame.inner.push(value.rendered_source());
            frame.inner.push_text(format!("; let {opened} = {made}; "));
            let helper = self.push_op(Op::Prelude(PreludeOp::FrameCopy));
            for (index, place) in places.iter().enumerate() {
                let stored = self.store_into(place, &format!("{helper}({made}, {index})"))?;
                frame.after.push(stored);
                frame.after.push_text(" ");
            }
            opened.to_string()
        };
        if let Some(frames) = self.frames.last_mut() {
            frames.push(frame);
        }
        self.bindings.insert(
            bound.as_str().into(),
            Binding {
                ty: value.ty.clone(),
                mutable: true,
                available: true,
                declaration: value.span,
                kind: BindingKind::Local,
            },
        );
        value.prelude = origin::Fragment::default();
        value.source = origin::Fragment::plain(bound.clone());
        value.lvalue = Some(Lvalue::Binding {
            binding: bound.as_str().into(),
            ty: value.ty.clone(),
        });
        Ok(value.retain_origin())
    }

    /// Binds the receiver of the innermost method call whose argument is
    /// being parsed ahead of the statement, in a frame of its own, when
    /// every call or assignment the statement ran before `start` ran in it
    /// (`PendingReceiver`): the frame an argument opens after it then
    /// runs after the receiver, as rustc's order is, whatever the receiver
    /// does. Those calls are then ahead of the frame.
    fn bind_receiver_ahead(&mut self, start: Position) {
        let depth = self.frames.len();
        let Some((_, effects)) = self.frame_effects.last() else {
            return;
        };
        if effects.is_empty() {
            return;
        }
        let Some(index) = self.pending_receivers.iter().rposition(|receiver| {
            let within = receiver.span.start()..=receiver.span.end();
            receiver.depth == depth
                && receiver.bound.is_none()
                && receiver.span.end() < start
                && effects.iter().all(|(at, _)| within.contains(at))
        }) else {
            return;
        };
        let bound = self.temporary("receiver");
        let receiver = &mut self.pending_receivers[index];
        let mut frame = Frame::default();
        frame.inner.push_text(format!("let {bound} = "));
        frame.inner.push(receiver.source.clone());
        frame.inner.push_text("; ");
        receiver.bound = Some(bound.to_string());
        if let Some(frames) = self.frames.last_mut() {
            frames.push(frame);
        }
        if let Some((_, effects)) = self.frame_effects.last_mut() {
            effects.clear();
        }
    }

    pub(super) fn consume_imported_value(
        &mut self,
        value: &ParsedExpr,
        operation: &str,
        span: Span,
    ) -> Result<(), Error> {
        // A borrow moves nothing: `&mut list` lends `list` to the call.
        if matches!(self.inference.resolve(&value.ty), Ty::Reference { .. }) {
            return Ok(());
        }
        if self
            .inference
            .resolve(&value.ty)
            .host()
            .and_then(|definition| definition.identity().imported())
            .is_none()
        {
            return Ok(());
        }
        if self.type_provides(&value.ty, capability::Kind::Copy) {
            return Ok(());
        }
        let Some(name) = variable_name(value.source.as_str()) else {
            return Ok(());
        };
        let Some(binding) = self.bindings.get_mut(name.as_str()) else {
            return Ok(());
        };
        if !binding.available {
            return Err(Error::InvalidHostOperation {
                item: operation.into(),
                reason: format!("use of moved value: `{name}` (E0382)").into(),
                operation: span,
            });
        }
        binding.available = false;
        let declaration = binding.declaration;
        self.moved_at.insert(declaration, value.span);
        Ok(())
    }

    /// `local.field` by value of a crate struct whose every field the
    /// program can name, as `action.task` of a crate's `Action` struct:
    /// only the field moves, as rustc moves it, and the struct's other
    /// fields stay for the program (#834), apart in the runner's slot. A
    /// struct behind a reference, or with fields the program can't name,
    /// still moves whole.
    #[cfg(feature = "rust-import")]
    fn moves_field_out(
        &mut self,
        receiver: &ParsedExpr,
        definition: &rawr_runtime::host::type_def::Definition,
    ) -> bool {
        let rawr_runtime::host::type_def::Shape::Struct {
            constructible: true,
            ..
        } = definition.shape()
        else {
            return false;
        };
        if receiver.lvalue.is_none()
            || !receiver.prelude.is_empty()
            || matches!(self.inference.resolve(&receiver.ty), Ty::Reference { .. })
        {
            return false;
        }
        let local = variable_name(receiver.source.as_str())
            .and_then(|name| self.bindings.get(name.as_str()))
            .is_some_and(|binding| matches!(binding.kind, BindingKind::Local));
        if local {
            self.flow().moved(receiver.span.start());
        }
        local
    }

    /// The field `member` of the crate struct `definition` that a use at
    /// `member_span` names: `None` when the struct declares no field of the
    /// name rawr holds. A program that names a field the struct's crate
    /// keeps private gets rustc's E0616, from the shape's visibility. A
    /// body of the crate's own run from source may name it, as rustc
    /// compiled it, and its place is the one a public field's is: the
    /// runner reaches it at the offset rustc recorded for the instance
    /// (D1193.1, D1197.3). A field the shape withholds, which names no
    /// type, is refused where it is, by name.
    #[cfg(feature = "rust-import")]
    pub(super) fn imported_field<'d>(
        &self,
        definition: &'d rawr_runtime::host::type_def::Definition,
        member: &str,
        member_span: Span,
    ) -> Result<Option<&'d rawr_runtime::host::type_def::Field>, Error> {
        let rawr_runtime::host::type_def::Shape::Struct { fields, places, .. } = definition.shape()
        else {
            return Ok(None);
        };
        let field = fields.iter().find(|field| field.name() == member);
        let withheld = field.is_none() && places.withheld.iter().any(|name| *name == member);
        let private = field.is_some_and(|field| !field.public()) || withheld;
        if private {
            let path = definition.path();
            if self.models.crate_source() && !withheld {
                return Ok(field);
            }
            if self.models.crate_source() {
                return Err(Error::native_private_field(
                    path.as_str(),
                    member,
                    member_span,
                ));
            }
            let owner = path.as_str().rsplit("::").next().unwrap_or(path.as_str());
            return Err(Error::private_field_read(owner, member, member_span));
        }
        Ok(field)
    }

    /// Whether the source being lowered may name `field` of a crate struct
    /// (D1193.1): a public one, or any where the source is the crate's own
    /// run from source. A probe finds only such a field, as rustc's
    /// autoderef passes a field it may not name.
    #[cfg(feature = "rust-import")]
    pub(super) fn names_field(&self, field: &rawr_runtime::host::type_def::Field) -> bool {
        field.public() || self.models.crate_source()
    }

    /// Whether the source being lowered may name `field`: with no crate
    /// source, only a public one.
    #[cfg(not(feature = "rust-import"))]
    pub(super) const fn names_field(&self, field: &rawr_runtime::host::type_def::Field) -> bool {
        field.public()
    }

    /// `value.field` of an imported struct: a read, or, before `=`, the
    /// field's store (`store_imported_field`).
    #[cfg(feature = "rust-import")]
    pub(super) fn parse_imported_field(
        &mut self,
        receiver: ParsedExpr,
        definition: rawr_runtime::host::type_def::Definition,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        // A program names only what the struct's crate opens to it.
        self.imported_field(&definition, &member, member_span)?;
        // `a.b = v` or `a.b.c = v`: the fields after this one up to a plain
        // `=`, each a field of the one before. `a.b += v` and its kin store
        // the operator's value, `a.b = a.b + v` as Rust's `Copy` fields do.
        let mut ahead = self.input.clone();
        let mut after = Vec::new();
        let mut operator = None;
        let stored = loop {
            match ahead.next() {
                Some((Token::Equals, _)) => break true,
                Some((token, _)) if after.is_empty() && compound_operator(&token).is_some() => {
                    operator = compound_operator(&token);
                    break true;
                }
                Some((Token::Period, _)) => match ahead.next() {
                    Some((Token::Identifier(name), position)) => {
                        let name = ImmutableString::from(name.as_str());
                        let at = Span::new(position, text_end(position, &name));
                        after.push((name, at));
                    }
                    _ => break false,
                },
                _ => break false,
            }
        };
        if !stored || self.split_angle.is_some() {
            return self.read_imported_field(receiver, definition, member, member_span);
        }
        for _ in 0..after.len() * 2 + 1 {
            self.next();
        }
        let mut fields = vec![(member.clone(), member_span)];
        fields.extend(after);
        // Rust evaluates the right side before evaluating the assigned
        // place, including before reading any intermediate Copy field.
        let mut value = self.parse_expr()?;
        let temporary = self.temporary("assigned");
        let mut source = origin::Fragment::plain(format!("let {temporary} = "));
        source.push(value.rendered_source());
        source.push_text("; ");
        value.prelude = origin::Fragment::default();
        value.source = origin::Fragment::plain(temporary);
        if let Some(operator) = operator {
            let current = self.read_imported_field(
                receiver.clone(),
                definition.clone(),
                member,
                member_span,
            )?;
            value = self.compound_assignment(operator, current, value)?;
        }
        let mut stored = self.store_imported_field(receiver, definition, &fields, false, value)?;
        source.push(stored.rendered_source());
        stored.source = source.surrounded("{ ", " }");
        stored.prelude = origin::Fragment::default();
        Ok(stored)
    }

    /// `place.a.b = value` of an imported struct's fields `a`, `b`: the
    /// value set in place, through the place's handle or a value native
    /// code lends `&mut` (a widget's `tree.size = Size::new(..)`), as
    /// a `&mut self` method changes it. Rust sets a field below another
    /// where it is: Rawr reads each field on the way, a `Copy` value,
    /// sets the next one in it and sets it back, as a script place is
    /// changed (`nested_parts`). The `=` is read.
    #[cfg(feature = "rust-import")]
    pub(super) fn store_imported_field(
        &mut self,
        receiver: ParsedExpr,
        definition: rawr_runtime::host::type_def::Definition,
        fields: &[(ImmutableString, Span)],
        below: bool,
        mut assigned: ParsedExpr,
    ) -> Result<ParsedExpr, Error> {
        let (member, member_span) = fields[0].clone();
        let start = receiver.span.start();
        // The place must be mutable, as Rust's assignment needs.
        let resolved = self.inference.resolve(&receiver.ty);
        match &resolved {
            // A field read on the way is this store's own local.
            _ if below => {}
            Ty::Reference { mutable: true, .. } => {}
            Ty::Reference { mutable: false, .. } => {
                let holder = match &receiver.lvalue {
                    Some(Lvalue::Binding { binding, .. }) => Some(binding.as_str()),
                    _ => None,
                };
                return Err(self.shared_assignment(holder, span(start, assigned.span.end())));
            }
            _ => {
                let root = match &receiver.lvalue {
                    Some(lvalue) => Some(lvalue.binding().clone()),
                    None => variable_name(receiver.source.as_str()),
                };
                let Some(root) = root else {
                    return Err(self.unsupported("assignment target"));
                };
                match self.mutation_binding(root.as_str()) {
                    Some(binding) if binding.mutable => {}
                    Some(binding) => {
                        return Err(match &binding.kind {
                            BindingKind::Receiver { .. } => self.receiver_assignment(
                                &binding.ty,
                                span(receiver.span.start(), member_span.end()),
                            ),
                            BindingKind::Local | BindingKind::Invocation => {
                                let place = self
                                    .written(span(receiver.span.start(), member_span.end()))
                                    .unwrap_or_else(|| root.to_string());
                                Error::assign_immutable(&place, &root, member_span)
                            }
                        });
                    }
                    None => return Err(self.unsupported("assignment through an unknown binding")),
                }
                self.mutable_use(&receiver, member_span);
            }
        }
        // A place a crate method lends `&mut`, as `buffer.get_mut(0).0 = v`
        // (#1318): its value is read out of the method's place, changed,
        // and set back into it, so the crate's own value changes.
        if let Some(Lvalue::Nested(nested)) = &receiver.lvalue
            && nested
                .steps
                .iter()
                .any(|step| matches!(step, PlaceStep::Cell { native: true, .. }))
        {
            let (read, place, store) = self.nested_parts(nested)?;
            let target = nested.ty.clone();
            let local = self.operator_expr(place, target, receiver.span);
            let stored = self.store_imported_field(local, definition, fields, true, assigned)?;
            let operation = stored.span;
            let mut source = read;
            source.push(stored.rendered_source());
            source.push_text("; ");
            source.push(store);
            return Ok(self.operator_expr(source.surrounded("{ ", " }"), Ty::Unit, operation));
        }
        let path: ImmutableString = definition.path().into();
        let Some(field) = self.imported_field(&definition, &member, member_span)? else {
            return Err(Error::UnknownMember {
                owner: path,
                member,
                reference: member_span,
            });
        };
        let Some(selector) = field.imported_identity().cloned() else {
            unreachable!("a crate struct's field has the bridge's selector")
        };
        // The receiver once, in a local the reads and stores share.
        let place = self.temporary("place");
        let mut prelude = origin::Fragment::plain(format!("let {place} = "));
        prelude.push(receiver.rendered_source());
        prelude.push_text("; ");
        let local = self.operator_expr(
            origin::Fragment::plain(place.clone()),
            receiver.ty.clone(),
            receiver.span,
        );
        let value = if fields.len() == 1 {
            // The field's type at the receiver's instance, as a read takes it.
            let read = self.operator_expr(
                origin::Fragment::plain(place.clone()),
                receiver.ty.clone(),
                receiver.span,
            );
            let ty = self.imported_field_type(&read, &definition, field.ty(), &path)?;
            self.coerce_expr(&ty, &mut assigned)?;
            self.consume_imported_value(&assigned, &path, assigned.span)?;
            self.move_local(&mut assigned)?;
            assigned
        } else {
            let inner_ty = self.imported_field_type(&local, &definition, field.ty(), &path)?;
            let inner_ty = self.inference.resolve(&inner_ty);
            let Ty::Host { proof, .. } = &inner_ty else {
                return Err(
                    self.unsupported("assigning a field of a field that isn't a crate's struct")
                );
            };
            let inner = proof.definition.clone();
            if !self.type_provides(&inner_ty, capability::Kind::Copy) {
                // `theme.colors.accent = error`: the field below is lent
                // `&mut` for the store, which changes it where it is, as
                // rustc's place `theme.colors.accent` is (#1893). A private
                // field of a generic struct is lent where it is at any
                // instance, at the offset rustc recorded, as iced_core's
                // `Shell::write_clipboard` assigns `self.clipboard.write`
                // (D1193.1, D1197.3).
                if !definition.parameters().is_empty() && field.public() {
                    return Err(self.unsupported(
                        "assigning a field of a field that isn't `Copy`, of a generic struct",
                    ));
                }
                let lend = ImportedOperation {
                    kind: rawr_runtime::host::structural::Kind::LendMut,
                    operands: vec![(local.ty.clone(), local.span, true)].into_boxed_slice(),
                    output: inner_ty.clone(),
                    receiver: Some(rawr_runtime::receiver::Mode::Mutable),
                };
                let helper = self.push_imported_op(
                    &path,
                    &selector,
                    Some(lend),
                    span(start, member_span.end()),
                )?;
                let lent = self.temporary("lent");
                prelude.push_text(format!("let {lent} = "));
                prelude.push(origin::Fragment::call(&helper, [local.source]));
                prelude.push_text("; ");
                let lent = self.operator_expr(origin::Fragment::plain(lent), inner_ty, member_span);
                let changed =
                    self.store_imported_field(lent, inner, &fields[1..], true, assigned)?;
                let operation = span(start, changed.span.end());
                prelude.push(changed.rendered_source());
                return Ok(self.operator_expr(prelude.surrounded("{ ", " }"), Ty::Unit, operation));
            }
            // The field below, a copy: read, changed in it, and set back.
            let read = self.read_imported_field(
                local.clone(),
                definition.clone(),
                member.clone(),
                member_span,
            )?;
            let below = self.temporary("field");
            prelude.push_text(format!("let {below} = "));
            prelude.push(read.rendered_source());
            prelude.push_text("; ");
            let below_local = self.operator_expr(
                origin::Fragment::plain(below.clone()),
                inner_ty.clone(),
                member_span,
            );
            let changed =
                self.store_imported_field(below_local, inner, &fields[1..], true, assigned)?;
            prelude.push(changed.rendered_source());
            prelude.push_text("; ");
            self.operator_expr(origin::Fragment::plain(below), inner_ty, member_span)
        };
        let end = value.span.end();
        let operation = span(start, end);
        let imported = ImportedOperation {
            kind: rawr_runtime::host::structural::Kind::Store,
            operands: vec![
                (local.ty.clone(), local.span, true),
                (value.ty.clone(), value.span, false),
            ]
            .into_boxed_slice(),
            output: Ty::Unit,
            receiver: Some(rawr_runtime::receiver::Mode::Mutable),
        };
        let helper = self.push_imported_op(&path, &selector, Some(imported), operation)?;
        prelude.push(origin::Fragment::call(
            &helper,
            [local.source, value.rendered_source()],
        ));
        Ok(self.operator_expr(prelude.surrounded("{ ", " }"), Ty::Unit, operation))
    }

    /// The store of a place's step through a crate struct's field: the
    /// value `stored` names set as the field of the receiver `place` names,
    /// and the receiver after it, which the step before sets back, as a
    /// borrow guard's place is.
    #[cfg(feature = "rust-import")]
    pub(super) fn field_store(
        &mut self,
        field: &lvalue::FieldStore,
        place: &str,
        stored: &str,
    ) -> Result<origin::Fragment, Error> {
        let local = self.operator_expr(
            origin::Fragment::plain(place),
            field.receiver.clone(),
            field.receiver_span,
        );
        let value = self.operator_expr(
            origin::Fragment::plain(stored),
            field.ty.clone(),
            field.member_span,
        );
        let store = self.store_imported_field(
            local,
            field.definition.clone(),
            &[(field.member.clone(), field.member_span)],
            true,
            value,
        )?;
        let mut store = store.rendered_source();
        store.push_text(format!("; {place}"));
        Ok(store.surrounded("{ ", " }"))
    }

    /// The type of a field declared `field_type` of an imported struct
    /// `definition`, read from `receiver`, at the receiver's instance.
    #[cfg(feature = "rust-import")]
    pub(super) fn imported_field_type(
        &mut self,
        receiver: &ParsedExpr,
        definition: &rawr_runtime::host::type_def::Definition,
        field_type: &rawr_runtime::host::type_ref::Type,
        path: &str,
    ) -> Result<Ty, Error> {
        let resolved = self.inference.resolve(&receiver.ty);
        let held = without_references(&resolved);
        let selected_owner = match held {
            Ty::Host { proof, .. } => proof.owner.clone(),
            _ => None,
        }
        .or_else(|| self.models.host.type_owner(path).cloned());
        let mut parameters = definition
            .parameters()
            .iter()
            .zip(match held {
                Ty::Host { arguments, .. } => arguments.iter(),
                _ => [].iter(),
            })
            .map(|(name, argument)| (name.clone(), argument.clone()))
            .collect();
        self.instantiate_host_type(
            field_type,
            &mut parameters,
            path,
            receiver.span,
            selected_owner.as_ref(),
            Some(definition),
        )
    }

    /// Whether the next tokens call a crate type's method that runs from
    /// source and takes `&mut self`, as `.member(..)` or
    /// `.member::<..>(..)`: the function over its owner a piece declares
    /// (D1187.3), whose first parameter is a `&mut` of the owner. The
    /// verdict keys the call by where its member starts, or by where its
    /// arguments end when the build's facade names the method.
    #[cfg(feature = "rust-import")]
    pub(super) fn sourced_mutable_member_follows(&self) -> bool {
        self.sourced_member_follows(true)
    }

    /// Whether the next tokens call a crate type's method that runs from
    /// source and takes `&self` (`mutable` false) or `&mut self`, as
    /// [`Self::sourced_mutable_member_follows`] finds it: the receiver is
    /// the place lent, never a read of it, as rustc's autoref borrows it.
    #[cfg(feature = "rust-import")]
    pub(super) fn sourced_member_follows(&self, mutable: bool) -> bool {
        let mut ahead = self.input.clone();
        let (Some((Token::Period, _)), Some((Token::Identifier(_), at))) =
            (ahead.next(), ahead.next())
        else {
            return false;
        };
        let mut ahead = ahead.peekable();
        if matches!(ahead.peek(), Some((Token::DoubleColon, _))) {
            ahead.next();
            if !matches!(ahead.next(), Some((Token::LessThan, _))) {
                return false;
            }
            let mut depth = 1usize;
            while depth > 0 {
                match ahead.next() {
                    Some((Token::LessThan, _)) => depth += 1,
                    Some((Token::GreaterThan, _)) => depth -= 1,
                    Some((Token::RightShift, _)) => depth = depth.saturating_sub(2),
                    Some(_) => {}
                    None => return false,
                }
            }
        }
        let end = match ahead.next() {
            Some((Token::Unit, end)) => end,
            Some((Token::LeftParen, _)) => {
                let mut depth = 1usize;
                loop {
                    match ahead.next() {
                        Some((Token::LeftParen, _)) => depth += 1,
                        Some((Token::RightParen, end)) if depth == 1 => break end,
                        Some((Token::RightParen, _)) => depth -= 1,
                        Some(_) => {}
                        None => return false,
                    }
                }
            }
            _ => return false,
        };
        [at, end]
            .into_iter()
            .filter_map(|position| self.sourced_member(position))
            .any(|function| {
                matches!(
                    function
                        .definition
                        .parameters
                        .first()
                        .map(|input| &input.ty),
                    Some(resolved::Type::Reference { mutable: lent, .. }) if *lent == mutable
                )
            })
    }

    /// Whether the private field `field` of type `ty`, which a body of its
    /// crate's own run from source reaches through `receiver`, is lent as
    /// the native place it is (`Some`, mutably or not) rather than read:
    /// a `Vec` that the next tokens call a method of or index, as sift_up's
    /// `self.data.swap(i, parent)` and `self.data[i] >= self.data[parent]`
    /// do. It is lent mutably where the method takes `&mut self` or the
    /// index is assigned to, as rustc's autoref and `IndexMut` borrow it
    /// (#2807).
    #[cfg(feature = "rust-import")]
    fn placed_private_field(
        &self,
        field: &rawr_runtime::host::type_def::Field,
        receiver: &ParsedExpr,
        ty: &Ty,
    ) -> Option<bool> {
        if !self.models.crate_source()
            || field.public()
            || !matches!(
                self.inference.resolve(ty),
                Ty::Array {
                    kind: sequence::Kind::Vec,
                    ..
                }
            )
            || !receiver.prelude.is_empty()
            || variable_name(receiver.source.as_str()).is_none()
            || self.frames.is_empty()
        {
            return None;
        }
        let mut ahead = self.input.clone();
        match ahead.next() {
            Some((Token::Period, _)) => {
                let Some((Token::Identifier(member), _)) = ahead.next() else {
                    return None;
                };
                if !matches!(ahead.next(), Some((Token::LeftParen | Token::Unit, _))) {
                    return None;
                }
                Some(
                    self.member_receiver(ty, member.as_str())
                        == Some(rawr_runtime::receiver::Mode::Mutable),
                )
            }
            Some((Token::LeftBracket, _)) => {
                let mut depth = 1_usize;
                while depth > 0 {
                    match ahead.next()? {
                        (Token::LeftBracket, _) => depth += 1,
                        (Token::RightBracket, _) => depth -= 1,
                        _ => {}
                    }
                }
                Some(matches!(
                    ahead.next(),
                    Some((token, _)) if token == Token::Equals || compound_operator(&token).is_some()
                ))
            }
            _ => None,
        }
    }

    /// The referent of the private reference field `field` of type `ty`,
    /// which a body of its crate's own run from source reaches through
    /// `receiver`, as the receiver of the method the next tokens call:
    /// whether it is lent mutably, where the reference is `&mut` and the
    /// method takes `&mut self`, and the referent's type. `bus.push(m)`
    /// of iced_core's `Shell<'a, Message>::bus: &'a mut Bus<Message>`
    /// lends the `Bus` where it is (D1193.4, #2812).
    #[cfg(feature = "rust-import")]
    fn lent_private_referent(
        &self,
        field: &rawr_runtime::host::type_def::Field,
        receiver: &ParsedExpr,
        ty: &Ty,
    ) -> Option<(bool, Ty)> {
        let Ty::Reference { mutable, target } = self.inference.resolve(ty) else {
            return None;
        };
        let target = self.inference.resolve(&target);
        if !self.models.crate_source()
            || field.public()
            || !matches!(target, Ty::Host { .. })
            || !receiver.prelude.is_empty()
            || variable_name(receiver.source.as_str()).is_none()
            || self.frames.is_empty()
        {
            return None;
        }
        let mut ahead = self.input.clone();
        let (Some((Token::Period, _)), Some((Token::Identifier(member), _))) =
            (ahead.next(), ahead.next())
        else {
            return None;
        };
        if !matches!(
            ahead.next(),
            Some((Token::LeftParen | Token::Unit | Token::DoubleColon, _))
        ) {
            return None;
        }
        let mode = self.member_receiver(&target, member.as_str())?;
        Some((
            mutable && mode == rawr_runtime::receiver::Mode::Mutable,
            target,
        ))
    }

    /// Whether the private `Option` field `field` of type `ty`, of a crate
    /// value, which a body of its crate's own run from source reaches
    /// through `receiver`, is borrowed where it is, and mutably: the whole
    /// operand of a `&` or a `&mut`, or the receiver of `as_ref`,
    /// `as_mut`, `is_some` or `is_none`, as iced_core's `Input::update`
    /// takes `self.secure.as_ref()` of a `secure: Option<R::Editor>`. Its
    /// payload is lent where the field holds it, as rustc's `Option<&T>`
    /// of the place (D1197.4), never a copy.
    #[cfg(feature = "rust-import")]
    fn lent_private_payload(
        &mut self,
        field: &rawr_runtime::host::type_def::Field,
        receiver: &ParsedExpr,
        ty: &Ty,
        operation: Span,
    ) -> Result<Option<bool>, Error> {
        let Ty::Option(payload) = self.inference.resolve(ty) else {
            return Ok(None);
        };
        if !self.models.crate_source()
            || field.public()
            || !matches!(self.inference.resolve(&payload), Ty::Host { .. })
            || !receiver.prelude.is_empty()
            || variable_name(receiver.source.as_str()).is_none()
            || self.frames.is_empty()
        {
            return Ok(None);
        }
        if self.lent_mut_field == Some(receiver.span.start()) {
            // What the lend gives is `Some` of the payload's loan, which a
            // match reads. A write of the whole `Option` through the `&mut`
            // would change that value and never the field (D1193.1).
            if matches!(self.peek(), Token::LeftBrace) {
                return Ok(Some(true));
            }
            return Err(Error::UnsupportedNominalSyntax {
                construct: rawr_resolve::Unsupported::said(
                    "a `&mut` borrow of a crate value's private `Option` field: not supported in \
                     Rawr yet",
                ),
                source: operation,
            });
        }
        if self.lent_field == Some(receiver.span.start()) {
            return Ok(Some(false));
        }
        let mut ahead = self.input.clone();
        let (
            Some((Token::Period, _)),
            Some((Token::Identifier(member), _)),
            Some((Token::Unit, _)),
        ) = (ahead.next(), ahead.next(), ahead.next())
        else {
            return Ok(None);
        };
        Ok(match member.as_str() {
            "as_ref" | "is_some" | "is_none" => Some(false),
            "as_mut" => Some(true),
            _ => None,
        })
    }

    /// Whether the field of type `ty` read from `receiver` is borrowed
    /// where it is read, as rustc borrows it: the whole operand of a `&`,
    /// the receiver of a method that takes it `&self`, its own or its
    /// `Deref` target's, the place a `Copy` field of it is copied out of
    /// (`copied_below`), or what is indexed, which `Index::index` takes by
    /// reference (`&req.comparators[0]`).
    #[cfg(feature = "rust-import")]
    pub(super) fn borrows_field(&mut self, receiver: &ParsedExpr, ty: &Ty) -> bool {
        match self.peek() {
            Token::Period => {
                let mut ahead = self.input.clone();
                ahead.next();
                // A method that runs from source and takes `&self`, as a
                // from-source `Button::update` calls
                // `tree.state.downcast_ref::<State>()`: the field is lent
                // where it is, never read out of the struct (#2824).
                #[cfg(feature = "rust-import")]
                if self.sourced_member_follows(false) {
                    return true;
                }
                let (
                    Some((Token::Identifier(member), _)),
                    Some((Token::LeftParen | Token::Unit, _)),
                ) = (ahead.next(), ahead.next())
                else {
                    return self.copied_below(ty).is_some();
                };
                self.borrows_for_method(ty, member.as_str())
            }
            Token::LeftBracket => true,
            Token::LeftParen | Token::Unit => false,
            _ => self.lent_field == Some(receiver.span.start()),
        }
    }

    /// How the method the next tokens call on a crate value of type `ty`,
    /// as `.text()`, takes its receiver: `None` when they call none, or
    /// the method takes it by value or is no crate type's.
    #[cfg(feature = "rust-import")]
    fn field_method_receiver(&self, ty: &Ty) -> Option<rawr_runtime::receiver::Mode> {
        if !matches!(self.inference.resolve(ty), Ty::Host { .. }) {
            return None;
        }
        let mut ahead = self.input.clone();
        let (
            Some((Token::Period, _)),
            Some((Token::Identifier(member), _)),
            Some((Token::LeftParen | Token::Unit, _)),
        ) = (ahead.next(), ahead.next(), ahead.next())
        else {
            return None;
        };
        self.member_receiver(ty, member.as_str())
            .filter(|mode| *mode != rawr_runtime::receiver::Mode::Owned)
    }

    /// The `Copy` field of a crate struct of type `ty` the next tokens read,
    /// as `.error` of `theme.colors.error`, with its struct's definition:
    /// rustc copies it out of the place, and `theme.colors` stays whole
    /// (#1894).
    #[cfg(feature = "rust-import")]
    fn copied_below(
        &mut self,
        ty: &Ty,
    ) -> Option<(
        ImmutableString,
        Span,
        rawr_runtime::host::type_def::Definition,
    )> {
        let mut ahead = self.input.clone();
        let (Some((Token::Period, _)), Some((Token::Identifier(member), position))) =
            (ahead.next(), ahead.next())
        else {
            return None;
        };
        if matches!(ahead.peek(), Some((Token::LeftParen | Token::Unit, _))) {
            return None;
        }
        let Ty::Host { proof, .. } = self.inference.resolve(ty) else {
            return None;
        };
        let definition = proof.definition.clone();
        let rawr_runtime::host::type_def::Shape::Struct { fields, .. } = definition.shape() else {
            return None;
        };
        let field = fields
            .iter()
            .find(|field| field.name() == member.as_str())?;
        let held = self.operator_expr(origin::Fragment::default(), ty.clone(), Span::NONE);
        let path = definition.path();
        let below = self
            .imported_field_type(&held, &definition, field.ty(), &path)
            .ok()?;
        if !self.type_provides(&below, capability::Kind::Copy) {
            return None;
        }
        // `theme.colors.error.darken()` through `&mut self` changes the
        // field where it is, not a copy of it.
        if let (Some((Token::Period, _)), Some((Token::Identifier(method), _))) =
            (ahead.next(), ahead.next())
            && self.member_receiver(&below, method.as_str())
                == Some(rawr_runtime::receiver::Mode::Mutable)
        {
            return None;
        }
        let member = ImmutableString::from(member.as_str());
        let at = Span::new(position, text_end(position, &member));
        Some((member, at, definition))
    }

    #[cfg(feature = "rust-import")]
    pub(super) fn read_imported_field(
        &mut self,
        mut receiver: ParsedExpr,
        definition: rawr_runtime::host::type_def::Definition,
        member: ImmutableString,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        // `&mut self.children` in a `&mut self` method of a crate's type
        // run from its source: `self` is the receiver's place.
        if receiver.lvalue.is_none() {
            receiver.lvalue = self.mutable_receiver_place(&receiver);
        }
        let path: ImmutableString = definition.path().into();
        let structure = matches!(
            definition.shape(),
            rawr_runtime::host::type_def::Shape::Struct { .. }
        );
        let Some(field) = self.imported_field(&definition, &member, member_span)? else {
            let error = Error::UnknownMember {
                owner: path,
                member,
                reference: member_span,
            };
            if !structure {
                return Err(error);
            }
            return Err(self.native_miss(definition.identity().imported().is_some(), error));
        };
        let Some(selector) = field.imported_identity() else {
            unreachable!("a crate struct's field has the bridge's selector")
        };
        let field_type = field.ty().clone();
        // A value native code lends, as `&mut widget::Tree`, is read through
        // its reference, and its facade is the one that declares its type.
        let resolved = self.inference.resolve(&receiver.ty);
        let held = without_references(&resolved);
        let selected_owner = match held {
            Ty::Host { proof, .. } => proof.owner.clone(),
            _ => None,
        }
        .or_else(|| self.models.host.type_owner(&path).cloned());
        let mut parameters = definition
            .parameters()
            .iter()
            .zip(match held {
                Ty::Host { arguments, .. } => arguments.iter(),
                _ => [].iter(),
            })
            .map(|(name, argument)| (name.clone(), argument.clone()))
            .collect();
        let ty = self.instantiate_host_type(
            &field_type,
            &mut parameters,
            &path,
            member_span,
            selected_owner.as_ref(),
            Some(&definition),
        )?;
        let operation = span(receiver.span.start(), member_span.end());
        // `self.data.swap(i, parent)` in a body of the crate's own run from
        // source, where `data` is a private `Vec` of a value native code
        // holds: the field lent as the native place it is, at the offset
        // rustc recorded, so its methods and its indexing run in compiled
        // std where it is, and no read of it copies it (D1197, #2807).
        // So is the referent of a private reference field a method's
        // receiver, as `Shell::publish`'s `self.bus.push(message)` of a
        // `bus: &'a mut Bus<Message>`, at any instance: it is reborrowed
        // where it is, as rustc's `(*(*self).bus)` (D1193.4, #2812).
        let payload = self.lent_private_payload(field, &receiver, &ty, operation)?;
        let placed = self
            .placed_private_field(field, &receiver, &ty)
            .or(payload)
            .map(|mutable| (mutable, ty.clone()))
            .or_else(|| self.lent_private_referent(field, &receiver, &ty));
        if let Some((mutable, ty)) = placed {
            let (kind, mode) = if mutable {
                (
                    rawr_runtime::host::structural::Kind::LendMut,
                    rawr_runtime::receiver::Mode::Mutable,
                )
            } else {
                (
                    rawr_runtime::host::structural::Kind::Borrow { field: 0 },
                    rawr_runtime::receiver::Mode::Shared,
                )
            };
            let lend = ImportedOperation {
                kind,
                operands: vec![(receiver.ty.clone(), receiver.span, true)].into_boxed_slice(),
                output: ty.clone(),
                receiver: Some(mode),
            };
            let helper = self.push_imported_op(&path, selector, Some(lend), operation)?;
            let lent = ParsedExpr {
                prelude: receiver.prelude,
                source: origin::Fragment::call(&helper, [receiver.source]),
                ty,
                span: operation,
                lvalue: None,
                outcome: rawr_runtime::host::usage::Outcome::Conservative,
                evaluation: rawr_runtime::host::usage::Evaluation::Required,
            };
            let lent = self.scoped_call(lent, true, &[])?;
            if mutable {
                self.mutably_lent_fields
                    .insert(lent.source.as_str().to_owned());
            }
            return Ok(lent);
        }
        // A Copy field, or one Rawr holds as its own value (a `String`), is
        // read where it is and leaves the struct whole, as Rust reads
        // `font.family`; a by-value use moves only the field (`move_local`).
        // Any other field takes the struct.
        let shared = self.type_provides(&ty, capability::Kind::Copy) || self.plain_value(&ty);
        // `&shot.rgba`, and `shot.rgba.len()` through a `&self` method: the
        // field lent where it is, for the statement, or for the rest of the
        // block of a `let`, as Rust borrows it, and the struct stays whole
        // (D683.1). A crate value field is lent by its own type; a `Vec` or
        // a box of one is still read by the reader.
        if !shared
            && matches!(self.inference.resolve(&ty), Ty::Host { .. })
            && definition.parameters().is_empty()
            && receiver.prelude.is_empty()
            && variable_name(receiver.source.as_str()).is_some()
            && !self.frames.is_empty()
            && self.borrows_field(&receiver, &ty)
        {
            let lend = ImportedOperation {
                kind: rawr_runtime::host::structural::Kind::Borrow { field: 0 },
                operands: vec![(receiver.ty.clone(), receiver.span, true)].into_boxed_slice(),
                output: ty.clone(),
                receiver: Some(rawr_runtime::receiver::Mode::Shared),
            };
            let helper = self.push_imported_op(&path, selector, Some(lend), operation)?;
            let lent = ParsedExpr {
                prelude: receiver.prelude,
                source: origin::Fragment::call(&helper, [receiver.source]),
                ty,
                span: operation,
                lvalue: None,
                outcome: rawr_runtime::host::usage::Outcome::Conservative,
                evaluation: rawr_runtime::host::usage::Evaluation::Required,
            };
            // `theme.colors.error`: the `Copy` field below is copied out of
            // the lent field in a block the lend ends with, as rustc's
            // borrow of the place ends with the copy (#1893, #1894).
            if let Some((below, below_span, inner)) = self.copied_below(&lent.ty) {
                self.next();
                self.next();
                let place = self.temporary("lent");
                let local = self.operator_expr(
                    origin::Fragment::plain(place.clone()),
                    lent.ty.clone(),
                    operation,
                );
                let read = self.read_imported_field(local, inner, below, below_span)?;
                let mut source = origin::Fragment::plain(format!("{{ let {place} = "));
                source.push(lent.source);
                source.push_text("; ");
                source.push(read.rendered_source());
                source.push_text(" }");
                return Ok(self.operator_expr(
                    source,
                    read.ty,
                    span(receiver.span.start(), below_span.end()),
                ));
            }
            return self.scoped_call(lent, true, &[]);
        }
        // `&mut tree.children` of a `Vec` of crate values, as iced's
        // `layout.iter_mut(&mut tree.children)` takes: the field lent
        // mutably where it is, for the statement or for the rest of the
        // block of a `let`, as rustc borrows the place, and the struct
        // stays whole. So is `&tree.children` of elements that aren't
        // `Clone`, as `layout.iter(&tree.children)` takes, which no copy
        // of the field could be.
        //
        // So is a crate value field whose method the next tokens call from
        // source through `&mut self`, as a from-source `Button::update`
        // calls `tree.state.downcast_mut::<State>()` of iced_core's
        // `State`: the function over the owner a piece declares changes
        // the field where it is, as rustc's autoref of the place does
        // (#2747).
        let member_mut = matches!(self.inference.resolve(&ty), Ty::Host { .. })
            && self.sourced_mutable_member_follows();
        let lent_mut = self.lent_mut_field == Some(receiver.span.start()) || member_mut;
        let elements = match self.inference.resolve(&ty) {
            Ty::Array { element, .. } => Some(self.inference.resolve(&element)),
            _ => None,
        };
        let lent = member_mut
            || elements.as_ref().is_some_and(|element| {
                matches!(element, Ty::Host { .. })
                    && (lent_mut
                        || self.lent_field == Some(receiver.span.start())
                            && !self.type_provides(element, capability::Kind::Clone))
            });
        if !shared
            && lent
            && definition.parameters().is_empty()
            && receiver.prelude.is_empty()
            && variable_name(receiver.source.as_str()).is_some()
            && !self.frames.is_empty()
        {
            let (kind, mode) = if lent_mut {
                (
                    rawr_runtime::host::structural::Kind::LendMut,
                    rawr_runtime::receiver::Mode::Mutable,
                )
            } else {
                (
                    rawr_runtime::host::structural::Kind::Borrow { field: 0 },
                    rawr_runtime::receiver::Mode::Shared,
                )
            };
            let lend = ImportedOperation {
                kind,
                operands: vec![(receiver.ty.clone(), receiver.span, true)].into_boxed_slice(),
                output: ty.clone(),
                receiver: Some(mode),
            };
            let helper = self.push_imported_op(&path, selector, Some(lend), operation)?;
            let lent = ParsedExpr {
                prelude: receiver.prelude,
                source: origin::Fragment::call(&helper, [receiver.source]),
                ty,
                span: operation,
                lvalue: None,
                outcome: rawr_runtime::host::usage::Outcome::Conservative,
                evaluation: rawr_runtime::host::usage::Evaluation::Required,
            };
            let lent = self.scoped_call(lent, true, &[])?;
            self.mutably_lent_fields
                .insert(lent.source.as_str().to_owned());
            return Ok(lent);
        }
        // `&mut shell.bus` or `&shell.bus` of a private field of a generic
        // struct native code holds, as a binding of iced_core's
        // `Shell<'_, M>::bus` borrows it: the field's place, at the offset
        // rustc recorded, lent where it is at any instance (D1193.1,
        // D1197.3, #2812).
        // So is one whose method the next tokens call through `&self` or
        // `&mut self`, as iced_core's `Input::update` reads
        // `self.editor.cursor()` of an `editor: R::Editor` (D1197.3).
        let method = self.field_method_receiver(&ty);
        let borrowed = self.lent_mut_field == Some(receiver.span.start())
            || self.lent_field == Some(receiver.span.start())
            || method.is_some();
        if !shared
            && borrowed
            && !field.public()
            && !definition.parameters().is_empty()
            && receiver.prelude.is_empty()
            && variable_name(receiver.source.as_str()).is_some()
            && !self.frames.is_empty()
        {
            let lent_mut = self.lent_mut_field == Some(receiver.span.start())
                || method == Some(rawr_runtime::receiver::Mode::Mutable);
            let (kind, mode) = if lent_mut {
                (
                    rawr_runtime::host::structural::Kind::LendMut,
                    rawr_runtime::receiver::Mode::Mutable,
                )
            } else {
                (
                    rawr_runtime::host::structural::Kind::Borrow { field: 0 },
                    rawr_runtime::receiver::Mode::Shared,
                )
            };
            let lend = ImportedOperation {
                kind,
                operands: vec![(receiver.ty.clone(), receiver.span, true)].into_boxed_slice(),
                output: ty.clone(),
                receiver: Some(mode),
            };
            let helper = self.push_imported_op(&path, selector, Some(lend), operation)?;
            let lent = ParsedExpr {
                prelude: receiver.prelude,
                source: origin::Fragment::call(&helper, [receiver.source]),
                ty,
                span: operation,
                lvalue: None,
                outcome: rawr_runtime::host::usage::Outcome::Conservative,
                evaluation: rawr_runtime::host::usage::Evaluation::Required,
            };
            let lent = self.scoped_call(lent, true, &[])?;
            if lent_mut {
                self.mutably_lent_fields
                    .insert(lent.source.as_str().to_owned());
            }
            return Ok(lent);
        }
        // `&mut held.messages` of a crate generic type's native instance,
        // as iced's `Instance` lends `&mut self.state`: the runner has no
        // contract that lends such a field as a place, so the next round
        // runs the type from source, with the calls that made the value
        // (D1120.2).
        if !shared
            && self.lent_mut_field == Some(receiver.span.start())
            && let Ty::Host { proof, arguments } = held
            && !arguments.is_empty()
        {
            let construct = rawr_resolve::Unsupported::said(
                "`&mut` of a value that is not a place is not supported",
            )
            .at_instance(super::ty::host_type_name(proof, &self.models))
            .made_by(self.producers_of(held));
            return Err(Error::UnsupportedNominalSyntax {
                construct,
                source: operation,
            });
        }
        // Any other field a `&` or a `&self` method borrows, as wgpu's
        // `capabilities.formats.iter()` borrows a `Vec<TextureFormat>`, is
        // read where it is too: the reader copies it out of the struct the
        // program still names, which stays whole (#1969).
        let borrowed = !shared && self.borrows_field(&receiver, &ty);
        if shared || borrowed {
            self.shared_field_reads.insert(operation);
            // `&theme.name` borrows the field where it is, as Rust's place
            // `theme.name` is, not a copy of it: a `fn name(&self) -> &str`
            // may return it (#1468).
            if receiver.lvalue.is_some() || self.flow().is_place(receiver.span) {
                self.flow().mark_place(operation);
            }
        } else if !self.moves_field_out(&receiver, &definition) {
            self.consume_imported_value(&receiver, &path, operation)?;
        }
        let imported = ImportedOperation {
            kind: rawr_runtime::host::structural::Kind::Field { copy: shared },
            operands: vec![(receiver.ty.clone(), receiver.span, true)].into_boxed_slice(),
            output: ty.clone(),
            receiver: Some(if shared {
                rawr_runtime::receiver::Mode::Shared
            } else {
                rawr_runtime::receiver::Mode::Owned
            }),
        };
        let helper = self.push_imported_op(&path, selector, Some(imported), operation)?;
        // `item.name.push('!')`: a field Rawr holds as its own value, of a
        // place, is a place a method changes, read out and stored back as
        // `item.name = name` (#1139). So is an element of one, as
        // `pixel.0[3] += 1` through a `&mut Pixel` (#1318), and the field
        // a `&mut` lends, as `fill(&mut pixel.0, 7)` writes (#1330).
        let lvalue = match &receiver.lvalue {
            Some(lvalue)
                if shared
                    && (!self.type_provides(&ty, capability::Kind::Copy)
                        && self.method_follows()
                        || matches!(self.peek(), Token::LeftBracket)
                        || self.lent_mut_field == Some(receiver.span.start())) =>
            {
                let place = self.temporary("place");
                let stored = self.temporary("stored");
                // The field's store is written, and its row asked for, only
                // where the statement changes the place: `line.text.chars()`
                // borrows it, as iced_core's `Input::update` reads the
                // `text` of an `editor::Line<'_>`, whose crate's build has
                // no store of it.
                let store = lvalue::Store::Field(Box::new(lvalue::FieldStore {
                    definition: definition.clone(),
                    member: member.clone(),
                    member_span,
                    receiver: receiver.ty.clone(),
                    receiver_span: receiver.span,
                    ty: ty.clone(),
                }));
                let step = PlaceStep::Accessor {
                    place: place.clone(),
                    stored,
                    read: origin::Fragment::call(&helper, [origin::Fragment::plain(place)])
                        .surrounded("{ ", " }"),
                    store,
                };
                match lvalue {
                    Lvalue::Binding { binding, .. } => {
                        Some(Lvalue::Nested(Box::new(lvalue::Nested {
                            binding: binding.clone(),
                            base: origin::Fragment::plain(binding.to_string()),
                            steps: vec![step],
                            ty: ty.clone(),
                        })))
                    }
                    Lvalue::Slice(_) => None,
                    lvalue => Some(nested_step(lvalue, step, ty.clone())),
                }
            }
            _ => None,
        };
        Ok(ParsedExpr {
            prelude: receiver.prelude,
            source: origin::Fragment::call(&helper, [receiver.source]),
            ty,
            span: operation,
            lvalue,
            outcome: rawr_runtime::host::usage::Outcome::Conservative,
            evaluation: rawr_runtime::host::usage::Evaluation::Required,
        }
        .retain_origin())
    }
}

/// Why a crate call can't take the program's function that builds its
/// message, as `Message::Changed` given to iced's `on_input`, here.
#[cfg(feature = "rust-import")]
pub(super) const UNSUPPORTED_MESSAGE_FUNCTION: &str =
    "passing the program's function that builds its message is not supported here in Rawr yet";

/// A path naming a free value and free functions, as a Rust `fn` item: the
/// value where it is not called, the functions where it is.
/// A facade path may name a macro and a value independently, as in Rust:
/// `column![..]` takes the macro and `column(..)` the function. A path in
/// one namespace keeps its items, so a wrong call syntax still reaches the
/// diagnostic that names the right one.
pub(super) fn macro_or_value(
    items: Vec<rawr_runtime::host::item::Definition>,
    bang: bool,
) -> Vec<rawr_runtime::host::item::Definition> {
    let is_macro = |item: &rawr_runtime::host::item::Definition| item.kind().is_macro();
    if items.iter().all(is_macro) || !items.iter().any(is_macro) {
        return items;
    }
    items
        .into_iter()
        .filter(|item| is_macro(item) == bang)
        .collect()
}

pub(super) fn value_or_call(
    items: Vec<rawr_runtime::host::item::Definition>,
    called: bool,
) -> Vec<rawr_runtime::host::item::Definition> {
    let value = |item: &rawr_runtime::host::item::Definition| {
        matches!(item.kind(), rawr_runtime::host::item::Kind::Value)
    };
    // A tuple variant's constructor, beside the reader a pattern uses.
    let items = if items
        .iter()
        .any(|item| item.kind() == rawr_runtime::host::item::Kind::AssociatedFunction)
    {
        items
            .into_iter()
            .filter(|item| item.kind() != rawr_runtime::host::item::Kind::Method)
            .collect()
    } else {
        items
    };
    if items.iter().all(value) || !items.iter().any(value) {
        return items;
    }
    items
        .into_iter()
        .filter(|item| value(item) != called)
        .collect()
}

/// A facade field may share its name with builder methods, as iced's
/// `style.border` and `style.border(..)`: the field where it is read, the
/// builders where it is called.
pub(super) fn field_or_builder(
    items: Vec<rawr_runtime::host::item::Definition>,
    field: bool,
) -> Vec<rawr_runtime::host::item::Definition> {
    let reader = |item: &rawr_runtime::host::item::Definition| {
        item.receiver() == Some(receiver::Mode::Shared) && item.signature().parameters().is_empty()
    };
    if items.iter().all(reader) || !items.iter().any(reader) {
        return items;
    }
    items
        .into_iter()
        .filter(|item| reader(item) == field)
        .collect()
}

/// Whether a library function's numeric `parameter` takes a `source`
/// number: an integer or a float, as Rust's literal settles.
pub(super) fn host_number_accepts(
    parameter: &rawr_runtime::host::type_ref::Type,
    source: &Ty,
) -> bool {
    use rawr_runtime::host::type_ref::{Builtin, Shape};
    match parameter.shape() {
        Shape::Builtin(Builtin::I64) => matches!(source, Ty::Int(_)),
        Shape::Builtin(Builtin::F64 | Builtin::F32) => matches!(source, Ty::Float(_)),
        _ => false,
    }
}

/// Whether `member` of the imported enum `definition` is one of its
/// variants. Any other member is an associated item, as torin's
/// `Size::fill()` is beside its variant `Size::Fill`. A linked enum's
/// variant, as std's `fmt::Alignment::Left`, is the facade's associated
/// value of its name instead.
#[cfg(feature = "rust-import")]
pub(super) fn names_variant(
    definition: &rawr_runtime::host::type_def::Definition,
    member: &str,
) -> bool {
    definition.identity().imported().is_some()
        && matches!(
            definition.shape(),
            rawr_runtime::host::type_def::Shape::Enum { variants, .. }
                if variants.iter().any(|variant| variant.name() == member)
        )
}

#[cfg(feature = "rust-import")]
pub(super) struct ImportedContext<'a> {
    pub(super) native: Option<&'a rawr_resolve::native::Capture>,
    pub(super) allocation: &'a mut dyn rawr_runtime::host::ImportAllocation,
    pub(super) failure: &'a mut Option<rawr_import_vocabulary::Error>,
    pub(super) source: rawr_runtime::program::source::Id,
    pub(super) uses: &'a mut Vec<ImportedUse>,
    pub(super) dependencies: &'a mut BTreeSet<rawr_runtime::host::facade::Dependency>,
    /// What the pass's lowering read outside the program (`kept::Read`),
    /// which a pass that keeps what it lowers keeps with it.
    pub(super) reads: &'a mut Vec<super::kept::Read>,
}

#[cfg(feature = "rust-import")]
impl ImportedContext<'_> {
    pub(super) fn allocation_failure(&mut self, error: rawr_import_vocabulary::Error) -> Error {
        self.failure.replace(error);
        Error::LoweringUnavailable {
            item: "<imported allocation>".into(),
            body: Span::NONE,
        }
    }

    pub(super) fn retain_checked(
        &mut self,
        items: Option<usize>,
        bytes: Option<usize>,
    ) -> Result<(), Error> {
        self.allocation
            .retain_checked(items, bytes)
            .map_err(|error| self.allocation_failure(rawr_resolve::imported_refusal(error)))
    }

    pub(super) fn entries<T>(&mut self, count: usize) -> Result<Vec<T>, Error> {
        self.retain_checked(Some(count), count.checked_mul(std::mem::size_of::<T>()))?;
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(count)
            .map_err(|_| self.allocation_failure(rawr_import_vocabulary::Error::Allocation))?;
        Ok(entries)
    }

    pub(super) fn for_source(
        &mut self,
        source: rawr_runtime::program::source::Id,
    ) -> ImportedContext<'_> {
        ImportedContext {
            native: self.native,
            allocation: self.allocation,
            failure: self.failure,
            source,
            uses: self.uses,
            dependencies: self.dependencies,
            reads: self.reads,
        }
    }
}

/// A facade pattern met below a script pattern: the hidden name its value
/// is bound to, the pattern, the value's type and the binding mode.
pub(super) type HostCheck = (ImmutableString, pattern::Syntax, Ty, Option<bool>);

/// Why a literal can't build an imported value whose public field rawr
/// can't hold yet: the field and its type, as the crate writes them.
#[cfg(feature = "rust-import")]
pub(super) fn unsupported_field(unsupported: &rawr_runtime::host::type_def::Unsupported) -> String {
    format!(
        "field `{}` has type `{}`, which rawr doesn't support yet",
        unsupported.field, unsupported.ty
    )
}
