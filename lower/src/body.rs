//! Function and method bodies: reading one, its output (an opaque `impl
//! Trait` revealed by the body), and the passes that settle it once read.

use super::*;

impl<'a> Parser<'a> {
    /// What the body found of instances, with each instance its calls
    /// looked up so far, which a demand read takes on its own as well
    /// (`demand::read_one`).
    fn take_instance_uses(&mut self) -> instance::Uses {
        #[cfg_attr(
            not(feature = "rust-import"),
            allow(unused_mut, reason = "only rust-import looks instances up")
        )]
        let mut uses = std::mem::take(&mut self.instance_uses);
        #[cfg(feature = "rust-import")]
        uses.looked.clone_from(&self.bound_instances);
        uses
    }

    pub(super) fn parse(&mut self) -> Result<Lowered, Error> {
        if self.peek_identifier().is_some_and(|name| {
            name.starts_with(SENTINEL)
                || name.starts_with(METHOD_SENTINEL)
                || name.starts_with(NOMINAL_MATCH_SENTINEL)
        }) {
            return Err(self.unsupported("compiler-private nominal intrinsic"));
        }

        // The script's statements are a body: its locals drop at its end,
        // after its final value, as `fn main`'s do.
        self.open_body_drops([])?;
        while !matches!(self.peek(), Token::EOF) {
            let result = match self.peek() {
                Token::Let => self.parse_binding(true),
                Token::Const => self.parse_binding(false),
                _ if self.static_ahead() => self.parse_block_statics(),
                _ if self.macro_definition_ahead() => self.parse_local_macro(),
                _ if self.macro_statement_ahead() => self.parse_macro_statement(),
                _ => self.parse_statement(),
            };

            result?;
        }
        if let Some((start, span)) = self.last_expression {
            let mut value = self.take_tail(start, span);
            self.move_out_value(&mut value)?;
            let start = self.write_output(value.rendered_source(), span);
            self.last_expression = Some((start, span));
        }
        self.close_body_drops()?;

        self.finish_uninitialized()?;

        self.check_borrows()?;
        self.check_known_panics()?;
        self.finish_conversions()?;
        self.finish_bounds()?;
        self.finish_witnesses()?;
        self.finish_local_types()?;
        let ops = self.finish_ops()?;
        let (mut source, locations) = std::mem::take(&mut self.output).finish();
        // As in a block, a script whose last statement ends with `;` has
        // the value `()`.
        if source.trim_end().ends_with(';') {
            source.push_str("\n()");
        }

        Ok(Lowered {
            source,
            locations,
            ops,
            patterns: std::mem::take(&mut self.patterns),
            closures: self.take_lifted(),
            declared: self.declared_locals(),
            hidden: self.hidden(),
            instances: self.take_instance_uses(),
        })
    }

    pub(super) fn parse_method_body(
        &mut self,
        definition: &method::Definition,
    ) -> Result<Lowered, Error> {
        self.method_body(definition)
    }

    pub(super) fn method_body(
        &mut self,
        definition: &method::Definition,
    ) -> Result<Lowered, Error> {
        self.check_method_signature(definition)?;
        // The value of an associated `const NAME: T = value;` is a tail.
        if definition.constant() {
            self.flow().constant();
            self.parse_statement()?;
            if !matches!(self.peek(), Token::EOF) {
                return Err(self.unsupported("tokens after an associated const"));
            }
            let expected = Ty::from_resolved(definition.output());
            self.coerce_tail(&expected, definition.body())?;
            self.finish_uninitialized()?;
            self.check_borrows()?;
            self.check_known_panics()?;
            self.finish_conversions()?;
            self.finish_bounds()?;
            self.finish_witnesses()?;
            self.finish_local_types()?;
            let ops = self.finish_ops()?;
            let (source, locations) = std::mem::take(&mut self.output).finish();
            return Ok(Lowered {
                source,
                locations,
                ops,
                patterns: std::mem::take(&mut self.patterns),
                closures: self.take_lifted(),
                declared: self.declared_locals(),
                hidden: self.hidden(),
                instances: self.take_instance_uses(),
            });
        }
        if definition.asynchronous() {
            if definition.receiver().is_some() && definition.builtin_owner().is_none() {
                let model = self.models.definition(definition.owner()).clone();
                let helper = self.push_op(Op::Validate {
                    definition: model.definition().clone(),
                });
                self.write_written(
                    format!("{helper}({}(self));", rawr_runtime::engine::KEYWORD_LEND),
                    definition.body(),
                );
            }
            let receiver = self
                .bindings
                .get("self")
                .filter(|binding| !matches!(binding.ty, Ty::Reference { .. }))
                .map(|binding| (binding.ty.clone(), binding.declaration));
            self.refuse_async_drops(
                receiver.into_iter().chain(
                    definition
                        .parameters()
                        .iter()
                        .map(|parameter| (Ty::from_resolved(&parameter.ty), parameter.name.span)),
                ),
            )?;
            self.destructure_parameters(definition.parameters(), definition.body())?;
            let output = Ty::from_resolved(definition.output());
            self.parse_async_body(&output, definition.body())?;
            if !matches!(self.peek(), Token::EOF) {
                return Err(self.unsupported("tokens after a method body"));
            }
            self.coerce_tail(&output, definition.body())?;
            self.finish_uninitialized()?;
            self.check_borrows()?;
            self.check_known_panics()?;
            self.finish_conversions()?;
            self.finish_bounds()?;
            self.finish_witnesses()?;
            self.finish_local_types()?;
            let ops = self.finish_ops()?;
            let (source, locations) = std::mem::take(&mut self.output).finish();
            return Ok(Lowered {
                source,
                locations,
                ops,
                patterns: std::mem::take(&mut self.patterns),
                closures: self.take_lifted(),
                declared: self.declared_locals(),
                hidden: self.hidden(),
                instances: self.take_instance_uses(),
            });
        }
        self.expect(Token::LeftBrace, "'{' to start a method body")?;

        if definition.receiver().is_some() && definition.builtin_owner().is_none() {
            let model = self.models.definition(definition.owner()).clone();
            let helper = self.push_op(Op::Validate {
                definition: model.definition().clone(),
            });
            self.write_written(format!("self.{helper}();"), definition.body());
        }
        let receiver = definition
            .receiver_span()
            .filter(|_| definition.receiver().is_some())
            .map(|span| (ImmutableString::from("self"), span));
        self.open_body_drops(
            receiver.into_iter().chain(
                definition
                    .parameters()
                    .iter()
                    .map(|parameter| (parameter.name.text.clone(), parameter.name.span)),
            ),
        )?;
        self.destructure_parameters(definition.parameters(), definition.body())?;
        self.open_formatter(definition.body());

        while !matches!(self.peek(), Token::RightBrace | Token::EOF) {
            self.tolerant(|parser| match parser.peek() {
                Token::Let => parser.parse_binding(true),
                // `const fn f()` is a nested `fn` item.
                Token::Const if matches!(parser.peek_second(), Token::Fn) => {
                    parser.next();
                    parser.skip_nested_fn()
                }
                Token::Const => parser.parse_binding(false),
                _ if parser.static_ahead() => parser.parse_block_statics(),
                Token::Fn => parser.skip_nested_fn(),
                Token::Use => parser.skip_nested_use(),
                _ if parser.macro_definition_ahead() => parser.parse_local_macro(),
                _ if parser.macro_statement_ahead() => parser.parse_macro_statement(),
                _ if parser.nested_item_ahead() => parser.skip_nested_item(),
                // The method's output reaches its tail, as a function's
                // does: each arm of a tail `match` coerces to it.
                _ => {
                    let expected = parser.tail_expected(Some(definition.output()));
                    parser.parse_tail_expecting(Some(&expected))
                }
            })?;
        }

        self.expect(Token::RightBrace, "'}' to close a method body")?;
        self.read_whole()?;
        if !matches!(self.peek(), Token::EOF) {
            return Err(self.unsupported("tokens after a method body"));
        }

        #[cfg(feature = "rust-import")]
        self.settle_collected_tail(Some(definition.output()));
        let expected = self.tail_expected(Some(definition.output()));
        self.coerce_tail(&expected, definition.body())?;
        #[cfg(feature = "rust-import")]
        self.settle_opaque(definition.output());
        self.close_body_drops()?;
        self.wrap_formatter(definition.body());

        self.finish_uninitialized()?;

        self.check_borrows()?;
        self.check_known_panics()?;
        self.finish_conversions()?;
        self.finish_bounds()?;
        self.finish_witnesses()?;
        self.finish_local_types()?;
        let ops = self.finish_ops()?;
        let (source, locations) = std::mem::take(&mut self.output).finish();

        Ok(Lowered {
            source,
            locations,
            ops,
            patterns: std::mem::take(&mut self.patterns),
            closures: self.take_lifted(),
            declared: self.declared_locals(),
            hidden: self.hidden(),
            instances: self.take_instance_uses(),
        })
    }

    /// The type a body's tail is checked against: its declared output, or
    /// the output being revealed.
    pub(super) fn tail_expected(&self, output: Option<&resolved::Type>) -> Ty {
        #[cfg(feature = "rust-import")]
        if let Some(revealing) = &self.revealing {
            return revealing.clone();
        }
        // Each opaque output of the function's own is its hidden type.
        if !self.hidden_outputs.is_empty()
            && let Some(output) = &self.return_ty
        {
            return output.clone();
        }
        output.map_or(Ty::Unit, Ty::from_resolved)
    }

    /// D604: the type parameters of `hidden`, the body's type for a return
    /// type's `impl Trait<..>`, that only the trait's defaults and the
    /// crate's impls decide, as `fn view(&self) -> impl Widget<Message>`
    /// leaves the `Renderer` of `Column<Element<Message, Theme, _>>`. The
    /// trait's written arguments and its defaults are the goal, and the one
    /// impl whose self type and arguments fit it fixes them, then each of
    /// its where-clause bounds the same way. Nothing else is selected:
    /// method lookup and other inference are as before.
    ///
    /// An `impl Trait` inside the output, as `Option<impl Widget<Message>>`,
    /// is fixed the same way at its place in the body's type, which
    /// `opaque_expected` built with the output's shape.
    #[cfg(feature = "rust-import")]
    pub(super) fn fix_opaque(
        &mut self,
        written: &resolved::Type,
        hidden: &Ty,
    ) -> Result<(), Error> {
        if written.opaque_trait().is_some() {
            return self.fix_opaque_in(written, hidden, &BTreeMap::new());
        }
        if !written.has_opaque() {
            return Ok(());
        }
        let hidden = self.inference.resolve(hidden);
        match (written, &hidden) {
            (resolved::Type::Tuple { members, .. }, Ty::Tuple(hidden)) => {
                for (member, hidden) in members.iter().zip(hidden.iter()) {
                    self.fix_opaque(member, hidden)?;
                }
            }
            (resolved::Type::Reference { target, .. }, Ty::Reference { target: hidden, .. }) => {
                self.fix_opaque(target, hidden)?;
            }
            (resolved::Type::Path(path), _) => {
                let inner = match &hidden {
                    Ty::Option(element)
                    | Ty::Array { element, .. }
                    | Ty::Boxed(element)
                    | Ty::Counted(_, element)
                    | Ty::Weak(_, element) => {
                        vec![&**element]
                    }
                    Ty::Result(ok, err) => vec![&**ok, &**err],
                    Ty::Host { arguments, .. } | Ty::Script(_, arguments) => {
                        arguments.iter().collect()
                    }
                    _ => Vec::new(),
                };
                let written = path.arguments.iter().filter_map(|argument| match argument {
                    resolved::Argument::Type(ty) => Some(ty),
                    resolved::Argument::Lifetime(_) => None,
                });
                for (written, hidden) in written.zip(inner) {
                    self.fix_opaque(written, hidden)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// While an opaque output is revealed, the written `impl Trait`'s
    /// arguments and defaults fix what the tail left open before the body's
    /// end falls back (`finish_structural_instances`), as rustc proves an
    /// opaque type's bounds before its fallback. The renderer of an image
    /// viewer's `Some(opaque(mouse_area(container(image))))` in an
    /// `Option<impl Widget<Message>>`, is then the default one, which fixes
    /// the image's `Handle` (#1213) before `impl Into<Handle>` would take
    /// the argument's type, so the revealed output names iced's handle. What
    /// stays open is `reveal`'s `fix_opaque` to report.
    #[cfg(feature = "rust-import")]
    pub(super) fn settle_opaque(&mut self, written: &resolved::Type) {
        if let Some(hidden) = self.revealing.clone() {
            let _ = self.fix_opaque(written, &hidden);
        }
    }

    /// While a body's calls are collected, before its tail meets the output
    /// the body is read with: a tail still to be inferred that a call of a
    /// function written `-> impl Trait` gave is known by that function's
    /// bound, and the body's written output fixes its arguments, as rustc
    /// proves the opaque output's bound: `glyph(name)` in `fn new_icon<M>()
    /// -> impl Widget<M>` is a `glyph::<M>` (#1633). A tail whose own
    /// arguments are open is fixed by the trait's defaults and the crate's
    /// impls (D604), as `Column<Element<Message, _, _>>` of `column![..]`
    /// for `-> impl Widget<Message>` takes the default theme and renderer:
    /// the calls of the column's children take their instances at them.
    #[cfg(feature = "rust-import")]
    pub(super) fn settle_collected_tail(&mut self, written: Option<&resolved::Type>) {
        let Some(written) = written else {
            return;
        };
        let tail = self.last_type.clone();
        if self.collecting_instances
            && self.revealing.is_none()
            && self.last_expression.is_some()
            && contains_inference(&self.inference.resolve(&tail))
        {
            let _ = self.fix_opaque(written, &tail);
        }
    }

    /// This instance's param-env (`Instances::bounds`), or a demand
    /// read's (decision 3), which no program instance holds.
    #[cfg(feature = "rust-import")]
    pub(super) fn param_env(&self) -> Option<Box<[(resolved::Type, resolved::Type)]>> {
        if let Some(bounds) = &self.demand {
            return Some(bounds.clone());
        }
        let key = self.callable.as_ref()?;
        self.models.instances.bounds.get(key).cloned()
    }

    /// The arguments of the one bound of this instance's param-env
    /// (`Instances::bounds`) on `ty` by the crate trait `identity`, as
    /// rustc selects a where-clause candidate before the impls: in
    /// `fn noted(item: &mut impl Diffed<Note>)` at `Tallied<Label>`,
    /// `Tallied<Label>: Diffed<Note>` gives `Note`.
    #[cfg(feature = "rust-import")]
    pub(super) fn param_env_arguments(&mut self, ty: &Ty, identity: [u8; 32]) -> Option<Vec<Ty>> {
        let bounds = self.param_env()?;
        let ty = self.inference.resolve(ty);
        let mut found = bounds.iter().filter_map(|(bounded, bound)| {
            let path = rawr_runtime::host::path::Path::parse(bound.opaque_trait()?).ok()?;
            let header = self.models.host.trait_header(&path)?;
            (header.identity() == identity).then(|| {
                (
                    Ty::from_resolved(bounded),
                    bound
                        .opaque_arguments()
                        .into_iter()
                        .map(Ty::from_resolved)
                        .collect::<Vec<_>>(),
                )
            })
        });
        let fitting = found
            .by_ref()
            .filter(|(bounded, _)| !contains_inference(bounded))
            .collect::<Vec<_>>()
            .into_iter()
            .filter(|(bounded, _)| self.unifies(bounded, &ty))
            .collect::<Vec<_>>();
        match <[_; 1]>::try_from(fitting) {
            Ok([(_, arguments)]) => Some(arguments),
            Err(_) => None,
        }
    }

    /// The members at `path` of the pending family whose impl is of a
    /// trait the body's param-env bounds `ty` by, when exactly one is: a
    /// path call through a bound selects through the bound, as iced's
    /// `Theme::default()` under `Theme: Catalog` is container's
    /// `Catalog::default` and not button's or `Base::default`.
    #[cfg(feature = "rust-import")]
    pub(super) fn bound_family_items(
        &mut self,
        ty: &Ty,
        path: &str,
    ) -> Option<Vec<rawr_runtime::host::item::Definition>> {
        let traits = self.param_env_traits(ty);
        let family = self.models.host.pending_family(path)?;
        let fitting = family
            .methods()
            .iter()
            .filter(|item| {
                item.trait_of()
                    .is_some_and(|identity| traits.contains(identity))
            })
            .collect::<Vec<_>>();
        match <[_; 1]>::try_from(fitting) {
            Ok([item]) => Some(vec![item.clone()]),
            Err(_) => None,
        }
    }

    /// The crate trait the body's param-env bounds Rawr's string by that
    /// gives it `member`, by the path the bound writes it: the trait's impl
    /// for `&str` has the member (`surface::text`), or leaves a provided
    /// one to the trait, as `self.content.overlay(..)` in iced's
    /// `Container` at `W = &str` selects `Widget`'s, which rustc's probe
    /// reaches through the bound once `str` has no inherent `overlay`.
    /// `None` unless exactly one does.
    #[cfg(feature = "rust-import")]
    pub(super) fn text_bound_trait(&mut self, member: &str) -> Option<ImmutableString> {
        let bounds = self.param_env()?;
        let mut found = bounds
            .iter()
            .filter(|(bounded, _)| Ty::from_resolved(bounded).is_text())
            .filter_map(|(_, bound)| bound.opaque_trait())
            .filter(|trait_path| {
                let text = rawr_import_vocabulary::surface::text::path(trait_path, member);
                self.models.host_items(&text).is_some()
                    || self.models.provided.iter().any(|key| {
                        let Some(function) = self.models.functions_by_key.get(key) else {
                            return false;
                        };
                        let name = function.definition.name.text.as_str();
                        trait_path.rsplit("::").next().is_some_and(|last| {
                            name == rawr_runtime::naming::provided(last, member)
                        })
                    })
            })
            .map(ImmutableString::from)
            .collect::<Vec<_>>();
        found.dedup();
        match <[_; 1]>::try_from(found) {
            Ok([trait_path]) => Some(trait_path),
            Err(_) => None,
        }
    }

    /// The identities of the crate traits the body's param-env bounds
    /// `ty` by.
    #[cfg(feature = "rust-import")]
    fn param_env_traits(&mut self, ty: &Ty) -> Vec<[u8; 32]> {
        let Some(bounds) = self.param_env() else {
            return Vec::new();
        };
        let ty = self.inference.resolve(ty);
        let bounding = bounds
            .iter()
            .filter(|(bounded, _)| {
                let bounded = Ty::from_resolved(bounded);
                !contains_inference(&bounded) && self.unifies(&bounded, &ty)
            })
            .collect::<Vec<_>>();
        bounding
            .into_iter()
            .filter_map(|(_, bound)| {
                let path = rawr_runtime::host::path::Path::parse(bound.opaque_trait()?).ok()?;
                Some(self.models.host.trait_header(&path)?.identity())
            })
            .collect()
    }

    /// Unify `arguments`, a crate trait's at a bound on `ty` that a call
    /// leaves open, with those the body's param-env gives the bound.
    #[cfg(feature = "rust-import")]
    pub(super) fn fix_by_param_env(&mut self, ty: &Ty, identity: [u8; 32], arguments: &[Ty]) {
        if !arguments
            .iter()
            .any(|argument| contains_inference(&self.inference.resolve(argument)))
        {
            return;
        }
        let Some(given) = self.param_env_arguments(ty, identity) else {
            return;
        };
        if given.len() <= arguments.len()
            && given
                .iter()
                .zip(arguments)
                .all(|(given, argument)| self.unifies(given, argument))
        {
            for (given, argument) in given.iter().zip(arguments) {
                let _ = self.unify_type(given, argument);
            }
        }
    }

    /// `fix_opaque` with the generic parameters `written` names at the
    /// types `substitution` gives them, as a generic function's bound
    /// `impl Widget<Message>` is at a call (D629).
    #[cfg(feature = "rust-import")]
    pub(super) fn fix_opaque_in(
        &mut self,
        written: &resolved::Type,
        hidden: &Ty,
        substitution: &BTreeMap<ImmutableString, Ty>,
    ) -> Result<(), Error> {
        let Some(trait_name) = written.opaque_trait() else {
            return Ok(());
        };
        let resolved = self.inference.resolve(hidden);
        // A value still to be inferred is known by its own bound, when a
        // call of a function written `-> impl Trait` gave it.
        let pending = matches!(resolved, Ty::Infer(_));
        if pending
            && !self
                .opaque_values
                .iter()
                .any(|value| self.inference.resolve(&value.value) == resolved)
        {
            return Ok(());
        }
        let written_arguments = written
            .opaque_arguments()
            .into_iter()
            .map(|ty| instantiate(&Ty::from_resolved(ty), substitution))
            .collect::<Vec<_>>();
        // A known type fixes the bound's arguments a call leaves open, as
        // `Message` of `fn zoomed<Message>(content: impl Widget<Message>)`
        // given a `Rule<Message>` is `impl<M> Widget<M> for Rule<M>`'s.
        let open = written_arguments
            .iter()
            .any(|argument| contains_inference(&self.inference.resolve(argument)));
        if !contains_inference(&resolved) && !open {
            return Ok(());
        }
        let Ok(path) = rawr_runtime::host::path::Path::parse(trait_name) else {
            return Ok(());
        };
        let Some(header) = self.models.host.trait_header(&path).cloned() else {
            return Ok(());
        };
        // The facade that declares the trait, whose types its headers name.
        let owner = self.models.host.type_owner(trait_name).cloned();
        let mut parameters = BTreeMap::new();
        let mut arguments = Vec::with_capacity(header.parameters().len());
        for (index, name) in header.parameters().iter().enumerate() {
            let ty = match written_arguments.get(index) {
                Some(ty) => ty.clone(),
                None => match header.defaults().get(index).and_then(Option::as_ref) {
                    Some(default) => self.instantiate_host_type(
                        default,
                        &mut parameters,
                        trait_name,
                        rawr_resolve::type_span(written),
                        owner.as_ref(),
                        None,
                    )?,
                    None => self.inference.fresh(),
                },
            };
            parameters.insert(name.clone(), ty.clone());
            arguments.push(ty);
        }
        // `action(new_icon(), ..)`: the bound `impl Widget<Message>` of
        // `action` and the one `new_icon` is written with name the same
        // value, so their arguments are one (#1633).
        if pending {
            self.take_opaque_arguments(&resolved, header.identity(), &arguments, &[]);
            return Ok(());
        }
        // The body's own bound on the type fixes what its impls leave open.
        self.fix_by_param_env(&resolved, header.identity(), &arguments);
        let span = match written {
            resolved::Type::Unit(span)
            | resolved::Type::Tuple { span, .. }
            | resolved::Type::Reference { span, .. } => *span,
            resolved::Type::Path(path) => path.span,
        };
        // `impl Staged<State = u32>`: the hidden type's associated type is
        // the bound's, through the crate's impls, as rustc proves the
        // opaque type's bounds (#2106).
        for (name, bound) in written.opaque_bindings() {
            let bound = instantiate(&Ty::from_resolved(bound), substitution);
            if let Some(associated) =
                self.bound_associated(&resolved, trait_name, header.identity(), &name, span)
            {
                // A mismatch is rustc's E0271, which the runner's build
                // reports.
                let _ = self.unify_type(&bound, &associated);
            }
        }
        let unfixed = |this: &Self, reason: &str| Error::UnsupportedNominalSyntax {
            construct: format!(
                "`impl {trait_name}` whose body returns `{}`: {reason}",
                this.inference.resolve(hidden).name(&this.models)
            )
            .into(),
            source: span,
        };
        match self.select_impl(&resolved, header.identity(), &arguments, owner.as_ref(), 0) {
            Ok(()) => {}
            Err(Selection::None(ty)) => {
                return Err(unfixed(
                    self,
                    &format!(
                        "no impl of the crate's fits `{ty}` to fix the type parameter left \
                         open in it"
                    ),
                ));
            }
            Err(Selection::Many(ty)) => {
                return Err(unfixed(
                    self,
                    &format!(
                        "more than one impl of the crate's fits `{ty}`, so the type \
                         parameter left open in it isn't fixed"
                    ),
                ));
            }
        }
        if contains_inference(&self.inference.resolve(hidden)) {
            return Err(unfixed(
                self,
                "a type parameter in it is fixed by neither the trait's defaults nor the \
                 crate's impls",
            ));
        }
        Ok(())
    }

    /// The body's output, when `output` is opaque, as the type its body
    /// gives, which `reveal` names from then on: an erased reading of the
    /// body goes on to its end.
    #[cfg(feature = "rust-import")]
    pub(super) fn expect_output(&mut self, output: Option<&resolved::Type>) -> Result<(), Error> {
        if let Some(output) = output.filter(|output| output.has_opaque()) {
            let expected = self.opaque_expected(output)?;
            self.return_ty = Some(expected.clone());
            self.revealing = Some(expected);
        }
        Ok(())
    }

    /// `output` with a fresh inference variable for each opaque `impl
    /// Trait` in it, which the body's tail then binds to its hidden type.
    #[cfg(feature = "rust-import")]
    pub(super) fn opaque_expected(&mut self, output: &resolved::Type) -> Result<Ty, Error> {
        if output.opaque_trait().is_some() {
            return Ok(self.inference.fresh());
        }
        if !output.has_opaque() {
            return Ok(Ty::from_resolved(output));
        }
        let unsupported = || Error::UnsupportedNominalSyntax {
            construct: "`impl Trait` of an imported trait inside this return type".into(),
            source: match output {
                resolved::Type::Unit(span)
                | resolved::Type::Tuple { span, .. }
                | resolved::Type::Reference { span, .. } => *span,
                resolved::Type::Path(path) => path.span,
            },
        };
        let arguments = |this: &mut Self, path: &resolved::Path| {
            path.arguments
                .iter()
                .filter_map(|argument| match argument {
                    resolved::Argument::Type(ty) => Some(this.opaque_expected(ty)),
                    resolved::Argument::Lifetime(_) => None,
                })
                .collect::<Result<Vec<_>, _>>()
        };
        Ok(match output {
            resolved::Type::Unit(_) => Ty::Unit,
            resolved::Type::Tuple { members, .. } => Ty::Tuple(
                members
                    .iter()
                    .map(|member| self.opaque_expected(member))
                    .collect::<Result<_, _>>()?,
            ),
            resolved::Type::Reference {
                mutable, target, ..
            } => Ty::Reference {
                mutable: *mutable,
                target: Box::new(self.opaque_expected(target)?),
            },
            resolved::Type::Path(path) => {
                let mut inner = arguments(self, path)?.into_iter();
                let mut next = || inner.next().map(Box::new).ok_or_else(unsupported);
                if output.option_element().is_some() {
                    Ty::Option(next()?)
                } else if let Some((_, kind)) = sequence::Kind::of(output) {
                    Ty::Array {
                        element: next()?,
                        kind,
                    }
                } else if let Some((pointer, _)) = output.pointer_element() {
                    let target = next()?;
                    Pointer::named(pointer).ty(*target)
                } else if output.result_elements().is_some() {
                    Ty::Result(next()?, next()?)
                } else {
                    // A crate's or the program's own generic type, as
                    // a wrapper widget's `Zoom<impl Widget<Message> + 'a>`: the type
                    // at the arguments built here, each opaque one the
                    // body's tail binds.
                    match Ty::from_resolved(output) {
                        Ty::Host { proof, .. } => Ty::Host {
                            proof,
                            arguments: inner.collect(),
                        },
                        Ty::Script(definition, _) => Ty::Script(definition, inner.collect()),
                        _ => return Err(unsupported()),
                    }
                }
            }
        })
    }

    pub(super) fn parse_function_body(
        &mut self,
        definition: &item::Function,
    ) -> Result<Lowered, Error> {
        self.function_body(definition)
    }

    pub(super) fn function_body(&mut self, definition: &item::Function) -> Result<Lowered, Error> {
        self.check_function_signature(definition)?;
        // A block's written static is read by the key of its site, from
        // its block's body and from each item nested there (#1708).
        let written = definition.body.static_item
            && self
                .models
                .block_static_site(definition.name.span.start())
                .is_some();
        // One of a crate's type is the native place its block makes
        // (D862), whose body checks and makes its initializer.
        let native_key = (written
            && matches!(
                definition.output.as_ref().map(Ty::from_resolved),
                Some(Ty::Host { .. })
            ))
        .then(|| self.written_static_key(definition, true))
        .flatten();
        // Every thread shares a static, so its type is `Sync`.
        if definition.body.static_item
            && native_key.is_none()
            && let Some(output) = &definition.output
            && let Some(error) = self.unshared_static(&Ty::from_resolved(output), output.span())
        {
            return Err(error);
        }
        // A module's static a crate body declares is the crate's one
        // instance, or refused (D1198.3-5).
        let module = if written || native_key.is_some() {
            None
        } else {
            self.module_static(definition)
        };
        let bound = match module {
            Some(block_static::ModuleStatic::Bound { symbol, ty }) => {
                Some(self.bound_module_static(definition, symbol, ty))
            }
            Some(block_static::ModuleStatic::Refused) => {
                self.refuse_module_static(definition);
                None
            }
            None => None,
        };
        let kept = if native_key.is_some() || bound.is_some() {
            None
        } else if written {
            self.written_static_key(definition, false)
        } else {
            self.kept_static_key(definition)
        };
        let local = definition.body.thread_local.then(|| {
            let tokens: Vec<Token> = self.input.clone().map(|(token, _)| token).collect();
            self.item_key(definition, &tokens)
        });
        if let Some(read) = bound.clone() {
            while !matches!(self.peek(), Token::EOF) {
                self.next();
            }
            self.output.push(read);
            self.output.push_text("\n");
        } else if let Some(key) = &native_key {
            while !matches!(self.peek(), Token::EOF) {
                self.next();
            }
            let key = origin::Fragment::plain(format!("{key:?}"));
            let read = self.prelude_op(PreludeOp::StaticValue, [key]);
            self.output.push(read);
            self.output.push_text("\n");
        } else if definition.body.constant {
            // The initializer of `const NAME: T = value;` is a tail, whose
            // temporaries are promoted to `'static`.
            self.flow().constant();
            self.parse_statement()?;
        } else {
            self.parse_block_function_body(definition)?;
        }
        if !matches!(self.peek(), Token::EOF) {
            return Err(self.unsupported("tokens after a function body"));
        }

        if native_key.is_none() && bound.is_none() {
            #[cfg(feature = "rust-import")]
            self.settle_collected_tail(definition.output.as_ref());
            let expected = self.tail_expected(definition.output.as_ref());
            self.coerce_tail(&expected, definition.body.span)?;
            #[cfg(feature = "rust-import")]
            if let Some(output) = &definition.output {
                self.settle_opaque(output);
            }
        }
        // A static the interpreter holds is one value, which its first read
        // makes and every read shares (#2519).
        if let Some(key) = kept {
            let initializer = self.output.split_off(0).surrounded("{\n", "\n}");
            let read = self.kept_static(&key, initializer);
            self.output.push(read);
            self.output.push_text("\n");
        }
        // A `thread_local!` key is its `LocalKey<T>`, whose initializer
        // makes each thread's value.
        if let Some(key) = local {
            let ty = definition
                .output
                .as_ref()
                .map_or(Ty::Unit, Ty::from_resolved);
            let initializer = self.output.split_off(0);
            let local_key = self.local_key(&key, initializer, &ty, definition.body.span)?;
            self.output.push(local_key);
            self.output.push_text("\n");
        }
        if !definition.body.constant && !definition.body.asynchronous {
            self.close_body_drops()?;
            self.wrap_formatter(definition.body.span);
        }

        self.finish_uninitialized()?;

        self.check_borrows()?;
        self.check_known_panics()?;
        self.finish_conversions()?;
        self.finish_bounds()?;
        self.finish_witnesses()?;
        self.finish_local_types()?;
        let ops = self.finish_ops()?;
        let (source, locations) = std::mem::take(&mut self.output).finish();

        Ok(Lowered {
            source,
            locations,
            ops,
            patterns: std::mem::take(&mut self.patterns),
            closures: self.take_lifted(),
            declared: self.declared_locals(),
            hidden: self.hidden(),
            instances: self.take_instance_uses(),
        })
    }

    /// Each parameter of a script struct type, or a reference to one, is
    /// checked against this program's schema where the call enters, as a
    /// method's receiver is: a value of an older schema is refused there,
    /// since its fields are then read where they are. An enum is checked
    /// where a `match` reads it, which lets another type fall through to
    /// `_`.
    pub(super) fn validate_parameters(&mut self, definition: &item::Function) {
        let receiver = this_parameter(definition);
        for (index, parameter) in definition.parameters.iter().enumerate() {
            let ty = match &parameter.ty {
                resolved::Type::Reference { target, .. } => &**target,
                ty => ty,
            };
            let resolved::Type::Path(path) = ty else {
                continue;
            };
            let resolved::Target::Script { definition: id, .. } = &path.target else {
                continue;
            };
            let Nominal::Struct {
                definition: model, ..
            } = self.models.definition(*id)
            else {
                continue;
            };
            let helper = self.push_op(Op::Validate {
                definition: model.clone(),
            });
            let name = if Some(index) == receiver {
                "self"
            } else {
                parameter.name.text.as_str()
            };
            self.write_written(format!("{name}.{helper}();"), definition.body.span);
        }
    }

    pub(super) fn parse_block_function_body(
        &mut self,
        definition: &item::Function,
    ) -> Result<(), Error> {
        if definition.body.asynchronous {
            let output = definition
                .output
                .as_ref()
                .map_or(Ty::Unit, Ty::from_resolved);
            self.refuse_async_drops(
                definition
                    .parameters
                    .iter()
                    .map(|parameter| (Ty::from_resolved(&parameter.ty), parameter.name.span)),
            )?;
            self.destructure_parameters(&definition.parameters, definition.body.span)?;
            // `#[tokio::main] async fn main`: the attribute is the runtime's
            // entry, which the shadow crate carries as written (D513.4).
            // `main` registers it, as the macro's expansion would build the
            // runtime, and gives its body's future for the entry to await.
            if definition.name.text == "main"
                && let Some(attribute) = definition
                    .header
                    .attributes
                    .iter()
                    .find(|attribute| runtime_entry(&attribute.path))
                && let Some(app) = self.models.entry_crate.clone()
            {
                // At the attribute, which names the entry this call starts.
                let at = attribute.span.start();
                let ident = |text: &str| (Token::Identifier(Box::new(text.into())), at);
                self.splice_tokens(vec![
                    ident(&app),
                    (Token::DoubleColon, at),
                    ident(super::naming::ENTRY_MODULE),
                    (Token::DoubleColon, at),
                    ident("start"),
                    (Token::Unit, at),
                    (Token::SemiColon, at),
                ]);
                self.parse_written(Self::parse_statement)?;
            }
            return self.parse_async_body(&output, definition.body.span);
        }
        self.expect(Token::LeftBrace, "'{' to start a function body")?;
        self.validate_parameters(definition);
        self.open_body_drops(
            definition
                .parameters
                .iter()
                .map(|parameter| (parameter.name.text.clone(), parameter.name.span)),
        )?;
        self.end_main_thread(definition);
        self.destructure_parameters(&definition.parameters, definition.body.span)?;
        self.open_formatter(definition.body.span);

        while !matches!(self.peek(), Token::RightBrace | Token::EOF) {
            self.tolerant(|parser| match parser.peek() {
                Token::Let => parser.parse_binding(true),
                // `const fn f()` is a nested `fn` item.
                Token::Const if matches!(parser.peek_second(), Token::Fn) => {
                    parser.next();
                    parser.skip_nested_fn()
                }
                Token::Const => parser.parse_binding(false),
                _ if parser.static_ahead() => parser.parse_block_statics(),
                Token::Fn => parser.skip_nested_fn(),
                Token::Use => parser.skip_nested_use(),
                _ if parser.macro_definition_ahead() => parser.parse_local_macro(),
                _ if parser.macro_statement_ahead() => parser.parse_macro_statement(),
                _ if parser.nested_item_ahead() => parser.skip_nested_item(),
                _ => {
                    let expected = parser.tail_expected(definition.output.as_ref());
                    parser.parse_tail_expecting(Some(&expected))
                }
            })?;
        }

        self.expect(Token::RightBrace, "'}' to close a function body")?;
        self.read_whole()
    }

    /// rustc's error for the inference variable `unknown`, which the use at
    /// `needed` needs known, at the first `let` whose type holds it: E0282
    /// "type annotations needed for `Vec<_>`". A conversion nothing
    /// settles, whose trait bound is `ambiguous` (`From<u8>`), is E0283 at
    /// the `let` of its value, and E0282 at a `let` whose own value made
    /// the variable (`Vec::new()`), which rustc marks.
    pub(super) fn unsettled(
        &self,
        unknown: &Ty,
        needed: Span,
        ambiguous: Option<String>,
    ) -> Option<Error> {
        let unknown @ Ty::Infer(_) = self.inference.resolve(unknown) else {
            return None;
        };
        let (local, ty) = self.local_types.iter().find_map(|local| {
            let ty = self.inference.resolve(&local.ty);
            contains(&ty, &|inner| *inner == unknown).then_some((local, ty))
        })?;
        let made = local
            .value
            .filter(|value| !(value.start() <= needed.start() && needed.end() <= value.end()))
            .filter(|_| ty != unknown);
        let annotation = self.annotation(local.declaration);
        Some(Error::LocalTypeNeeded {
            annotation: annotation.map(Box::new),
            code: if ambiguous.is_some() && made.is_none() {
                "E0283"
            } else {
                "E0282"
            },
            name: local.name.clone(),
            ty: (ty != unknown).then(|| ty.name(&self.models)),
            declaration: local.binding,
            needed: Some(made.unwrap_or(needed)),
            notes: ambiguous
                .filter(|_| made.is_none())
                .map(|bound| format!("the type must implement `{bound}`").into())
                .into_iter()
                .collect(),
        })
    }

    /// rustc's error for `unknown`, which only an obligation under an
    /// impl's where-clause leaves ambiguous, as `impl<T, U: From<T>>
    /// Into<U> for T` leaves the target of `turn.into()`, or a derived
    /// `Default` impl the standard of `Rgb::default()`. rustc's next
    /// solver proves that bound only under the impl's own obligation and
    /// never blames it, so it blames the variable's next obligation: the
    /// first operator whose left operand it is (E0284 for arithmetic, E0283
    /// for a comparison), else the first `let` whose type holds it (E0282,
    /// marking the use at `at` where the `let`'s type is more than the
    /// variable), else the use at `at` (E0282).
    pub(super) fn unblamed(&self, unknown: &Ty, at: Span) -> Error {
        let unknown = self.inference.resolve(unknown);
        let open = |ty: &Ty| {
            matches!(
                ty,
                Ty::Infer(_) | Ty::Int(Int::Var(_)) | Ty::Float(Float::Var(_))
            ) && *ty == unknown
        };
        let Some((local, ty)) = self.local_types.iter().find_map(|local| {
            let ty = self.inference.resolve(&local.ty);
            contains(&ty, &open).then_some((local, ty))
        }) else {
            return Error::StdPath {
                code: "E0282",
                message: "type annotations needed".into(),
                label: None,
                note: None,
                reference: at,
            };
        };
        let operand = self
            .operand_uses
            .iter()
            .find(|operand| open(&self.inference.resolve(&operand.operand)))
            .and_then(|operand| self.operand_obligation(operand));
        let whole = open(&ty);
        let (code, needed, notes) = match operand {
            Some((code, notes, at)) => (code, Some(at), notes),
            None => ("E0282", (!whole).then_some(at), Box::default()),
        };
        Error::LocalTypeNeeded {
            annotation: self.annotation(local.declaration).map(Box::new),
            code,
            name: local.name.clone(),
            ty: (!whole).then(|| ty.name(&self.models)),
            declaration: local.binding,
            needed,
            notes,
        }
    }

    /// rustc's code and notes for the obligation `operand`'s operator puts
    /// on its left operand's type, and where: the operator's trait, with
    /// its output's projection for arithmetic. `None` for one with no
    /// trait, as `&&`.
    fn operand_obligation(
        &self,
        operand: &scope::OperandUse,
    ) -> Option<(&'static str, Box<[ImmutableString]>, Span)> {
        // An unsuffixed literal is named by its fallback type.
        let other = match self.inference.resolve(&operand.other) {
            Ty::Int(Int::Var(_)) => "i32".into(),
            Ty::Float(Float::Var(_)) => "f64".into(),
            Ty::Infer(_) => "_".into(),
            other => other.name(&self.models),
        };
        let compared = match operand.operator {
            Token::EqualsTo | Token::NotEqualsTo => Some("PartialEq"),
            Token::LessThan
            | Token::LessThanEqualsTo
            | Token::GreaterThan
            | Token::GreaterThanEqualsTo => Some("PartialOrd"),
            _ => None,
        };
        if let Some(compared) = compared {
            let note = format!("the type must implement `{compared}<{other}>`");
            return Some(("E0283", Box::new([note.into()]), operand.at));
        }
        let symbol = operand.operator.literal_syntax();
        let (_, arithmetic) = super::operator::arithmetic_trait(symbol, "_", &other)?;
        let notes = [
            format!("cannot satisfy `<_ as {arithmetic}<{other}>>::Output == _`").into(),
            format!("the type must also implement `{arithmetic}<{other}>`").into(),
        ];
        Some(("E0284", Box::new(notes), operand.at))
    }

    /// rustc's E0282 at the first `let` whose type the read body leaves
    /// unknown, as `let v = Vec::new();` with no use that fixes its
    /// element: rustc needs every local's type known.
    pub(super) fn finish_local_types(&self) -> Result<(), Error> {
        // A crate call's type argument nothing infers whose one bound but
        // `Sized` is an outlives bound: rustc's next solver blames that
        // bound before any `let`, as E0284 at the call.
        if let Some(argument) = self
            .outlived_arguments
            .iter()
            .find(|argument| matches!(self.inference.resolve(&argument.ty), Ty::Infer(_)))
        {
            let unsatisfied = format!("cannot satisfy `_: {}`", argument.outlived.written());
            return Err(Error::StdPath {
                code: "E0284",
                message: format!("type annotations needed: {unsatisfied}").into(),
                label: Some(unsatisfied.into()),
                note: Some(format!("required by a bound in `{}`", argument.item).into()),
                reference: argument.call,
            });
        }
        for local in &self.local_types {
            let ty = self.inference.resolve(&local.ty);
            let unknown = std::cell::RefCell::new(None);
            contains(&ty, &|inner| {
                matches!(inner, Ty::Infer(_)) && unknown.replace(Some(inner.clone())).is_none()
            });
            let Some(unknown) = unknown.into_inner() else {
                continue;
            };
            // A crate call's type argument its item's bound holds of is
            // rustc's E0283 at the call, the bound's obligation ambiguous.
            // One a trait impl's where-clause bounds is not (`unblamed`).
            let bounded = self
                .host_bounds
                .iter()
                .find(|bound| self.inference.resolve(&bound.ty) == unknown);
            let error = match bounded {
                Some(bound) if bound.nested => Some(self.unblamed(&unknown, bound.call)),
                Some(bound) => self.unsettled(&unknown, bound.call, Some(bound.bound.to_string())),
                None => self.unsettled(&unknown, local.value.unwrap_or(local.declaration), None),
            };
            if let Some(error) = error {
                return Err(error);
            }
        }
        Ok(())
    }

    /// The body's locals and parameters a debugger prints by their type,
    /// now the body's types are settled (#512). Most print as their values
    /// do, and aren't kept.
    pub(super) fn declared_locals(&self) -> Vec<super::entry::Declared> {
        let locals = &self.local_types;
        let lets = locals
            .iter()
            .map(|local| (&local.name, local.declaration, &local.ty));
        // What is still bound at the body's end and no `let` made: its
        // parameters.
        let parameters = self
            .bindings
            .iter()
            .filter(|(_, binding)| matches!(binding.kind, BindingKind::Local))
            .filter(|(_, binding)| {
                !locals
                    .iter()
                    .any(|local| local.declaration == binding.declaration)
            })
            .map(|(name, binding)| (name, binding.declaration, &binding.ty));
        let all = lets
            .chain(parameters)
            .filter(|(name, ..)| !name.starts_with("__rawr"))
            .map(|(name, declaration, ty)| {
                let ty = self.inference.resolve(ty);
                super::entry::Declared {
                    name: name.to_string(),
                    line: declaration.start().line().unwrap_or_default(),
                    ty: super::format::needs_declared(&ty).then_some(ty),
                }
            })
            .collect::<Vec<_>>();
        // Each declaration of a name one of them is kept for, so a debugger
        // tells which one a binding of that name is.
        all.iter()
            .filter(|local| {
                all.iter()
                    .any(|other| other.name == local.name && other.ty.is_some())
            })
            .cloned()
            .collect()
    }

    /// The first use of a `let x;` before it has a value, now the body's
    /// types are settled: rustc's E0381, or, for a local whose type is
    /// still unknown, the E0282 its type check reports first (E0283 or
    /// E0284 where the use is an operator's operand).
    pub(super) fn finish_uninitialized(&mut self) -> Result<(), Error> {
        let Some(first) = std::mem::take(&mut self.uninitialized).into_iter().next() else {
            return Ok(());
        };
        let declaration = self.binding_span(first.declaration, &first.name);
        let unknown = matches!(self.inference.resolve(&first.ty), Ty::Infer(_));
        let annotation = self.annotation(first.declaration);
        Err(match first.operator {
            Some((code, needed)) => Error::LocalTypeNeeded {
                annotation: annotation.map(Box::new),
                code,
                name: first.name,
                ty: None,
                declaration,
                needed: Some(needed),
                notes: Box::default(),
            },
            None if unknown => Error::LocalTypeNeeded {
                annotation: annotation.map(Box::new),
                code: "E0282",
                name: first.name,
                ty: None,
                declaration,
                needed: None,
                notes: Box::default(),
            },
            None => self.uninitialized(
                &first.name,
                first.possibly,
                self.name_span(first.reference, &first.name),
                first.declaration,
            ),
        })
    }

    /// The type rustc suggests writing for the local declared at
    /// `declaration`, when its `let` declares it alone with no type.
    pub(super) fn annotation(&self, declaration: Span) -> Option<rawr_resolve::Annotation> {
        let local = self
            .local_types
            .iter()
            .find(|local| local.declaration == declaration)?;
        let at = local.annotate?;
        let (ty, parameter) = self
            .annotated(&local.ty)
            .unwrap_or_else(|| ("/* Type */".to_owned(), None));
        Some(rawr_resolve::Annotation {
            at: Span::new(at, at),
            ty: ty.into(),
            parameter,
        })
    }

    /// rustc's E0381 for the local `name` declared at `declaration`, used
    /// at `reference` before it has a value, which some path to the use
    /// gives it when `possibly`. Where no path does, rustc suggests the
    /// value its `let` could write.
    pub(super) fn uninitialized(
        &self,
        name: &str,
        possibly: bool,
        reference: Span,
        declaration: Span,
    ) -> Error {
        let assign = self
            .local_types
            .iter()
            .find(|local| local.declaration == declaration)
            .filter(|_| !possibly)
            .and_then(|local| {
                let at = local.assign?;
                let value = self.stand_in(&local.ty)?;
                Some(rawr_resolve::Assignment {
                    at: Span::new(at, at),
                    code: format!(" = {value}").into(),
                })
            });
        Error::Uninitialized {
            name: name.into(),
            possibly,
            reference,
            declaration: self.binding_span(declaration, name),
            assign,
        }
    }

    /// The local `name` declared at `declaration` as its `let` writes it,
    /// `mut` and the name, as rustc marks it.
    pub(super) fn binding_span(&self, declaration: Span, name: &str) -> Span {
        self.local_types
            .iter()
            .find(|local| local.declaration == declaration)
            .map_or_else(|| self.name_span(declaration, name), |local| local.binding)
    }
}
