//! Trait method calls: `Trait::method(x)`, `<T as Trait>::method(x)` and
//! std's traits called by path.

use super::*;

impl<'a> Parser<'a> {
    /// `Self::f(..)`, a trait function without `self`, for the type
    /// `self_ty` whose runtime witness is `witness`: checked against the
    /// trait's signature, and run through the trait's static dispatcher;
    /// a generic trait's instance is taken from a bound, the type's one
    /// impl, or inference.
    pub(super) fn call_static_trait_function(
        &mut self,
        self_ty: Ty,
        witness: origin::Fragment,
        trait_name: &ImmutableString,
        function: &item::Function,
        mut arguments: Vec<ParsedExpr>,
        call: Span,
    ) -> Result<ParsedExpr, Error> {
        if let Some(definition) = self.concrete_impl_function(&self_ty, trait_name, function) {
            let written = self.inference.resolve(&self_ty);
            return self.call_associated(definition, arguments, call, Some(written));
        }
        let mut substitution = self.fresh_generics(&function.generics, call);
        self.apply_trait_turbofish(&function.generics, &substitution, call)?;
        substitution.insert("Self".into(), self_ty.clone());
        let parameters = self
            .models
            .traits
            .get(trait_name)
            .map(|(_, declared)| {
                declared
                    .generics
                    .iter()
                    .map(|generic| generic.name.text.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut trait_arguments = Vec::new();
        let explicit = self.explicit_trait_arguments.take();
        if !parameters.is_empty() {
            let known = match self.inference.resolve(&self_ty) {
                _ if explicit.is_some() => explicit,
                // Two bounds by the trait: inference picks.
                ty @ (Ty::Param(..) | Ty::Projection(..)) => {
                    let lists = self.bound_trait_arguments(&ty, trait_name);
                    (lists.len() == 1).then(|| lists[0].to_vec())
                }
                ty => owner_id(&ty).and_then(|id| {
                    let mut candidates = self.impl_candidates(trait_name, id, owner_arguments(&ty));
                    (candidates.len() == 1).then(|| candidates.remove(0))
                }),
            };
            trait_arguments = known
                .filter(|known| known.len() == parameters.len())
                .unwrap_or_else(|| parameters.iter().map(|_| self.inference.fresh()).collect());
            self.pending_traits.push((
                self_ty.clone(),
                trait_name.clone(),
                trait_arguments.clone().into_boxed_slice(),
                call,
                None,
            ));
        }
        for (parameter, argument) in parameters.iter().zip(&trait_arguments) {
            substitution.insert(parameter.clone(), argument.clone());
        }
        if arguments.len() != function.parameters.len() {
            return Err(Error::argument_count(
                Callee::AssociatedFunction,
                rawr_resolve::Qualified(&self_ty.name(&self.models), &function.name.text)
                    .to_string(),
                function.parameters.len(),
                arguments.len(),
                call,
            ));
        }
        for (argument, parameter) in arguments.iter_mut().zip(function.parameters.iter()) {
            let expected = instantiate(&Ty::from_resolved(&parameter.ty), &substitution);
            self.coerce_argument(&parameter.ty, &expected, argument)?;
            self.move_local(argument)?;
            self.lend_argument(&parameter.ty, &expected, argument);
        }
        let output = instantiate(
            &function.output.as_ref().map_or(Ty::Unit, Ty::from_resolved),
            &substitution,
        );
        // `f32::unit()` beside `f64::unit()`: one runtime type, so the impl
        // is the Self type's, selected here.
        let resolved = self.inference.resolve(&self_ty);
        if let Some(definition) = owner_id(&self.unreferenced(&resolved))
            .and_then(|owner| self.self_typed_function(owner, &function.name.text, &resolved))
        {
            let source = origin::Fragment::call(
                method_name(&definition),
                arguments.iter().map(ParsedExpr::rendered_source),
            );
            return Ok(self.operator_expr(source, output, call));
        }
        // `<Vec<u8> as Make>::make()` of `impl<T: Default> Make for T`: the
        // blanket impl's function at the Self type, as coherence leaves it
        // the one impl for a type without its own.
        if let Some(definition) = self.blanket_function(&resolved, trait_name, &function.name.text)
        {
            let impl_substitution = definition
                .generics()
                .iter()
                .map(|generic| (generic.name.text.clone(), self.inference.fresh()))
                .collect::<BTreeMap<_, _>>();
            let fits = self.unify_type(&impl_self_ty(&definition, &impl_substitution), &resolved);
            assert!(fits, "`blanket_function` found the impl for the Self type");
            let name = self.method_call_name(&definition, &impl_substitution, call);
            let witnesses = self.witness_arguments(definition.generics(), &impl_substitution, call);
            let source = origin::Fragment::call(
                &name,
                arguments
                    .iter()
                    .map(ParsedExpr::rendered_source)
                    .chain(witnesses),
            );
            return Ok(self.operator_expr(source, output, call));
        }
        let dispatcher = if trait_arguments.is_empty() {
            static_dispatcher_name(trait_name, &function.name.text)
        } else {
            let placeholder = static_instance_placeholder(
                trait_name,
                &function.name.text,
                self.pending_instances.len(),
            );
            self.pending_instances.push((
                placeholder.clone(),
                trait_name.clone(),
                function.name.text.clone(),
                trait_arguments.into_boxed_slice(),
                call,
                true,
                self_ty.clone(),
            ));
            placeholder
        };
        // Every impl copies the `&mut` parameters the trait's signature
        // has, so the dispatcher gives back what the one it runs does.
        let copied = copied_parameters(
            &function.parameters,
            None,
            function.formatter.as_ref(),
            function.body.asynchronous,
        );
        let places = self.mutable_arguments(&arguments, copied.iter().copied())?;
        self.move_copied_in(&mut arguments, &copied);
        let source = origin::Fragment::call(
            &dispatcher,
            std::iter::once(witness).chain(arguments.iter().map(ParsedExpr::rendered_source)),
        );
        let source = self.copied_call(source, &places)?;
        Ok(self.operator_expr(source, output, call))
    }

    /// The impl of the trait function `function` (one without `self`) whose
    /// Self type is `self_ty`, when `self_ty` is one type and the trait has
    /// no parameters of its own: `T::hash_slice(..)` in an instance whose
    /// `T` is `Option<u8>` runs `Option<T>`'s impl at `u8`, as rustc's
    /// monomorphised call does.
    fn concrete_impl_function(
        &mut self,
        self_ty: &Ty,
        trait_name: &ImmutableString,
        function: &item::Function,
    ) -> Option<method::Definition> {
        let resolved = self.inference.resolve(self_ty);
        if !super::instance::concrete(&resolved)
            || self
                .models
                .traits
                .get(trait_name)
                .is_none_or(|(_, declared)| !declared.generics.is_empty())
        {
            return None;
        }
        let owner = owner_id(&resolved)?;
        let definitions = self
            .models
            .trait_functions(owner, &function.name.text)?
            .iter()
            .filter(|definition| definition.trait_name() == Some(trait_name))
            .cloned()
            .collect::<Vec<_>>();
        self.fitting_impl(definitions, &resolved)
    }

    /// Whether `member` is a function without `self` of the std trait
    /// `trait_name` whose impls rawr reads from std's text
    /// (`std_trait::has_impls`): `<u8 as Hash>::hash_slice` is the impl's,
    /// called as a program trait's function is.
    pub(super) fn read_std_function(&self, trait_name: &str, member: &str) -> bool {
        self.models
            .traits
            .get(trait_name)
            .is_some_and(|(_, declared)| {
                declared.std.is_some_and(rawr_resolve::std_trait::has_impls)
                    && declared.functions.iter().any(|function| {
                        function.name.text.as_str() == member && function.receiver.is_none()
                    })
            })
    }

    /// Whether `name` is a crate trait a qualified call can name: one the
    /// crate declares, not a std trait Rawr provides itself.
    pub(super) fn ufcs_trait(&self, name: &str) -> bool {
        self.models
            .traits
            .get(name)
            .is_some_and(|(_, declared)| declared.name.span != Span::NONE)
            && !self.models.runs(name)
    }

    /// A function's turbofish ahead, `::<A, B>`, as its tokens, taken from
    /// the input. `None`, taking nothing, when none is ahead.
    fn take_turbofish_tokens(&mut self) -> Option<Vec<(Token, Position)>> {
        if !matches!(self.peek(), Token::DoubleColon) || self.peek_second() != Token::LessThan {
            return None;
        }
        let mut tokens = vec![self.next()];
        let mut depth = 0_usize;
        loop {
            let (token, position) = self.next();
            depth = match token {
                Token::LessThan => depth + 1,
                Token::GreaterThan => depth.saturating_sub(1),
                Token::RightShift => depth.saturating_sub(2),
                Token::EOF => 0,
                _ => depth,
            };
            tokens.push((token, position));
            if depth == 0 {
                return Some(tokens);
            }
        }
    }

    /// `<A, B>` after a trait's name in a qualified path.
    pub(super) fn parse_trait_path_arguments(&mut self) -> Result<Vec<Ty>, Error> {
        self.expect(Token::LessThan, "'<' before a trait's arguments")?;
        let mut types = vec![self.parse_local_argument()?];
        while matches!(self.peek(), Token::Comma) {
            self.next();
            if matches!(self.peek(), Token::GreaterThan | Token::RightShift) {
                break;
            }
            types.push(self.parse_local_argument()?);
        }
        self.expect_close_angle("'>' after a trait's arguments")?;
        Ok(types)
    }

    /// `Default::default`, `Iterator::next`, `std::cmp::max`: a std trait's
    /// function, or a free function of `std::cmp`, by path, after its first
    /// segment `first`, with the number of tokens up to its arguments, as
    /// std's table resolves it through the module's `use`s and the prelude
    /// (D711 step 2). A trait the crate declares itself is its own
    /// (`parse_trait_path_call`).
    pub(super) fn std_trait_path(
        &self,
        first: &str,
    ) -> Option<(&'static str, &'static str, usize)> {
        let mut ahead = self.input.clone();
        let mut segments = vec![ImmutableString::from(first)];
        let mut turbofish = false;
        while matches!(ahead.peek(), Some((Token::DoubleColon, _))) {
            ahead.next();
            match ahead.next() {
                Some((Token::Identifier(name), _)) => segments.push((*name).as_str().into()),
                // `Iterator::sum::<i64>(it)`: the function's turbofish, which
                // `parse_std_trait_call` reads.
                Some((Token::LessThan, _)) if segments.len() > 1 => {
                    turbofish = true;
                    break;
                }
                _ => return None,
            }
        }
        let called = turbofish || matches!(ahead.peek(), Some((Token::LeftParen | Token::Unit, _)));
        if segments.len() < 2 {
            return None;
        }
        let qualified = self.std_spelling(&segments)?;
        let parts = qualified.split("::").collect::<Vec<_>>();
        // Whether it is a value when not called: a method, or a function
        // of `std::cmp`.
        let (trait_name, member, valued) = match rawr_runtime::std_table::resolve(
            &parts,
            rawr_runtime::std_table::Namespace::Value,
        )
        .ok()?
        {
            // `std::cmp::max(a, b)`: a free function of `std::cmp`.
            rawr_runtime::std_table::Resolved::Path(path)
                if path.kind == "fn" && path.definition.starts_with("core::cmp::") =>
            {
                ("cmp", path.definition.rsplit("::").next()?, true)
            }
            rawr_runtime::std_table::Resolved::Member {
                owner,
                member: Some(member),
            } if owner.kind == "trait"
                && owner.stability == rawr_runtime::std_table::Stability::Stable
                && member.kind == "assoc-fn"
                && member.stability == rawr_runtime::std_table::Stability::Stable =>
            {
                (
                    rawr_resolve::std_trait::known(owner.definition),
                    member.name(),
                    member.receiver().is_some(),
                )
            }
            _ => return None,
        };
        // `Iterator::count`, `From::from` as a value is a closure
        // (`parse_std_trait_call`).
        if !called && !valued && !matches!(trait_name, "From" | "Into" | "Clone" | "ToString") {
            return None;
        }
        if self
            .models
            .traits
            .get(trait_name)
            .is_some_and(|(_, declared)| declared.name.span != Span::NONE)
        {
            return None;
        }
        Some((trait_name, member, 2 * (segments.len() - 1)))
    }

    /// The std path a body's path `segments` spells: its first segment
    /// through its `use`, else a root of std's or a name of the prelude,
    /// then the rest: `Iterator::next` is
    /// `std::prelude::rust_2024::Iterator::next`, and `io::Write` after
    /// `use std::io;` is `std::io::Write`.
    fn std_spelling(&self, segments: &[ImmutableString]) -> Option<String> {
        let (first, rest) = segments.split_first()?;
        let binding = self
            .models
            .import(first)
            .map(|binding| binding.qualified.as_str());
        let mut qualified = match binding {
            // `use std::io;` binds the facade's module, which is std's.
            Some(binding) => match binding.strip_prefix(rawr_runtime::std_facade::ROOT) {
                Some(rest) if rest.is_empty() || rest.starts_with("::") => format!("std{rest}"),
                _ => binding.to_owned(),
            },
            None if rawr_runtime::std_table::is_root(first) => first.to_string(),
            None => rawr_runtime::std_table::prelude("2024")
                .find(|path| path.path.rsplit("::").next() == Some(first.as_str()))?
                .path
                .to_owned(),
        };
        for segment in rest {
            qualified.push_str("::");
            qualified.push_str(segment);
        }
        Some(qualified)
    }

    /// The stable std trait a body's path `segments` names (`io::Write`,
    /// `Write` after `use std::io::Write;`), as std's table resolves it
    /// through the module's `use`s and the prelude: its definition.
    pub(super) fn written_std_trait(&self, segments: &[ImmutableString]) -> Option<&'static str> {
        rawr_runtime::std_table::stable_trait(&self.std_spelling(segments)?)
    }

    /// The std trait `trait_name`'s function `member`, as std's table
    /// declares it.
    pub(super) fn std_trait_function(
        &self,
        trait_name: &str,
        member: &str,
    ) -> Option<rawr_runtime::std_table::Item> {
        let uses = self
            .models
            .import(trait_name)
            .map(|binding| (trait_name, binding.qualified.as_str()));
        let definition = rawr_resolve::std_trait::named(trait_name, uses)
            .or_else(|| rawr_resolve::std_trait::anywhere(trait_name))?;
        let member = rawr_runtime::std_table::item(&format!("{definition}::{member}"))?;
        (member.kind == "assoc-fn").then_some(member)
    }

    /// `Trait::f(arguments)` through a std or prelude trait, once the
    /// path up to `f` is read, as Rust resolves it: `Default::default()`
    /// takes its type from the expected type, and the others are the
    /// method call or operator they name (`From::from(x)` and
    /// `Into::into(x)` are `x.into()`).
    pub(super) fn parse_std_trait_call(
        &mut self,
        trait_name: &str,
        member: &str,
        start: Position,
    ) -> Result<ParsedExpr, Error> {
        // `Iterator::sum::<i64>(it)`: the turbofish goes to the method call
        // the trait's function is.
        let mut turbofish = self.take_turbofish_tokens();
        // `.map(From::from)`, `ToString::to_string` as a value: the closure
        // `|value| value.into()` (or the method named).
        if !matches!(self.peek(), Token::LeftParen | Token::Unit)
            && matches!(trait_name, "From" | "Into" | "Clone" | "ToString")
        {
            let at = start;
            let argument = || (Token::Identifier(Box::new("__rawr_trait_value".into())), at);
            let method = if matches!(trait_name, "From" | "Into") {
                "into"
            } else {
                member
            };
            self.splice_tokens(vec![
                argument(),
                (Token::Pipe, at),
                argument(),
                (Token::Period, at),
                (Token::Identifier(Box::new(method.into())), at),
                (Token::Unit, at),
            ]);
            return self.parse_closure(Token::Pipe, point_span(at), false);
        }
        // `.fold(0, std::cmp::max)`: the closure that calls it.
        if trait_name == "cmp"
            && !matches!(self.peek(), Token::LeftParen | Token::Unit)
            && let Some(function) = rawr_runtime::std_table::item(&format!("core::cmp::{member}"))
            && let Some(declared) = rawr_runtime::std_table::Declared::parse(function.declaration())
        {
            let arity = rawr_runtime::std_table::split_list(declared.inputs).len();
            return self.function_value_closure(
                &format!("std::cmp::{member}"),
                arity,
                None,
                point_span(start),
            );
        }
        // `.map(Iterator::count)`, `.max_by(Ord::cmp)`: the closure that
        // calls the method on its first input, which takes `self` as the
        // trait declares it.
        if !matches!(self.peek(), Token::LeftParen | Token::Unit)
            && let Some(function) = self.std_trait_function(trait_name, member)
            && let Some(mode) = std_method::mode_of(&function)
            && let Some(declared) = rawr_runtime::std_table::Declared::parse(function.declaration())
        {
            let own = self.inference.fresh();
            let receiver = match mode {
                receiver::Mode::Owned => own,
                mode => Ty::Reference {
                    mutable: mode == receiver::Mode::Mutable,
                    target: Box::new(own),
                },
            };
            let count = rawr_runtime::std_table::split_list(declared.inputs).len();
            let inputs = std::iter::once(receiver)
                .chain((1..count).map(|_| self.inference.fresh()))
                .collect();
            let at = point_span(start);
            return self.method_value(member.into(), inputs, at, at);
        }
        let (arguments, close) = self.take_argument_tokens()?;
        let call = span(start, close);
        let found = argument_count(&arguments);
        let expects = |count: usize| {
            Error::argument_count(
                Callee::AssociatedFunction,
                rawr_resolve::Qualified(trait_name, member).to_string(),
                count,
                found,
                call,
            )
        };
        // A turbofish only a method call takes.
        let turbofish_not_yet = || Error::NotYet {
            path: format!("{}::<..>", rawr_resolve::Qualified(trait_name, member)).into(),
            reference: call,
        };
        if turbofish.is_some() && matches!(trait_name, "Default" | "cmp") {
            return Err(turbofish_not_yet());
        }
        if trait_name == "Default" {
            if !arguments.is_empty() {
                return Err(expects(0));
            }
            // The type is the expected one, fixed by inference: the default
            // is written once it is known.
            let ty = self.inference.fresh();
            let placeholder = self.pending_default(ty.clone(), call);
            return Ok(self.operator_expr(placeholder, ty, call));
        }
        if arguments.is_empty() {
            return Err(expects(1));
        }
        let identifier = |name: &str| Token::Identifier(Box::new(name.into()));
        let mut tokens = vec![(Token::LeftParen, start)];
        match (trait_name, member) {
            // `x.into()`, `x.clone()`, `x.to_string()`: the receiver as
            // written, its `&` dropped (`Clone::clone(&x)` is `x.clone()`).
            ("From", "from")
            | ("Into", "into")
            | ("Clone", "clone")
            | ("ToString", "to_string") => {
                let (receiver, rest) = split_first_argument(arguments);
                if !rest.is_empty() {
                    return Err(expects(1));
                }
                let receiver = if matches!(trait_name, "From" | "Into") {
                    receiver
                } else {
                    without_reference(receiver)
                };
                let method = if matches!(trait_name, "From" | "Into") {
                    "into"
                } else {
                    member
                };
                tokens.extend(receiver);
                tokens.extend([
                    (Token::RightParen, close),
                    (Token::Period, close),
                    (identifier(method), close),
                    (Token::Unit, close),
                ]);
            }
            // `std::cmp::max_by_key(a, b, f)` and kin: the iterator's own
            // over `[a, b]`, which keeps the same one on a tie (the second
            // for a max, the first for a min).
            ("cmp", "max_by" | "min_by" | "max_by_key" | "min_by_key") => {
                let (left, rest) = split_first_argument(arguments);
                let (right, rest) = split_first_argument(rest);
                let (function, extra) = split_first_argument(rest);
                if function.is_empty() || !extra.is_empty() {
                    return Err(expects(3));
                }
                let text = format!(
                    "vec![__rawr_left, __rawr_right].into_iter().{member}(__rawr_function).unwrap()"
                );
                let tokens = template_tokens(
                    &text,
                    &[
                        ("__rawr_left", left),
                        ("__rawr_right", right),
                        ("__rawr_function", function),
                    ],
                    start,
                );
                self.splice_tokens(tokens);
                return self.parse_primary();
            }
            // `Ord::max(a, b)` and `std::cmp::max(a, b)` are `a.max(b)`.
            ("Ord", "min" | "max" | "clamp") | ("cmp", _) => {
                let (left, right) = split_first_argument(arguments);
                if right.is_empty() {
                    return Err(expects(if member == "clamp" { 3 } else { 2 }));
                }
                tokens.extend(left);
                tokens.extend([
                    (Token::RightParen, close),
                    (Token::Period, close),
                    (identifier(member), close),
                    (Token::LeftParen, close),
                ]);
                tokens.extend(right);
                tokens.push((Token::RightParen, close));
            }
            // `Ord::cmp(&a, &b)` is `a.cmp(&b)`.
            ("Ord", _) | ("PartialOrd", "partial_cmp") => {
                let (left, right) = split_first_argument(arguments);
                let (right, extra) = split_first_argument(right);
                if right.is_empty() || !extra.is_empty() {
                    return Err(expects(2));
                }
                tokens.extend(without_reference(left));
                tokens.extend([
                    (Token::RightParen, close),
                    (Token::Period, close),
                    (identifier(member), close),
                    (Token::LeftParen, close),
                ]);
                tokens.extend(right);
                tokens.push((Token::RightParen, close));
            }
            // `PartialEq::eq(&a, &b)` is `a == b`, and `PartialEq::eq(a, b)`
            // of two references is `*a == *b`: each argument is a `&Self`.
            ("PartialEq" | "PartialOrd", _) => {
                let (left, right) = split_first_argument(arguments);
                let (right, extra) = split_first_argument(right);
                if right.is_empty() || !extra.is_empty() {
                    return Err(expects(2));
                }
                let operator = match member {
                    "eq" => Token::EqualsTo,
                    "ne" => Token::NotEqualsTo,
                    "lt" => Token::LessThan,
                    "le" => Token::LessThanEqualsTo,
                    "gt" => Token::GreaterThan,
                    _ => Token::GreaterThanEqualsTo,
                };
                tokens.push((Token::LeftParen, start));
                tokens.extend(referent(left));
                tokens.extend([
                    (Token::RightParen, close),
                    (operator, close),
                    (Token::LeftParen, close),
                ]);
                tokens.extend(referent(right));
                tokens.extend([(Token::RightParen, close), (Token::RightParen, close)]);
            }
            // `FromStr::from_str(s)` is `s.parse()`, which is std's own
            // `FromStr` lookup by the expected type.
            ("FromStr", "from_str") => {
                let (text, extra) = split_first_argument(arguments);
                if !extra.is_empty() {
                    return Err(expects(1));
                }
                tokens.extend(text);
                tokens.extend([
                    (Token::RightParen, close),
                    (Token::Period, close),
                    (identifier("parse"), close),
                    (Token::Unit, close),
                ]);
            }
            // `fmt::Display::fmt(&self.0, f)` in a `fmt` body writes the
            // value into its formatter: `write!(f, "{}", self.0)`.
            ("Display" | "Debug", "fmt") => {
                let (value, formatter) = split_first_argument(arguments);
                let (formatter, extra) = split_first_argument(formatter);
                if formatter.is_empty() || !extra.is_empty() {
                    return Err(expects(2));
                }
                if self.formatter.is_none() {
                    return Err(Error::UnsupportedNominalSyntax {
                        construct: format!(
                            "`{trait_name}::fmt` outside a `Display` or `Debug` `fmt` body"
                        )
                        .into(),
                        source: call,
                    });
                }
                let template = if trait_name == "Debug" {
                    "{:?}"
                } else {
                    self.forward_spec = true;
                    "{}"
                };
                tokens = vec![
                    (identifier("write"), start),
                    (Token::Bang, start),
                    (Token::LeftParen, start),
                ];
                tokens.extend(formatter);
                tokens.extend([
                    (Token::Comma, close),
                    (Token::StringConstant(Box::new(template.into())), close),
                    (Token::Comma, close),
                ]);
                tokens.extend(without_reference(value));
                tokens.push((Token::RightParen, close));
            }
            // An operator trait's function is its operator, as std's impls
            // for the primitives are: `Add::add(a, b)` is `a + b`.
            _ if let Some(text) = operator_template(trait_name, member) => {
                let (left, rest) = split_first_argument(arguments);
                let (right, extra) = split_first_argument(rest);
                let unary = !text.contains("__rawr_right");
                if right.is_empty() != unary || !extra.is_empty() {
                    return Err(expects(if unary { 1 } else { 2 }));
                }
                let tokens = template_tokens(
                    &text,
                    &[("__rawr_left", left), ("__rawr_right", right)],
                    start,
                );
                self.splice_tokens(tokens);
                return self.parse_primary();
            }
            // A function without `self` whose `Self` the expected type
            // gives is the std method whose body calls it, on its first
            // argument: `Sum::sum(it)` is `it.sum()`.
            _ if let Some(text) = calling_method(trait_name, member) => {
                let (first, extra) = split_first_argument(arguments);
                if !extra.is_empty() {
                    return Err(expects(1));
                }
                if turbofish.is_some() {
                    return Err(turbofish_not_yet());
                }
                let tokens = template_tokens(text, &[("__rawr_value", first)], start);
                self.splice_tokens(tokens);
                return self.parse_primary();
            }
            // Any other trait function that takes `self` is the method call
            // on its first argument, which method lookup resolves as Rust's
            // does: `Iterator::next(&mut it)` is `it.next()`,
            // `Clone::clone_from(&mut a, &b)` is `a.clone_from(&b)`.
            _ => match self.std_receiver(trait_name, member) {
                Some(Some(receiver)) => {
                    let (first, rest) = split_first_argument(arguments);
                    let receiver = self.path_receiver(first, receiver);
                    let method = method_call_tokens(member, turbofish.take(), rest, close);
                    return self.parse_path_method_call(receiver, method, None, call);
                }
                // An associated function rawr has no lookup for yet.
                Some(None) => {
                    return Err(Error::NotYet {
                        path: rawr_resolve::Qualified(trait_name, member)
                            .to_string()
                            .into(),
                        reference: call,
                    });
                }
                None => {
                    return Err(Error::UnknownMember {
                        owner: trait_name.into(),
                        member: member.into(),
                        reference: call,
                    });
                }
            },
        }
        if turbofish.is_some() {
            return Err(turbofish_not_yet());
        }
        self.splice_tokens(tokens);
        self.parse_primary()
    }

    /// `<T as Clone>::clone(&x)`, `<T as Ord>::cmp(&a, &b)` and the other
    /// std traits' functions for a written `Self`: the first argument,
    /// through its references, has type `T`; then the call as
    /// `parse_std_trait_call` reads it, on that argument bound once as a
    /// `T`.
    pub(super) fn parse_self_typed_std_call(
        &mut self,
        trait_name: &str,
        member: &str,
        self_ty: Ty,
        start: Position,
    ) -> Result<ParsedExpr, Error> {
        let (arguments, close) = self.take_argument_tokens()?;
        let (receiver, rest) = split_first_argument(arguments);
        if receiver.is_empty() {
            return Err(Error::InvalidMethodCall {
                owner: trait_name.into(),
                method: member.into(),
                reason: "expects a `self` argument".into(),
                call: span(start, close),
            });
        }
        // A `&mut self` method changes the place its receiver borrows:
        // `<C as Iterator>::next(&mut c)` is `c.next()` on a `C`.
        if let Some(Some("&mut self")) = self.std_receiver(trait_name, member) {
            let receiver = self.path_receiver(receiver, "&mut self");
            let method = method_call_tokens(member, None, rest, close);
            let call = span(start, close);
            return self.parse_path_method_call(receiver, method, Some(&self_ty), call);
        }
        let mut tokens = vec![(Token::LeftParen, start)];
        tokens.extend(receiver);
        tokens.push((Token::RightParen, close));
        self.splice_tokens(tokens);
        let (value, actual) = self.parse_self_typed_receiver(&self_ty)?;
        // References are the value at runtime; the call reads it as `Self`.
        let name = self.temporary("self");
        self.bindings.insert(
            name.as_str().into(),
            Binding {
                ty: actual,
                mutable: false,
                available: true,
                declaration: value.span,
                kind: BindingKind::Local,
            },
        );
        // A `&self` function takes the value lent, as Rust's call lends
        // it: `<P as PartialEq>::eq(a, b)` is `PartialEq::eq(&self, b)`.
        let mut tokens = vec![(Token::LeftParen, start)];
        if let Some(Some("&self")) = self.std_receiver(trait_name, member) {
            tokens.push((Token::Ampersand, start));
        }
        tokens.push((Token::Identifier(Box::new(name.as_str().into())), start));
        if !rest.is_empty() {
            tokens.push((Token::Comma, close));
            tokens.extend(rest);
        }
        tokens.push((Token::RightParen, close));
        self.splice_tokens(tokens);
        let call = self.parse_std_trait_call(trait_name, member, start);
        self.bindings.remove(name.as_str());
        let call = call?;
        let mut source = origin::Fragment::plain(format!("{{ let {name} = "));
        source.push(value.rendered_source());
        source.push_text("; ");
        source.push(call.rendered_source());
        source.push_text(" }");
        Ok(self.operator_expr(source.surrounded("(", ")"), call.ty, span(start, close)))
    }

    /// The first argument `tokens` of a path call, as a method that takes
    /// its receiver as `mode` says (`&mut self`) is called on it.
    fn path_receiver(&self, tokens: Vec<(Token, Position)>, mode: &str) -> PathReceiver {
        let written = match (tokens.first(), tokens.last()) {
            (Some((_, first)), Some((_, last))) => self.expression_span(span(*first, *last)),
            _ => Span::NONE,
        };
        let tokens = if mode == "self" {
            tokens
        } else {
            without_borrow(tokens)
        };
        PathReceiver { tokens, written }
    }

    /// The path call `call` as the method call on its receiver that the
    /// tokens `method` write (`Iterator::next(&mut c)` is `c.next()`), the
    /// receiver's type the written `Self` through its references when
    /// `self_ty` is one. The receiver is where it is written, so its
    /// borrow is what rustc's E0596 marks.
    fn parse_path_method_call(
        &mut self,
        receiver: PathReceiver,
        method: Vec<(Token, Position)>,
        self_ty: Option<&Ty>,
        call: Span,
    ) -> Result<ParsedExpr, Error> {
        let mut tokens = vec![(Token::LeftParen, receiver.written.start())];
        tokens.extend(receiver.tokens);
        tokens.push((Token::RightParen, receiver.written.end()));
        tokens.extend(method);
        // The `;` ends the postfix the call is, before what follows it.
        tokens.push((Token::SemiColon, call.end()));
        self.splice_tokens(tokens);
        let value = match self_ty {
            Some(self_ty) => self.parse_self_typed_receiver(self_ty)?.0,
            None => self.parse_primary()?,
        };
        let mut value = postfix::parse_postfix_of(self, value)?;
        self.expect(Token::SemiColon, "the end of a path's method call")?;
        value.span = call;
        Ok(value)
    }

    /// The receiver of a `<T as Trait>::f(..)` call the next tokens write,
    /// which has type `T` through its references, and that type.
    fn parse_self_typed_receiver(&mut self, self_ty: &Ty) -> Result<(ParsedExpr, Ty), Error> {
        let value = self.parse_primary()?;
        let mut actual = self.inference.resolve(&value.ty);
        // `<&[u8] as Read>::read(&mut s, ..)` keeps the reference the
        // written `Self` is.
        let referenced = matches!(self.inference.resolve(self_ty), Ty::Reference { .. });
        while let Ty::Reference { target, .. } = &actual
            && !(referenced && self.unifies(self_ty, &actual))
        {
            actual = self.inference.resolve(target);
        }
        self.require_type(self_ty, &actual, value.span)?;
        Ok((value, actual))
    }

    /// `<T as Default>::default()`, `<T as From<S>>::from(x)`,
    /// `Into::<T>::into(x)` once `::` is read: the std trait's function as
    /// `parse_std_trait_call` reads it, with the written types as `let`
    /// annotations coerce: the value is `T`, and `x` is `S` (`From`) or the
    /// written `Self` (`Into`).
    pub(super) fn parse_typed_std_trait_call(
        &mut self,
        trait_name: &'static str,
        self_ty: Option<Ty>,
        explicit: Option<Vec<Ty>>,
        start: Position,
    ) -> Result<ParsedExpr, Error> {
        let (member, member_span) = self.expect_member_name()?;
        let Some(member) = rawr_resolve::std_trait::anywhere(trait_name)
            .and_then(|definition| {
                rawr_runtime::std_table::item(&format!("{definition}::{member}"))
            })
            .filter(|found| found.kind == "assoc-fn")
            .map(|found| found.name())
        else {
            return Err(Error::UnknownMember {
                owner: trait_name.into(),
                member,
                reference: member_span,
            });
        };
        // `<T as Default>::default` named as a value, as
        // `boot(<i64 as Default>::default)` passes it: the closure that
        // calls it, whose output is `T`.
        if trait_name == "Default" && !matches!(self.peek(), Token::LeftParen | Token::Unit) {
            let path = ["std", "default", "Default", "default"];
            let mut tokens = vec![(Token::Or, member_span.start())];
            for (index, segment) in path.into_iter().enumerate() {
                if index > 0 {
                    tokens.push((Token::DoubleColon, member_span.start()));
                }
                tokens.push((
                    Token::Identifier(Box::new(segment.into())),
                    member_span.start(),
                ));
            }
            tokens.push((Token::Unit, member_span.start()));
            self.splice_tokens(tokens);
            let mut value = self.parse_primary()?;
            if let (Some(self_ty), Ty::FnItem { output, .. }) =
                (&self_ty, self.inference.resolve(&value.ty))
            {
                self.unify_type(self_ty, &output);
            }
            value.span = span(start, member_span.end());
            return Ok(value);
        }
        let mut explicit = explicit.unwrap_or_default();
        // The trait's type parameters as std declares them: `From<T>`'s
        // one, and `PartialOrd<Rhs = Self>`'s, which
        // `<Level as PartialOrd<LevelFilter>>::le` gives.
        let arity = rawr_resolve::std_trait::anywhere(trait_name)
            .and_then(rawr_runtime::std_table::item)
            .map_or(0, |definition| {
                definition
                    .generics()
                    .filter(|parameter| {
                        parameter.kind == rawr_runtime::std_table::ParameterKind::Type
                    })
                    .count()
            });
        if !explicit.is_empty() && explicit.len() != arity {
            return Err(Error::InvalidTypeArguments {
                ty: trait_name.into(),
                expected: arity,
                actual: explicit.len(),
                reference: member_span,
            });
        }
        let argument = explicit.pop();
        // A fallible conversion's value is a `Result` of its target, with
        // the error its impl gives.
        let fallible = |this: &mut Self, target: Option<Ty>| {
            target.map(|target| Ty::Result(Box::new(target), Box::new(this.inference.fresh())))
        };
        let (source, target) = match trait_name {
            "Default" => (None, self_ty),
            "From" => (argument, self_ty),
            "Into" => (self_ty, argument),
            "TryFrom" => (argument, fallible(self, self_ty)),
            "TryInto" => {
                let target = fallible(self, argument);
                (self_ty, target)
            }
            // `<i64 as FromStr>::from_str(s)`: the parse into `Self`.
            "FromStr" => (None, fallible(self, self_ty)),
            _ => {
                return match self_ty {
                    Some(self_ty) => {
                        self.parse_self_typed_std_call(trait_name, member, self_ty, start)
                    }
                    None => self.parse_std_trait_call(trait_name, member, start),
                };
            }
        };
        let conversion = if matches!(trait_name, "TryFrom" | "TryInto") {
            "try_into"
        } else {
            "into"
        };
        let mut value = if trait_name == "Default" {
            self.parse_std_trait_call(trait_name, member, start)?
        } else if trait_name == "FromStr" {
            // The call and its postfix up to a `;` that stops the loop, so
            // the target is the parse's.
            let (arguments, close) = self.take_argument_tokens()?;
            let mut tokens = vec![(Token::LeftParen, start)];
            tokens.extend(arguments);
            tokens.extend([(Token::RightParen, close), (Token::SemiColon, close)]);
            self.splice_tokens(tokens);
            let call = self.parse_std_trait_call(trait_name, member, start)?;
            let mut value = postfix::parse_postfix_of(self, call)?;
            self.expect(Token::SemiColon, "the end of a qualified parse")?;
            value.span = span(start, close);
            value
        } else {
            // `x` as written, coerced to its type, then `.into()`, ended by
            // a `;` that stops the postfix loop.
            let (arguments, close) = self.take_argument_tokens()?;
            let found = argument_count(&arguments);
            let (argument, rest) = split_first_argument(arguments);
            if argument.is_empty() || !rest.is_empty() {
                return Err(Error::argument_count(
                    Callee::AssociatedFunction,
                    rawr_resolve::Qualified(trait_name, member).to_string(),
                    1,
                    found,
                    span(start, close),
                ));
            }
            let mut tokens = vec![(Token::LeftParen, start)];
            tokens.extend(argument);
            tokens.push((Token::RightParen, close));
            self.splice_tokens(tokens);
            let mut argument = self.parse_primary()?;
            if let Some(source) = &source {
                self.coerce_expr(source, &mut argument)?;
            }
            let call = span(start, close);
            if let Some(target) = &target
                && conversion == "into"
                && let Some((items, owner)) = self.text_from_target(&argument.ty, target, call)?
            {
                self.move_local(&mut argument)?;
                let mut value = self.call_host_function(&items, owner, vec![argument], call)?;
                self.coerce_expr(target, &mut value)?;
                return Ok(value);
            }
            self.splice_tokens(vec![
                (Token::Period, close),
                (Token::Identifier(Box::new(conversion.into())), close),
                (Token::Unit, close),
                (Token::SemiColon, close),
            ]);
            let mut value = postfix::parse_postfix_of(self, argument)?;
            self.expect(Token::SemiColon, "the end of a qualified conversion")?;
            value.span = span(start, close);
            value
        };
        if let Some(target) = &target {
            self.coerce_expr(target, &mut value)?;
        }
        Ok(value)
    }

    /// The crate trait a path names through a `use`, by its path in the
    /// facades: `natives::looks::Base` for `looks::Base` after `use
    /// natives::looks;`, whether or not a function shares the module's
    /// name, or for `Base` after `use natives::looks::Base;`.
    #[cfg(feature = "rust-import")]
    pub(super) fn crate_trait_path(&self, written: &[ImmutableString]) -> Option<String> {
        let (first, rest) = written.split_first()?;
        let binding = self.models.import(first)?;
        let root = binding.qualified.split("::").next().unwrap_or_default();
        // A module with a function of its name, as iced_widget's
        // `text_input` beside its helper `text_input`, is a module too.
        let module = matches!(
            binding.target,
            item::Import::Module | item::Import::ModuleItem { .. }
        );
        if !module
            || rawr_runtime::std_table::is_root(root)
            || root == rawr_runtime::std_facade::ROOT
        {
            return None;
        }
        let path = std::iter::once(binding.qualified.as_str())
            .chain(rest.iter().map(ImmutableString::as_str))
            .collect::<Vec<_>>()
            .join("::");
        let parsed = rawr_runtime::host::path::Path::parse(&path).ok()?;
        self.models.host.trait_header(&parsed)?;
        Some(path)
    }

    /// The path of the crate trait a qualified call names: the path
    /// `written` names, when it has more than one segment and names a crate
    /// trait (`crate_trait_path`), else the module `trait_name` imports.
    #[cfg(feature = "rust-import")]
    fn written_crate_trait(
        &self,
        trait_name: &ImmutableString,
        written: &[ImmutableString],
    ) -> Option<String> {
        if written.len() > 1
            && let Some(path) = self.crate_trait_path(written)
        {
            return Some(path);
        }
        self.models
            .import(trait_name)
            .filter(|binding| matches!(binding.target, item::Import::Module))
            .map(|binding| binding.qualified.to_string())
    }

    /// The member the next tokens call, as `default` of `::default(..)`
    /// or of `default(..)`, when a `(` follows it.
    #[cfg(feature = "rust-import")]
    pub(super) fn member_call_ahead(&self) -> Option<ImmutableString> {
        let mut ahead = self.input.clone();
        let mut next = ahead.next();
        if matches!(next, Some((Token::DoubleColon, _))) {
            next = ahead.next();
        }
        let Some((Token::Identifier(member), _)) = next else {
            return None;
        };
        matches!(ahead.next(), Some((Token::LeftParen | Token::Unit, _)))
            .then(|| ImmutableString::from(member.as_str()))
    }

    /// The function `<T as Trait>::f(..)` or `Trait::f(..)` calls, of the
    /// crate trait at `trait_path` whose `f` takes no `self`: the function
    /// of `Self`'s impl, as rustc selects it. `Self` is the written
    /// `self_ty`, else the type the call is expected to be. A crate type's
    /// is the function the facades hold at the type, and a program type's
    /// is its impl's. `None` when `Self` isn't known or its `f` takes
    /// `self`.
    #[cfg(feature = "rust-import")]
    pub(super) fn crate_trait_function(
        &mut self,
        self_ty: Option<&Ty>,
        trait_path: &str,
        member: &ImmutableString,
    ) -> Option<CrateTraitFunction> {
        let self_ty = match self_ty {
            Some(self_ty) => self.inference.resolve(self_ty),
            None => self.coercion_target()?,
        };
        match &self_ty {
            Ty::Host { proof, .. } => {
                // The trait's member at `Self`, as rustc resolves a path that
                // names the trait: among the type's members, only those of
                // the impl of that trait, never another trait's member of
                // the same name, as `<Theme as container::Catalog>::default`
                // is never text's `Catalog::default` (#2698). The impl's
                // member is held below the type at the path of the crate
                // that defines the impl, whichever path of the type the
                // call spells. A type whose impl of the trait no facade
                // holds yet asks for the trait's member.
                let header = rawr_runtime::host::path::Path::parse(trait_path)
                    .ok()
                    .and_then(|path| self.models.host.trait_header(&path))
                    .map(|header| (header.identity(), header.parameters().len()));
                let trait_identity = header.map(|(identity, _)| identity);
                // The impl's where-clause holds at `Self`, as rustc proves
                // it before it selects the impl's member: fallback's
                // `svg::Renderer` impl needs `A: svg::Renderer`, which no
                // impl gives wgpu's renderer in a configuration without
                // svg, so neither its `draw_svg` nor its `measure_svg` is
                // bound there (D1159.1).
                if let Some((identity, parameters)) = header {
                    let arguments = (0..parameters)
                        .map(|_| self.inference.fresh())
                        .collect::<Vec<_>>();
                    let owner = self.models.host.type_owner(trait_path).cloned();
                    let checkpoint = self.inference.checkpoint();
                    let holds = self.bound_holds(&self_ty, identity, &arguments, owner.as_ref(), 0);
                    self.inference.rollback(checkpoint);
                    if !holds {
                        return Some(CrateTraitFunction::Unproven {
                            trait_path: trait_path.into(),
                        });
                    }
                }
                let of_trait = |items: &[rawr_runtime::host::item::Definition]| {
                    items
                        .iter()
                        .filter(|item| match trait_identity {
                            Some(identity) => item.trait_of() == Some(&identity),
                            None => true,
                        })
                        .cloned()
                        .collect::<Box<[_]>>()
                };
                let spelled = format!("{}::{member}", proof.definition.path());
                // Read only as far as a path has the member: a type
                // re-exported through many crates' hidden segments has
                // millions of paths, found only when read.
                let others =
                    proof
                        .definition
                        .identity()
                        .imported()
                        .into_iter()
                        .flat_map(|identity| {
                            self.models.host.imported_type_paths_anywhere(
                                identity,
                                rawr_runtime::host::Reach::Every,
                            )
                        });
                let (path, items) = std::iter::once(spelled.clone())
                    .chain(others.map(|other| format!("{other}::{member}")))
                    .find_map(|path| {
                        // Several impls' members of the name with the same
                        // inputs wait in a family for a call's evidence: the
                        // written trait is that evidence, as it picks one
                        // impl for rustc, as each widget's `Catalog`
                        // picks its own `default` of iced's `Theme`.
                        let items = match self.models.host_items(&path) {
                            Some(items) => of_trait(items),
                            None if trait_identity.is_some() => {
                                let items =
                                    of_trait(self.models.host.pending_family(&path)?.methods());
                                if items.len() != 1 {
                                    return None;
                                }
                                items
                            }
                            None => return None,
                        };
                        (!items.is_empty()).then_some((path, items))
                    })
                    .or_else(|| {
                        // No trait known: the type's own path, as before.
                        trait_identity.is_none().then(|| {
                            let items = self.models.host_items(&spelled)?;
                            Some((spelled.clone(), items.into()))
                        })?
                    })?;
                if items.iter().all(|item| {
                    matches!(
                        item.kind(),
                        rawr_runtime::host::item::Kind::AssociatedFunction
                    )
                }) {
                    return Some(CrateTraitFunction::Host {
                        dependency: self.models.item_owner(&path).cloned(),
                        items,
                    });
                }
                // A method of the trait's impl, as `<fallback::Renderer<A,
                // B> as core::Renderer>::fill_quad(renderer, ..)`: the
                // method on its first argument, through the trait the path
                // names, however the path spells it.
                (trait_identity.is_some()
                    && items
                        .iter()
                        .all(|item| matches!(item.kind(), rawr_runtime::host::item::Kind::Method)))
                .then(|| CrateTraitFunction::Method {
                    trait_path: trait_path.into(),
                })
            }
            Ty::Script(id, _) => {
                // The program's impl of this trait for the type, whose
                // function of the trait's name is the one its methods give.
                if !self.models.script_impls.iter().any(|implementation| {
                    implementation.path.as_str() == trait_path
                        && owner_id(&Ty::from_resolved(&implementation.owner)) == Some(*id)
                }) {
                    return None;
                }
                let trait_name = trait_path.rsplit("::").next().unwrap_or(trait_path);
                let definition = self
                    .models
                    .trait_functions(*id, member)?
                    .iter()
                    .find(|method| {
                        method.receiver().is_none()
                            && method
                                .trait_name()
                                .is_some_and(|name| name.rsplit("::").next() == Some(trait_name))
                    })?
                    .clone();
                Some(CrateTraitFunction::Script {
                    self_ty: self_ty.clone(),
                    definition: Box::new(definition),
                })
            }
            _ => None,
        }
    }

    /// The call of `function` (`crate_trait_function`), read from its
    /// `(`.
    #[cfg(feature = "rust-import")]
    pub(super) fn call_crate_trait_function(
        &mut self,
        function: CrateTraitFunction,
        member: ImmutableString,
        owner_span: Span,
        member_span: Span,
    ) -> Result<ParsedExpr, Error> {
        match function {
            CrateTraitFunction::Host { items, dependency } => self.parse_host_function_or_item(
                items,
                dependency,
                span(owner_span.start(), member_span.end()),
            ),
            CrateTraitFunction::Script {
                self_ty,
                definition,
            } => self.parse_owner_function(self_ty, *definition, owner_span, member, member_span),
            CrateTraitFunction::Unproven { trait_path } => Err(Error::InvalidHostOperation {
                item: format!("{trait_path}::{member}").into(),
                reason: format!(
                    "the impl of `{trait_path}` for this type doesn't hold here: its where-clause \
                     isn't met (E0599)"
                )
                .into(),
                operation: member_span,
            }),
            CrateTraitFunction::Method { trait_path } => {
                let tokens = self
                    .path_method_call(&member, member_span, Some(trait_path))
                    .ok_or(Error::UnsupportedNominalSyntax {
                        construct: format!(
                            "a call of the trait method `{member}` with no receiver"
                        )
                        .into(),
                        source: member_span,
                    })?;
                self.splice_tokens(tokens);
                self.parse_primary()
            }
        }
    }

    /// `Trait::f(receiver, ..)` and `<T as Trait>::f(..)` once `::` is
    /// read: the trait's function `f`, for `self_ty` when written, else for
    /// the receiver argument's type, as Rust resolves a fully qualified
    /// call. Inherent functions of the type are never candidates.
    pub(super) fn parse_trait_path_call(
        &mut self,
        self_ty: Option<Ty>,
        trait_name: ImmutableString,
        trait_span: Span,
        explicit: Option<Vec<Ty>>,
        start: Position,
    ) -> Result<ParsedExpr, Error> {
        self.parse_written_trait_path_call(self_ty, trait_name, &[], trait_span, explicit, start)
    }

    /// [`Self::parse_trait_path_call`] of the trait the path `written`
    /// names, `trait_name` its last segment: `<Self as text_input::Catalog>`
    /// names the module's trait, never another `Catalog` the scope knows,
    /// as rustc reads a qualified path.
    pub(super) fn parse_written_trait_path_call(
        &mut self,
        self_ty: Option<Ty>,
        trait_name: ImmutableString,
        written: &[ImmutableString],
        trait_span: Span,
        explicit: Option<Vec<Ty>>,
        start: Position,
    ) -> Result<ParsedExpr, Error> {
        #[cfg(not(feature = "rust-import"))]
        let _ = written;
        let (member, member_span) = self.expect_member_name()?;
        let ufcs = self.ufcs_trait(&trait_name) || self.read_std_function(&trait_name, &member);
        // `Trait::f::<T>(..)`: the function's own type arguments.
        let turbofish = if matches!(self.peek(), Token::DoubleColon)
            && matches!(self.peek_second(), Token::LessThan)
            && ufcs
        {
            self.next();
            self.next();
            Some(self.parse_turbofish_types()?)
        } else {
            None
        };
        // `<S::Error as Error>::custom(..)` of a type parameter native code
        // fills: the function of its opaque type (#593).
        #[cfg(feature = "rust-import")]
        if let Some(Ty::Host { proof, .. }) = self_ty.as_ref().map(|ty| self.inference.resolve(ty))
            && turbofish.is_none()
            && rawr_identity::opaque::declared(&proof.definition.path())
        {
            let owner = proof.definition.path().to_string();
            return self.opaque_function_call(&owner, &member, member_span);
        }
        // `<PlainText as Parser>::new(&settings)` of a crate type's impl
        // whose function the facades hold neither at the type nor as the
        // trait's method over its `Self`: the type's function to ask for,
        // as rustc selects the impl at the written type, never a method of
        // the first argument.
        #[cfg(feature = "rust-import")]
        if let Some(Ty::Host { proof, .. }) = self_ty.as_ref().map(|ty| self.inference.resolve(ty))
            && turbofish.is_none()
            && !ufcs
            && let Some(qualified) = self.written_crate_trait(&trait_name, written)
            && self
                .models
                .host_items(&format!("{qualified}::{member}"))
                .is_none()
        {
            let owner = proof.definition.path().to_string();
            // Only the impl of the written trait holds its member at the
            // type: another trait's member of the name is none (#2698).
            let trait_identity = rawr_runtime::host::path::Path::parse(&qualified)
                .ok()
                .and_then(|path| self.models.host.trait_header(&path))
                .map(|header| header.identity());
            let at_type = self
                .models
                .host_items(&format!("{owner}::{member}"))
                .is_some_and(|items| {
                    items.iter().any(|item| {
                        trait_identity.is_none_or(|identity| item.trait_of() == Some(&identity))
                    })
                });
            let held = at_type
                || self
                    .models
                    .host_items(&rawr_import_vocabulary::surface::member::path(
                        &qualified, &member,
                    ))
                    .is_some();
            if !held {
                // A provided function the impl leaves to the trait runs the
                // trait's own body at the written type (D1197.2).
                if let Some(self_ty) = self_ty.clone()
                    && let Some(called) =
                        self.provided_function_call(&self_ty, &qualified, &member, member_span)?
                {
                    return Ok(called);
                }
                // The trait's member at `Self` is asked for by the trait's
                // path, which names it whatever other trait's member the
                // type holds by the name, as rustc resolves the call.
                let owner = if trait_identity.is_some() && !at_type {
                    qualified
                } else {
                    owner
                };
                let error = Error::UnknownMember {
                    owner: owner.into(),
                    member,
                    reference: member_span,
                };
                return Err(self.native_miss(true, error));
            }
        }
        // `<Look as Tone>::tone` of a crate's trait a `use` names: the
        // method on its first input or argument, as `Tone::tone` is.
        if !ufcs
            && let Some(binding) = self.models.import(&trait_name).cloned()
            && matches!(binding.target, item::Import::Module)
            && self
                .models
                .host_items(&format!("{}::{member}", binding.qualified))
                .is_none()
        {
            if matches!(self.peek(), Token::LeftParen) {
                if let Some(tokens) =
                    self.path_method_call(&member, member_span, Some(binding.qualified.clone()))
                {
                    self.splice_tokens(tokens);
                    return self.parse_primary();
                }
            } else if !matches!(self.peek(), Token::Unit) {
                let arity = self
                    .closure_hint
                    .as_ref()
                    .map_or(1, |hint| hint.len().max(1));
                let mut inputs: Vec<Ty> = (0..arity).map(|_| self.inference.fresh()).collect();
                if let Some(self_ty) = self_ty {
                    // The written `Self` is the receiver's, through any
                    // reference the use gives it.
                    let given = self
                        .closure_hint
                        .as_ref()
                        .and_then(|hint| hint.first().cloned());
                    let receiver = match given.map(|given| self.inference.resolve(&given)) {
                        Some(Ty::Reference { mutable, .. }) => Ty::Reference {
                            mutable,
                            target: Box::new(self_ty),
                        },
                        _ => self_ty,
                    };
                    inputs[0] = receiver;
                }
                return self.method_value(member, inputs.into(), trait_span, member_span);
            }
        }
        if !ufcs {
            return Err(Error::UnsupportedNominalSyntax {
                construct: format!(
                    "a qualified call through `{trait_name}`, which is not a trait the crate \
                     declares"
                )
                .into(),
                source: trait_span,
            });
        }
        let function = self
            .models
            .traits
            .get(&trait_name)
            .and_then(|(_, declared)| {
                declared
                    .functions
                    .iter()
                    .find(|function| function.name.text == member)
                    .cloned()
            });
        let Some(function) = function else {
            return Err(Error::UnknownMember {
                owner: trait_name,
                member,
                reference: member_span,
            });
        };
        // `Trait::f` or `<T as Trait>::f` as a value: the closure
        // `|a, ..| Trait::f(a, ..)`, the receiver first.
        if let Some(receiver) = &function.receiver
            && !function.body.constant
            && !matches!(self.peek(), Token::LeftParen | Token::Unit)
        {
            let arity = function.parameters.len() + 1;
            let at = member_span.start();
            let parameter =
                |index: usize| Token::Identifier(Box::new(format!("__rawr_method{index}").into()));
            let mut tokens = Vec::new();
            for index in 0..arity {
                if index > 0 {
                    tokens.push((Token::Comma, at));
                }
                tokens.push((parameter(index), at));
            }
            tokens.push((Token::Pipe, at));
            tokens.push((
                Token::Identifier(Box::new(trait_name.as_str().into())),
                trait_span.start(),
            ));
            tokens.push((Token::DoubleColon, at));
            tokens.push((Token::Identifier(Box::new(member.as_str().into())), at));
            tokens.push((Token::LeftParen, at));
            for index in 0..arity {
                if index > 0 {
                    tokens.push((Token::Comma, at));
                }
                tokens.push((parameter(index), at));
            }
            tokens.push((Token::RightParen, at));
            // The written type is the receiver's, as Rust takes it.
            if let Some(self_ty) = self_ty {
                let receiver = match receiver {
                    rawr_runtime::item::Receiver::Shared(_) => Ty::Reference {
                        mutable: false,
                        target: Box::new(self_ty),
                    },
                    rawr_runtime::item::Receiver::Mutable(_) => Ty::Reference {
                        mutable: true,
                        target: Box::new(self_ty),
                    },
                    rawr_runtime::item::Receiver::Boxed { .. } => Ty::Boxed(Box::new(self_ty)),
                    _ => self_ty,
                };
                let mut hint = vec![receiver];
                hint.extend((1..arity).map(|_| self.inference.fresh()));
                self.closure_hint = Some(hint.into_boxed_slice());
            }
            self.splice_tokens(tokens);
            return self.parse_closure(Token::Pipe, span(start, member_span.end()), false);
        }
        // `<T as Trait>::f` as a value of a function without `self`, as
        // `boot(<i64 as Make>::make)` passes it: the closure `|a, ..| <T
        // as Trait>::f(a, ..)`, its `T` named by a parameter of the body's
        // own that stands for the written type.
        if function.receiver.is_none()
            && !function.body.constant
            && turbofish.is_none()
            && explicit.is_none()
            && !matches!(self.peek(), Token::LeftParen | Token::Unit)
            && let Some(self_ty) = &self_ty
        {
            let arity = function.parameters.len();
            let at = member_span.start();
            let written: ImmutableString =
                format!("__rawr_qualified_self_{}", self.trait_parameters.len()).into();
            self.trait_parameters
                .insert(written.clone(), self.inference.resolve(self_ty));
            let parameter = |index: usize| {
                Token::Identifier(Box::new(format!("__rawr_argument_{index}").into()))
            };
            let arguments = |tokens: &mut Vec<(Token, Position)>| {
                for index in 0..arity {
                    if index > 0 {
                        tokens.push((Token::Comma, at));
                    }
                    tokens.push((parameter(index), at));
                }
            };
            let mut tokens = Vec::new();
            if arity == 0 {
                tokens.push((Token::Or, at));
            } else {
                tokens.push((Token::Pipe, at));
                arguments(&mut tokens);
                tokens.push((Token::Pipe, at));
            }
            tokens.extend([
                (Token::LessThan, at),
                (Token::Identifier(Box::new(written.as_str().into())), at),
                (Token::As, at),
                (
                    Token::Identifier(Box::new(trait_name.as_str().into())),
                    trait_span.start(),
                ),
                (Token::GreaterThan, at),
                (Token::DoubleColon, at),
                (Token::Identifier(Box::new(member.as_str().into())), at),
            ]);
            if arity == 0 {
                tokens.push((Token::Unit, at));
            } else {
                tokens.push((Token::LeftParen, at));
                arguments(&mut tokens);
                tokens.push((Token::RightParen, at));
            }
            self.splice_tokens(tokens);
            let mut value = self.parse_primary()?;
            value.span = span(start, member_span.end());
            return Ok(value);
        }
        // `Trait::f(&mut x, ..)` of a `&mut self` function: the receiver
        // is the place `x`, which the call changes as `x.f(..)` does.
        let mut lent = false;
        if matches!(
            function.receiver,
            Some(rawr_runtime::item::Receiver::Mutable(_))
        ) && matches!(self.peek(), Token::LeftParen)
        {
            let mut ahead = self.input.clone();
            ahead.next();
            if matches!(ahead.next(), Some((Token::Ampersand, _)))
                && matches!(ahead.next(), Some((Token::Mut, _)))
            {
                let open = self.next();
                self.next();
                self.next();
                self.splice_tokens(vec![open]);
                lent = true;
            }
        }
        // `let e: E = Fail::fail("x")`: a function without `self` is for
        // the type its output gives the expected type, as rustc infers
        // `Self` there.
        let self_ty = match self_ty {
            None if function.receiver.is_none() => self.expected_self(&function),
            self_ty => self_ty,
        };
        let (mut arguments, end) = if function.body.constant {
            (Vec::new(), text_end(member_span.start(), &member))
        } else {
            // `<T as Tr>::update(&update, &mut state, m)` lends its `&mut`
            // arguments, as `update.update(&mut state, m)` does.
            self.parse_borrowing_arguments("qualified trait function arguments")?
        };
        let call = span(start, end);
        let missing = |this: &Self, ty: &Ty| Error::MissingCapability {
            owner: ty.name(&this.models),
            capability: trait_name.clone(),
            operation: call,
            derive: matches!(ty, Ty::Script(..)),
            declared: this.declared_name(ty),
            required_by: None,
            formatted: None,
            chain: rawr_resolve::Chain::default(),
        };
        let generic_trait = self
            .models
            .traits
            .get(&trait_name)
            .is_some_and(|(_, declared)| !declared.generics.is_empty());
        let Some(receiver_mode) = &function.receiver else {
            // `<T as Make>::make()`: the written type's witness picks the impl.
            let Some(self_ty) = self_ty else {
                return Err(Error::StdPath {
                    code: "E0790",
                    message: "cannot call associated function on trait without specifying the \
                              corresponding `impl` type"
                        .into(),
                    label: Some("cannot call associated function of trait".into()),
                    note: None,
                    reference: call,
                });
            };
            let self_ty = self.inference.resolve(&self_ty);
            let blanket = self
                .blanket_function(&self_ty, &trait_name, &member)
                .is_some();
            if !generic_trait && !blanket && !self.type_implements(&self_ty, &trait_name) {
                return Err(missing(self, &self_ty));
            }
            let witness = match &self_ty {
                Ty::Param(name, _) if self.type_implements(&self_ty, &trait_name) => {
                    self.capture_witnesses();
                    origin::Fragment::plain(witness_variable(name))
                }
                // The blanket impl's function is called by name, with no
                // witness.
                _ if blanket => origin::Fragment::plain("()"),
                // A projection no parameter stands for: a template's
                // instances call it at their types, and its erased body is
                // a gap (D1138.4).
                ty @ Ty::Projection(..) if self.type_implements(ty, &trait_name) => {
                    self.gap(missing(self, ty))?;
                    origin::Fragment::plain("()")
                }
                ty => match owner_id(ty) {
                    Some(id) => origin::Fragment::plain(owner_key(id)),
                    None => return Err(missing(self, ty)),
                },
            };
            self.explicit_trait_arguments = explicit;
            self.trait_turbofish = turbofish;
            return self.call_static_trait_function(
                self_ty,
                witness,
                &trait_name,
                &function,
                arguments,
                call,
            );
        };
        // Other than the receiver and the parameters: rustc's E0061 for
        // the function the path names, whose receiver is `Self`'s where
        // the path writes it.
        if arguments.len() != function.parameters.len() + 1 {
            let receiver_self = self_ty.clone().unwrap_or_else(|| self.inference.fresh());
            let receiver = match receiver_mode {
                rawr_runtime::item::Receiver::Shared(_)
                | rawr_runtime::item::Receiver::Mutable(_) => Ty::Reference {
                    mutable: matches!(receiver_mode, rawr_runtime::item::Receiver::Mutable(_)),
                    target: Box::new(receiver_self),
                },
                rawr_runtime::item::Receiver::Boxed { .. } => Ty::Boxed(Box::new(receiver_self)),
                _ => receiver_self,
            };
            let inputs: Vec<Ty> = std::iter::once(receiver)
                .chain(
                    function
                        .parameters
                        .iter()
                        .map(|parameter| Ty::from_resolved(&parameter.ty)),
                )
                .collect();
            let declaration = self.trait_declaration(&trait_name, &member);
            return Err(self.path_argument_count(
                rawr_resolve::Qualified(&trait_name, &member)
                    .to_string()
                    .into(),
                start,
                &inputs,
                declaration,
                &arguments,
                end,
            ));
        }
        if arguments.is_empty() {
            return Err(Error::InvalidMethodCall {
                owner: trait_name.clone(),
                method: member,
                reason: "takes `self`: pass the receiver as the first argument".into(),
                call,
            });
        }
        let mut receiver = arguments.remove(0);
        // `&self` takes `&x`; `self` takes `x`, as written.
        let by_reference = matches!(
            receiver_mode,
            rawr_runtime::item::Receiver::Shared(_) | rawr_runtime::item::Receiver::Mutable(_)
        );
        let receiver_ty = match (by_reference, self.inference.resolve(&receiver.ty)) {
            (true, ty) if lent => ty,
            (true, Ty::Reference { target, .. }) => *target,
            // A `&str` is `&` of `str`, which an impl's header reads as
            // `Ty::Str`.
            (true, Ty::Str) => Ty::Str,
            (true, ty) => {
                return Err(Error::TypeMismatch {
                    expected: format!("&{}", self_ty.as_ref().unwrap_or(&ty).name(&self.models))
                        .into(),
                    actual: ty.name(&self.models),
                    expression: receiver.span,
                });
            }
            // `self: Box<Self>` takes `Box<T>`, a `T` at runtime.
            (false, Ty::Boxed(target))
                if matches!(receiver_mode, rawr_runtime::item::Receiver::Boxed { .. }) =>
            {
                *target
            }
            (false, ty) if matches!(receiver_mode, rawr_runtime::item::Receiver::Boxed { .. }) => {
                return Err(Error::TypeMismatch {
                    expected: format!(
                        "Box<{}>",
                        self_ty.as_ref().unwrap_or(&ty).name(&self.models)
                    )
                    .into(),
                    actual: ty.name(&self.models),
                    expression: receiver.span,
                });
            }
            (false, ty) => ty,
        };
        if let Some(self_ty) = &self_ty {
            self.require_type(self_ty, &receiver_ty, receiver.span)?;
        }
        let receiver_ty = self.inference.resolve(&receiver_ty);
        if matches!(receiver_ty, Ty::Infer(_)) {
            return Err(Error::InvalidMethodCall {
                owner: trait_name.clone(),
                method: member,
                reason: "type annotations needed: the receiver's type is unknown".into(),
                call,
            });
        }
        if !generic_trait && !self.type_implements(&receiver_ty, &trait_name) {
            return Err(missing(self, &receiver_ty));
        }
        receiver.span = span(start, receiver.span.end());
        // `Pick::pick::<i64>(&s)` of a generic function on a program type:
        // the type's own impl's method, called as `s.pick::<i64>()` is,
        // which is compiled for the call's types.
        if !function.generics.is_empty()
            && explicit.is_none()
            && let Some(owner) = owner_id(&receiver_ty)
            && self.models.method(owner, &member).is_some()
        {
            let owner_name = receiver_ty.name(&self.models);
            self.pending_turbofish = turbofish;
            let called = postfix::call_owner_method(
                self,
                receiver,
                owner,
                owner_name,
                &member,
                member_span,
                arguments,
                end,
            )?;
            let Ok(mut value) = called else {
                return Err(Error::UnknownMember {
                    owner: trait_name,
                    member,
                    reference: member_span,
                });
            };
            value.span = call;
            return Ok(value);
        }
        self.explicit_trait_arguments = explicit;
        self.trait_turbofish = turbofish;
        let mut value = self.call_trait_method(
            receiver,
            receiver_ty,
            &trait_name,
            &function,
            arguments,
            member_span,
            end,
        )?;
        value.span = call;
        Ok(value)
    }

    /// `value.member(..)` on a value of the generic type or trait object
    /// `self_ty`, through its trait `trait_name`: checked against the
    /// trait's signature with `Self` as `self_ty`, and dispatched at runtime
    /// by the value's type.
    pub(super) fn call_trait_method(
        &mut self,
        mut value: ParsedExpr,
        self_ty: Ty,
        trait_name: &ImmutableString,
        function: &item::Function,
        mut arguments: Vec<ParsedExpr>,
        member_span: Span,
        end: Position,
    ) -> Result<ParsedExpr, Error> {
        let call = span(value.span.start(), end);
        let param = &self_ty.name(&self.models);
        let Some(receiver) = &function.receiver else {
            return Err(Error::InvalidMethodCall {
                owner: param.clone(),
                method: function.name.text.clone(),
                reason: format!(
                    "`{}::{}` has no `self`; call it on a type",
                    trait_name, function.name.text
                )
                .into(),
                call,
            });
        };
        if arguments.len() != function.parameters.len() {
            let inputs: Vec<Ty> = function
                .parameters
                .iter()
                .map(|parameter| Ty::from_resolved(&parameter.ty))
                .collect();
            let declaration = self.trait_declaration(trait_name, &function.name.text);
            let here = declaration.as_ref().is_some_and(|declared| declared.here);
            let parameters = declaration
                .as_ref()
                .map_or(
                    &function.parameters[..],
                    |declared| &declared.parameters[..],
                );
            let places = self.argument_places(member_span, &inputs, parameters, here, &arguments);
            return Err(Error::ArgumentCount {
                callee: Callee::Method,
                name: rawr_resolve::Qualified(param, &function.name.text)
                    .to_string()
                    .into(),
                expected: function.parameters.len(),
                found: arguments.len(),
                call: span(member_span.start(), end),
                definition: declaration
                    .filter(|declared| declared.here)
                    .map(|declared| declared.name),
                arguments: Some(places),
            });
        }
        // `self: Box<Self>` takes the box the call's receiver is.
        if matches!(receiver, rawr_runtime::item::Receiver::Boxed { .. })
            && !self.boxed_calls.contains(&member_span.start())
        {
            return Err(super::postfix::unboxed_call(
                param.clone(),
                function.name.text.clone(),
                call,
            ));
        }
        // A trait object's value is unsized: it cannot be moved out.
        if matches!(self_ty, Ty::Dyn(..))
            && matches!(
                receiver,
                rawr_runtime::item::Receiver::Owned(_)
                    | rawr_runtime::item::Receiver::OwnedMutable(_)
            )
        {
            return Err(Error::InvalidMethodCall {
                owner: param.clone(),
                method: function.name.text.clone(),
                reason: "takes `self` by value, which a trait object's size does not allow".into(),
                call,
            });
        }
        let summary = self.trait_method_summary(function);
        self.note_call(end, summary);
        let mut substitution = self.fresh_generics(&function.generics, call);
        self.apply_trait_turbofish(&function.generics, &substitution, call)?;
        substitution.insert("Self".into(), self_ty.clone());
        // `Convert<i64>`: the trait's arguments, from the trait object, the
        // bound, or the receiver type's one impl; else inferred.
        let parameters = self
            .models
            .traits
            .get(trait_name)
            .map(|(_, declared)| {
                declared
                    .generics
                    .iter()
                    .map(|generic| generic.name.text.clone())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let explicit = self.explicit_trait_arguments.take();
        let trait_arguments = if parameters.is_empty() {
            Vec::new()
        } else {
            let known = match self.inference.resolve(&self_ty) {
                _ if explicit.is_some() => explicit,
                Ty::Dyn(name, bindings, _) if name == *trait_name => Some(dyn_arguments(&bindings)),
                // A supertrait's method on `dyn Both<i64>`: `Convert<i64>`.
                Ty::Dyn(name, bindings, _) => {
                    let mut instances =
                        self.dyn_supertrait_instances(&name, &bindings, &self_ty, trait_name);
                    (instances.len() == 1).then(|| instances.remove(0))
                }
                // Two bounds by the trait: inference picks.
                ty @ (Ty::Param(..) | Ty::Projection(..)) => {
                    let lists = self.bound_trait_arguments(&ty, trait_name);
                    (lists.len() == 1).then(|| lists[0].to_vec())
                }
                Ty::Script(id, arguments) => {
                    let mut candidates = self.impl_candidates(trait_name, id, &arguments);
                    (candidates.len() == 1).then(|| candidates.remove(0))
                }
                _ => None,
            };
            let arguments = known
                .filter(|known| known.len() == parameters.len())
                .unwrap_or_else(|| parameters.iter().map(|_| self.inference.fresh()).collect());
            self.pending_traits.push((
                self_ty.clone(),
                trait_name.clone(),
                arguments.clone().into_boxed_slice(),
                call,
                None,
            ));
            arguments
        };
        for (parameter, argument) in parameters.iter().zip(&trait_arguments) {
            substitution.insert(parameter.clone(), argument.clone());
        }
        for (argument, parameter) in arguments.iter_mut().zip(function.parameters.iter()) {
            let expected = instantiate(&Ty::from_resolved(&parameter.ty), &substitution);
            self.coerce_argument(&parameter.ty, &expected, argument)?;
            self.move_local(argument)?;
            self.lend_argument(&parameter.ty, &expected, argument);
        }
        let output = instantiate(
            &function.output.as_ref().map_or(Ty::Unit, Ty::from_resolved),
            &substitution,
        );
        // `t.slot(0)` of a trait's `fn slot(&mut self, i: usize) -> &mut
        // i32`: the place below `t` the output borrows.
        let borrowed = (matches!(receiver, rawr_runtime::item::Receiver::Mutable(_))
            && function.name.text != "index_mut")
            .then(|| self.place_output(&output))
            .flatten();
        let borrowed_receiver = match &borrowed {
            Some(_) => Some(self.borrowed_receiver(&value, call)?),
            None => None,
        };
        // `&mut self` through a generic or a trait object: the receiver's
        // place is changed (a local, an element, a place below a field).
        let mut place = None;
        if borrowed.is_none() && matches!(receiver, rawr_runtime::item::Receiver::Mutable(_)) {
            let root = value.lvalue.as_ref().map(|lvalue| lvalue.binding().clone());
            let mutable = root.as_ref().is_some_and(|root| {
                self.bindings.get(root.as_str()).is_some_and(|binding| {
                    binding.mutable || matches!(binding.ty, Ty::Reference { mutable: true, .. })
                })
            });
            if root.is_none() {
                return Err(Error::InvalidMethodCall {
                    owner: param.clone(),
                    method: function.name.text.clone(),
                    reason: "cannot borrow a value that is not a place as mutable".into(),
                    call: member_span,
                });
            }
            if !mutable {
                return Err(Error::InvalidMethodCall {
                    owner: param.clone(),
                    method: function.name.text.clone(),
                    reason: "cannot borrow an immutable binding as mutable".into(),
                    call: member_span,
                });
            }
            place = match &value.lvalue {
                Some(Lvalue::Place { place, .. }) => Some(place.clone()),
                Some(Lvalue::Field(field)) => {
                    let nested = lvalue::Nested {
                        binding: field.binding.clone(),
                        base: origin::Fragment::plain(field.binding.to_string()),
                        steps: vec![PlaceStep::Field { slot: field.slot }],
                        ty: field.ty.clone(),
                    };
                    Some(self.nested_place(&nested)?)
                }
                Some(Lvalue::Nested(nested)) => {
                    let nested = (**nested).clone();
                    Some(self.nested_place(&nested)?)
                }
                _ => None,
            };
        }
        // `&mut` parameters are copied in and back out, as an inherent
        // method's are (`copied_parameters`).
        let copied = if matches!(trait_name.as_str(), "Debug" | "Display") {
            Vec::new()
        } else {
            copied_parameters(
                &function.parameters,
                None,
                function.formatter.as_ref(),
                function.body.asynchronous,
            )
        };
        let lent = lent_parameters(
            &function.parameters,
            None,
            function.formatter.as_ref(),
            function.body.asynchronous,
        );
        let places = self.mutable_arguments(&arguments, copied.iter().copied())?;
        self.mutable_arguments(&arguments, lent.iter().copied())?;
        self.move_copied_in(&mut arguments, &copied);
        self.lend_mutable(&mut arguments, &lent)?;
        // An impl of the method compiled per instantiation, as a blanket
        // `IntoView` impl's `into_view` (D629), is reached only at
        // the receiver's own type: this body is compiled per instantiation
        // too, so the call names it.
        #[cfg(feature = "rust-import")]
        {
            // A trait impl's function keeps its trait in its name
            // (`IntoView<Message>::into_view`).
            let member = function.name.text.as_str();
            self.reaches_host |= self.models.instances.templates.keys().any(|key| {
                key.name()
                    .rsplit_once("::")
                    .is_some_and(|(_, name)| name == member)
            });
        }
        let trait_arguments = trait_arguments
            .iter()
            .map(|argument| self.inference.resolve(argument))
            .collect::<Vec<_>>();
        // `Describe::describe(&b)` of a `Foo<i64>`, whose impl is one of
        // `Foo<i32>`'s and `Foo<i64>`'s, or `Show::show(&w)` of a generic
        // impl's: the impl rustc selects by the full Self type, at its
        // arguments, which the runtime type can't tell.
        let selected = owner_id(&self.unreferenced(&self_ty))
            .filter(|owner| {
                owner.builtin_code() != Some(rawr_resolve::BLANKET_OWNER)
                    && trait_arguments.is_empty()
            })
            .and_then(|owner| {
                let definitions = self
                    .models
                    .trait_functions(owner, &function.name.text)?
                    .iter()
                    .filter(|definition| definition.trait_name() == Some(trait_name))
                    .cloned()
                    .collect::<Vec<_>>();
                let resolved = self.impl_self_of(&definitions, &self_ty);
                Some((self.fitting_impl(definitions, &resolved)?, resolved))
            });
        let dispatcher = if let Some((definition, resolved)) = selected {
            let substitution = definition
                .generics()
                .iter()
                .map(|generic| (generic.name.text.clone(), self.inference.fresh()))
                .collect::<BTreeMap<_, _>>();
            let fits = self.unify_type(&impl_self_ty(&definition, &substitution), &resolved);
            assert!(fits, "the impl selected for a Self type is for it");
            arguments.extend(
                self.witness_arguments(definition.generics(), &substitution, call)
                    .into_iter()
                    .map(|witness| self.operator_expr(witness, Ty::Unknown, call)),
            );
            self.method_call_name(&definition, &substitution, call)
        } else if trait_arguments.is_empty() {
            trait_dispatcher_name(trait_name, &function.name.text)
        } else {
            // The instance's dispatcher, once inference fixes the arguments.
            let placeholder = instance_placeholder(
                trait_name,
                &function.name.text,
                self.pending_instances.len(),
            );
            self.pending_instances.push((
                placeholder.clone(),
                trait_name.clone(),
                function.name.text.clone(),
                trait_arguments.into_boxed_slice(),
                call,
                false,
                self_ty.clone(),
            ));
            placeholder
        };
        let arguments =
            origin::Fragment::join(arguments.iter().map(ParsedExpr::rendered_source), ", ");
        if let (Some(borrowed), Some(receiver)) = (borrowed, borrowed_receiver) {
            let mut source =
                origin::Fragment::plain(format!("{}.{dispatcher}(", places::RECEIVER_PLACE));
            source.push(arguments);
            source.push_text(")");
            let source = self.copied_call(source, &places)?;
            return self.borrowed_call(&receiver, source, borrowed, call);
        }
        let source = if receiver.takes_value() {
            // The method takes the value, as a move or copy does.
            self.move_local(&mut value)?;
            let temporary = self.temporary("receiver");
            let mut source = origin::Fragment::plain(format!("({{\nlet {temporary} = "));
            source.push(value.rendered_source());
            source.push_text(format!(";\n{temporary}.{dispatcher}("));
            source.push(arguments);
            source.push_text(")\n})");
            source
        } else {
            let mut source = place.unwrap_or_else(|| value.rendered_source());
            source.push_text(format!(".{dispatcher}("));
            source.push(arguments);
            source.push_text(")");
            source
        };
        let source = self.copied_call(source, &places)?;
        Ok(self.operator_expr(source, output, call))
    }
}

impl<'a> Parser<'a> {
    /// `Trait::method(value, ..)`, spliced as `value.method(..)` at
    /// `member_span`, called as the trait's method over its `Self`
    /// (`surface::member`): `Err(value)` back when the call was not written
    /// through a crate's trait, or the trait has no such method.
    #[cfg(feature = "rust-import")]
    pub(super) fn spliced_trait_call(
        &mut self,
        value: ParsedExpr,
        member: &str,
        member_span: Span,
    ) -> Result<Result<ParsedExpr, ParsedExpr>, Error> {
        let Some(path) = self.spliced_trait_member(member, member_span) else {
            return Ok(Err(value));
        };
        self.self_member_call(value, &path, member_span)
    }

    /// `value.method(..)` of a program type with no method of the name,
    /// whose program impl of a crate trait in scope leaves the trait's
    /// provided `method` to it, as a widget's `_boxed` or a cell's
    /// `held`: the trait's method over its `Self` (`surface::member`), as
    /// rustc finds the trait's method. `Err(value)` back when no such
    /// trait has one, or more than one does.
    #[cfg(feature = "rust-import")]
    pub(super) fn provided_member_call(
        &mut self,
        value: ParsedExpr,
        owner: rawr_runtime::type_def::Id,
        member: &str,
        member_span: Span,
    ) -> Result<Result<ParsedExpr, ParsedExpr>, Error> {
        let suffix = format!("::__rawr_self::{member}");
        let implemented = |path: &str| {
            let Some(trait_path) = path.strip_suffix(&suffix) else {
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
                    && (candidate.path.as_str() == trait_path
                        || known.as_ref().is_some_and(|known| {
                            self.trait_known_as(&candidate.path)
                                .is_some_and(|written| written == *known)
                        }))
            })
        };
        let paths = self
            .scoped_trait_members(member)
            .into_iter()
            .filter(|path| implemented(path))
            .collect::<Vec<_>>();
        let [path] = paths.as_slice() else {
            return Ok(Err(value));
        };
        self.self_member_call(value, path, member_span)
    }

    /// `value.method(..)` through the trait's method over its `Self` at
    /// `path` (`surface::member`), its arguments read next.
    #[cfg(feature = "rust-import")]
    fn self_member_call(
        &mut self,
        mut value: ParsedExpr,
        path: &str,
        member_span: Span,
    ) -> Result<Result<ParsedExpr, ParsedExpr>, Error> {
        let Some(items) = self.models.host_items(path).map(<[_]>::to_vec) else {
            return Ok(Err(value));
        };
        let owner = self.models.item_owner(path).cloned();
        let start = value.span.start();
        // The trait's provided method the value's impl leaves to it, which
        // the verdict runs from source where the build holds it at no
        // stand-in, as `List`'s impl of iced's `Widget` leaves `overlay`
        // (D1197.2, D1159.1): the trait's own body, at the value's type.
        if let Some(function) = self
            .sourced_call(start)
            .filter(|function| rawr_runtime::naming::is_provided(&function.definition.name.text))
        {
            return self
                .provided_template_call(value, function, member_span)
                .map(Ok);
        }
        let (arguments, end) = self.parse_borrowing_arguments("trait method arguments")?;
        let mut inputs = Vec::with_capacity(arguments.len() + 1);
        self.take_self_member_receiver(&mut value, &items)?;
        inputs.push(value);
        for mut argument in arguments {
            self.move_local(&mut argument)?;
            inputs.push(argument);
        }
        self.call_host_function(&items, owner, inputs, span(start, end))
            .map(Ok)
    }

    /// `value.member(..)` through the methods over their `Self`
    /// (`surface::member`) at `paths` of the crate's traits in scope, its
    /// arguments parsed next: each trait's method is a candidate, and the
    /// call takes the one whose impl holds, as rustc selects it.
    #[cfg(feature = "rust-import")]
    pub(super) fn scoped_self_member_call(
        &mut self,
        mut value: ParsedExpr,
        paths: &[String],
    ) -> Result<ParsedExpr, Error> {
        let items = paths
            .iter()
            .flat_map(|path| {
                self.models
                    .host_items(path)
                    .expect("a scoped trait member has items")
                    .iter()
                    .cloned()
            })
            .collect::<Vec<_>>();
        let owner = paths
            .first()
            .and_then(|path| self.models.item_owner(path).cloned());
        let start = value.span.start();
        let (arguments, end) = self.parse_call_arguments("trait method arguments")?;
        let mut inputs = Vec::with_capacity(arguments.len() + 1);
        self.take_self_member_receiver(&mut value, &items)?;
        inputs.push(value);
        for mut argument in arguments {
            self.move_local(&mut argument)?;
            inputs.push(argument);
        }
        self.call_host_function(&items, owner, inputs, span(start, end))
    }

    /// `value` as the receiver of a trait's method over its `Self`
    /// (`surface::member`) that `items` declare: borrowed for a `&self` or
    /// `&mut self` method, as a method call autorefs it, and taken for a
    /// `self` one, as a move or copy does.
    #[cfg(feature = "rust-import")]
    pub(super) fn take_self_member_receiver(
        &mut self,
        value: &mut ParsedExpr,
        items: &[rawr_runtime::host::item::Definition],
    ) -> Result<(), Error> {
        let borrowed =
            items.first().and_then(
                |item| match item.signature().parameters().first()?.shape() {
                    rawr_runtime::host::type_ref::Shape::Reference { mutable, .. } => {
                        Some(*mutable)
                    }
                    _ => None,
                },
            );
        match borrowed {
            Some(mutable) if !matches!(self.inference.resolve(&value.ty), Ty::Reference { .. }) => {
                self.borrow_receiver(value, mutable);
                Ok(())
            }
            Some(_) => Ok(()),
            None => self.move_local(value),
        }
    }

    /// `value` borrowed, `&value` or `&mut value`, as a method call's
    /// autoref borrows its receiver: a place where it is, else the
    /// temporary, as `&` of an operand does (`parse_operand`).
    #[cfg(feature = "rust-import")]
    pub(super) fn borrow_receiver(&mut self, value: &mut ParsedExpr, mutable: bool) {
        let ty = self.inference.resolve(&value.ty);
        if value.lvalue.is_some() || self.flow().is_place(value.span) {
            let inner = self.may_hold_borrow(&ty);
            let reference = borrows::is_reference(&ty);
            self.flow().borrow(
                value.span.start(),
                value.span,
                value.span,
                mutable,
                inner,
                reference,
            );
        } else if mutable {
            self.borrow_temporary_mut(value, value.span);
        } else {
            self.borrow_temporary(value, value.span);
        }
        value.ty = Ty::Reference {
            mutable,
            target: Box::new(ty),
        };
        value.lvalue = None;
    }

    /// The crate trait among the crate-trait bounds of the generic
    /// parameter `bounded` (`Generic::crate_bounds`) that has the method
    /// `member` over its `Self` (`surface::member`), when one does: rustc
    /// resolves `x.member()` of an `x: W` through `W`'s bounds alone.
    #[cfg(feature = "rust-import")]
    pub(super) fn crate_bound_trait(&self, bounded: &Ty, member: &str) -> Option<ImmutableString> {
        let Ty::Param(name, super::ty::Parameter::Declared) = bounded else {
            return None;
        };
        let mut found = self
            .generic_crate_bounds
            .get(name)?
            .iter()
            .filter_map(resolved::Type::opaque_trait)
            .filter(|trait_path| {
                self.models
                    .host_items(&rawr_import_vocabulary::surface::member::path(
                        trait_path, member,
                    ))
                    .is_some()
            });
        let trait_path = found.next()?;
        found.next().is_none().then(|| trait_path.into())
    }

    /// The paths of the crate traits among the crate-trait bounds of the
    /// generic parameter `bounded` (`Generic::crate_bounds`), as
    /// `events::canvas::Program` of `P: Program<Message, Theme>`.
    #[cfg(feature = "rust-import")]
    pub(super) fn crate_bound_traits(&self, bounded: &Ty) -> Vec<ImmutableString> {
        let Ty::Param(name, super::ty::Parameter::Declared) = bounded else {
            return Vec::new();
        };
        self.generic_crate_bounds
            .get(name)
            .into_iter()
            .flatten()
            .filter_map(resolved::Type::opaque_trait)
            .map(ImmutableString::from)
            .collect()
    }

    /// The path of the trait's method over its `Self` (`surface::member`)
    /// for `Trait::method(value, ..)` spliced as `value.method(..)` at
    /// `member_span`, when the trait has it.
    #[cfg(feature = "rust-import")]
    pub(super) fn spliced_trait_member(&self, member: &str, member_span: Span) -> Option<String> {
        let trait_path = self.spliced_traits.get(&member_span.start())?;
        let path = rawr_import_vocabulary::surface::member::path(trait_path, member);
        self.models.host_items(&path).is_some().then_some(path)
    }

    /// Whether the type `ty`'s own member `member` leaves a type
    /// parameter open (`leaves_parameter_open`), as `M` of a crate's
    /// `impl<M> Diffed<M> for Mark` leaves `label`'s, where a generic
    /// body's bound selected the trait's method at `member_span`
    /// (`seed_selections`): the trait's method over its `Self` takes the
    /// parameter from the body's bound, as rustc's generic body calls
    /// through it. A member that leaves none open is the impl's, which
    /// the instance calls as monomorphization does (#2698).
    #[cfg(feature = "rust-import")]
    pub(super) fn spliced_unfixed(&mut self, ty: &Ty, member: &str, member_span: Span) -> bool {
        if self.spliced_trait_member(member, member_span).is_none() {
            return false;
        }
        let resolved = match self.inference.resolve(ty) {
            Ty::Reference { target, .. } => self.inference.resolve(&target),
            ty => ty,
        };
        let Some(definition) = resolved
            .host_alias()
            .cloned()
            .or_else(|| self.imported_member_owner(&resolved, member))
        else {
            return false;
        };
        let Some(own) = self
            .models
            .host_items(&format!("{}::{member}", definition.path()))
            .map(<[_]>::to_vec)
        else {
            return false;
        };
        own.iter().all(|item| {
            // An impl member's impl parameters the type leaves open are
            // open in it too, whether its signature names them or not.
            let self_leaves = match item.trait_of() {
                Some(identity) => self.impl_parameters_self_leaves(*identity, &resolved),
                None => Some(Vec::new()),
            };
            self_leaves.is_none_or(|self_leaves| {
                leaves_parameter_open(item, definition.parameters(), &self_leaves)
            })
        })
    }

    /// Whether the member `member` of the type `ty` is only a namesake of
    /// the method of the trait `Trait::method(value, ..)` spliced at
    /// `member_span` names, as an inherent builder `notes(self, notes)` is
    /// of a trait's `notes(&self)`: its receiver or its arity is not the
    /// trait method's, so it is no impl of it, and the call is the trait's.
    #[cfg(feature = "rust-import")]
    pub(super) fn spliced_namesake(&self, ty: &Ty, member: &str, member_span: Span) -> bool {
        let Some(trait_items) = self
            .spliced_trait_member(member, member_span)
            .and_then(|path| self.models.host_items(&path))
        else {
            return false;
        };
        let resolved = match self.inference.resolve(ty) {
            Ty::Reference { target, .. } => self.inference.resolve(&target),
            ty => ty,
        };
        let Some(own) = resolved
            .host_alias()
            .cloned()
            .or_else(|| self.imported_member_owner(&resolved, member))
            .and_then(|definition| {
                self.models
                    .host_items(&format!("{}::{member}", definition.path()))
            })
        else {
            return false;
        };
        // The trait's method over its `Self` takes the receiver first.
        let shape = |item: &rawr_runtime::host::item::Definition| {
            let parameters = item.signature().parameters();
            let receiver = match parameters.first().map(|parameter| parameter.shape()) {
                Some(rawr_runtime::host::type_ref::Shape::Reference { mutable: true, .. }) => {
                    receiver::Mode::Mutable
                }
                Some(rawr_runtime::host::type_ref::Shape::Reference { .. }) => {
                    receiver::Mode::Shared
                }
                _ => receiver::Mode::Owned,
            };
            (Some(receiver), parameters.len().saturating_sub(1))
        };
        !own.iter().any(|item| {
            trait_items.iter().any(|declared| {
                shape(declared) == (item.receiver(), item.signature().parameters().len())
            })
        })
    }

    /// The path of the method `member` over its `Self` (`surface::member`)
    /// of a crate's trait this source imports by name, as Rust finds a
    /// method of a trait in scope.
    #[cfg(feature = "rust-import")]
    pub(super) fn scoped_trait_member(&self, member: &str) -> Option<String> {
        self.scoped_trait_members(member).into_iter().next()
    }

    /// The paths of the method `member` over its `Self` of each crate's
    /// trait this source imports by name that has one, as
    /// `common::function::*` brings `Function::with` and `Ternary::with`:
    /// rustc selects the one whose impl holds for the receiver.
    #[cfg(feature = "rust-import")]
    pub(super) fn scoped_trait_members(&self, member: &str) -> Vec<String> {
        self.models
            .imports_in_scope()
            .filter(|binding| matches!(binding.target, item::Import::Module))
            .map(|binding| {
                rawr_import_vocabulary::surface::member::path(&binding.qualified, member)
            })
            .filter(|path| self.models.host_items(path).is_some())
            .collect()
    }

    /// The path of the member `member` that the impl for the scalar `ty`
    /// of a crate's trait this source imports by name gives it
    /// (`surface::scalar`), as `use common::cast::NumCast;` gives `u64`
    /// its `to_u32`. `None` when `ty` is no settled scalar or no such
    /// trait has the member.
    #[cfg(feature = "rust-import")]
    pub(super) fn scoped_scalar_member(&self, ty: &Ty, member: &str) -> Option<String> {
        let scalar = scalar_name(&self.inference.resolve(ty))?;
        self.models
            .imports_in_scope()
            .filter(|binding| matches!(binding.target, item::Import::Module))
            .map(|binding| {
                rawr_import_vocabulary::surface::scalar::path(&binding.qualified, scalar, member)
            })
            .find(|path| self.models.host_items(path).is_some())
    }

    /// The path of the member named next that the impl for the scalar
    /// `ty` of the crate's trait written as `trait_path` gives it
    /// (`surface::scalar`), as `<u64 as common::cast::NumCast>::from`
    /// names. The path's first segment is the import or crate it names.
    #[cfg(feature = "rust-import")]
    pub(super) fn qualified_scalar_member(
        &mut self,
        ty: &Ty,
        trait_path: &[ImmutableString],
    ) -> Option<String> {
        let scalar = scalar_name(&self.inference.resolve(ty))?;
        let Token::Identifier(member) = self.peek().clone() else {
            return None;
        };
        let (first, rest) = trait_path.split_first()?;
        let mut qualified = self.models.import(first).map_or_else(
            || first.to_string(),
            |binding| binding.qualified.to_string(),
        );
        for segment in rest {
            qualified.push_str("::");
            qualified.push_str(segment);
        }
        let path =
            rawr_import_vocabulary::surface::scalar::path(&qualified, scalar, member.as_str());
        self.models.host_items(&path).is_some().then_some(path)
    }

    /// `<u64 as Trait>::member(..)` once `::` is read, of the member at
    /// `path` (`qualified_scalar_member`): a call of the function the
    /// facade declares for it.
    #[cfg(feature = "rust-import")]
    pub(super) fn qualified_scalar_call(
        &mut self,
        path: &str,
        start: Position,
    ) -> Result<ParsedExpr, Error> {
        self.expect_member_name()?;
        let items = self
            .models
            .host_items(path)
            .expect("a qualified scalar member has items")
            .to_vec();
        let owner = self.models.item_owner(path).cloned();
        let (mut arguments, end) = self.parse_call_arguments("trait function arguments")?;
        for argument in &mut arguments {
            self.move_local(argument)?;
        }
        self.call_host_function(&items, owner, arguments, span(start, end))
    }

    /// `receiver.member(..)` of the member at `path` a crate's trait gives
    /// the scalar `receiver` (`scoped_scalar_member`): a call of the
    /// function the facade declares for it, whose first input is the
    /// scalar, or a shared borrow of it for a `&self` method.
    #[cfg(feature = "rust-import")]
    pub(super) fn scalar_member_call(
        &mut self,
        mut receiver: ParsedExpr,
        path: &str,
    ) -> Result<ParsedExpr, Error> {
        let items = self
            .models
            .host_items(path)
            .expect("a scoped scalar member has items")
            .to_vec();
        let owner = self.models.item_owner(path).cloned();
        let start = receiver.span.start();
        let borrowed = items.first().is_some_and(|item| {
            item.signature()
                .parameters()
                .first()
                .is_some_and(|parameter| {
                    matches!(
                        parameter.shape(),
                        rawr_runtime::host::type_ref::Shape::Reference { .. }
                    )
                })
        });
        let (arguments, end) = self.parse_call_arguments("trait method arguments")?;
        // The scalar through any references, as rustc's autoderef reaches
        // it, then borrowed again for a `&self` method.
        let scalar = without_references(&self.inference.resolve(&receiver.ty)).clone();
        receiver.ty = if borrowed {
            self.call_on_place(&receiver);
            Ty::Reference {
                mutable: false,
                target: Box::new(scalar),
            }
        } else {
            scalar
        };
        let mut inputs = Vec::with_capacity(arguments.len() + 1);
        inputs.push(receiver);
        for mut argument in arguments {
            self.move_local(&mut argument)?;
            inputs.push(argument);
        }
        self.call_host_function(&items, owner, inputs, span(start, end))
    }

    /// The path of the member `member` that a blanket impl of a crate's
    /// trait this source imports by name gives a slice through its bound's
    /// impl for `&[T]` (`surface::slice`), as `use rayon::prelude::*;`
    /// gives `[T]` its `par_iter`. `None` when no such trait has the member.
    #[cfg(feature = "rust-import")]
    pub(super) fn scoped_slice_member(&self, member: &str) -> Option<String> {
        self.models
            .imports_in_scope()
            .filter(|binding| matches!(binding.target, item::Import::Module))
            .map(|binding| rawr_import_vocabulary::surface::slice::path(&binding.qualified, member))
            .find(|path| self.models.host_items(path).is_some())
    }

    /// `receiver.member(..)` of the member at `path` a crate's trait gives
    /// the slice `receiver` of `element`s (`scoped_slice_member`): a call of
    /// the function the facade declares for it, whose first input is a
    /// shared borrow of the slice, as rustc's autoref and unsizing make of
    /// an array, a `Vec` or a borrowed slice.
    #[cfg(feature = "rust-import")]
    pub(super) fn slice_member_call(
        &mut self,
        mut receiver: ParsedExpr,
        element: Ty,
        path: &str,
    ) -> Result<ParsedExpr, Error> {
        let items = self
            .models
            .host_items(path)
            .expect("a scoped slice member has items")
            .to_vec();
        let owner = self.models.item_owner(path).cloned();
        let start = receiver.span.start();
        let (arguments, end) = self.parse_call_arguments("trait method arguments")?;
        receiver.ty = Ty::Reference {
            mutable: false,
            target: Box::new(Ty::Array {
                element: Box::new(element),
                kind: sequence::Kind::Slice,
            }),
        };
        // The slice is the function's first input, `<[_] as Trait>::
        // member(&items[..])`: borrowed where it is read, for as long as
        // the value keeps it, as rayon's `Iter<'data, T>` does (#2097).
        self.lend_first_input(&receiver, span(start, end));
        let mut inputs = Vec::with_capacity(arguments.len() + 1);
        inputs.push(receiver);
        for mut argument in arguments {
            self.move_local(&mut argument)?;
            inputs.push(argument);
        }
        self.call_host_function(&items, owner, inputs, span(start, end))
    }

    /// `Trait::f::<T>(..)`'s turbofish, given to `f`'s own parameters
    /// `generics` in `substitution`, as rustc's E0107 counts them.
    pub(super) fn apply_trait_turbofish(
        &mut self,
        generics: &[item::Generic],
        substitution: &BTreeMap<ImmutableString, Ty>,
        call: Span,
    ) -> Result<(), Error> {
        let Some(arguments) = self.trait_turbofish.take() else {
            return Ok(());
        };
        if arguments.len() != generics.len() {
            return Err(Error::InvalidTypeArguments {
                ty: "function".into(),
                expected: generics.len(),
                actual: arguments.len(),
                reference: call,
            });
        }
        for (generic, argument) in generics.iter().zip(arguments) {
            let fresh = substitution[&generic.name.text].clone();
            self.require_type(&fresh, &argument, call)?;
        }
        Ok(())
    }
}

/// The expression std's impls for the primitives give the operator
/// trait `trait_name`'s function `member`, with holes for its operands:
/// `Add::add` is `(__rawr_left + __rawr_right)`, `Neg::neg` is
/// `(-__rawr_left)`. An assigning operator's function has none.
/// What the reference `tokens` write points to: the place a `&` borrows,
/// written without it, and else the reference dereferenced.
fn referent(tokens: Vec<(Token, Position)>) -> Vec<(Token, Position)> {
    if matches!(tokens.first(), Some((Token::Ampersand, _))) {
        return without_reference(tokens);
    }
    let Some(&(_, at)) = tokens.first() else {
        return tokens;
    };
    let mut dereferenced = vec![(Token::LeftParen, at), (Token::Multiply, at)];
    dereferenced.extend(tokens);
    dereferenced.push((Token::RightParen, at));
    dereferenced
}

fn operator_template(trait_name: &str, member: &str) -> Option<String> {
    let (symbol, ..) = rawr_resolve::OPERATOR_TRAITS
        .iter()
        .find(|(_, name, function)| *name == trait_name && *function == member)?;
    Some(match *symbol {
        "neg" => "(-__rawr_left)".to_owned(),
        "!" => "(!__rawr_left)".to_owned(),
        symbol if symbol.ends_with('=') => return None,
        symbol => format!("(__rawr_left {symbol} __rawr_right)"),
    })
}

/// The std method whose body is the call of `trait_name`'s function
/// `member` without `self` on the method's receiver, with a hole for that
/// receiver: `Iterator::sum` is `Sum::sum(self)`, `TryInto::try_into` is
/// `U::try_from(self)`, and `Iterator::collect` is
/// `FromIterator::from_iter(self)`, of an `IntoIterator`.
fn calling_method(trait_name: &str, member: &str) -> Option<&'static str> {
    Some(match (trait_name, member) {
        ("Sum", "sum") => "__rawr_value.sum()",
        ("Product", "product") => "__rawr_value.product()",
        ("TryFrom", "try_from") => "__rawr_value.try_into()",
        ("FromIterator", "from_iter") => FROM_ITER,
        _ => return None,
    })
}

/// `FromIterator::from_iter(it)`, as `Iterator::collect` calls it: one
/// primary expression.
const FROM_ITER: &str = "(__rawr_value.into_iter().collect())";

impl Parser<'_> {
    /// `Vec::from_iter(it)`, `String::from_iter(it)`: std's
    /// `FromIterator` for the std type `owner`, as `Iterator::collect`
    /// calls it, once the path up to `from_iter` is read.
    pub(super) fn parse_from_iter(
        &mut self,
        owner: Ty,
        start: Position,
    ) -> Result<ParsedExpr, Error> {
        let (arguments, close) = self.take_argument_tokens()?;
        let call = span(start, close);
        let (first, extra) = split_first_argument(arguments);
        if first.is_empty() || !extra.is_empty() {
            return Err(Error::argument_count(
                Callee::AssociatedFunction,
                rawr_resolve::Qualified(&owner.name(&self.models), "from_iter").to_string(),
                1,
                argument_count(&first) + argument_count(&extra),
                call,
            ));
        }
        let tokens = template_tokens(FROM_ITER, &[("__rawr_value", first)], start);
        self.splice_tokens(tokens);
        let value = self.parse_primary()?;
        self.require_type(&owner, &value.ty, call)?;
        Ok(value)
    }
}

/// Whether the crate type's member `item` leaves one of its type
/// parameters open: none of its inputs, its output or, for a method, its
/// receiver's type names it, as `M` of a crate's `impl<M> Diffed<M> for
/// Mark` is open in `label(&self)`, while `A` and `B` of `impl<A, B>
/// Renderer for fallback::Renderer<A, B>` are the receiver's in
/// `fill_quad(&mut self, ..)`. Only a call through the trait gives an open
/// one. `owner` holds the type's own parameters, which the receiver's
/// arguments give where the member names none of its own. `self_leaves`
/// holds the parameters of the member's impl that its type leaves open
/// (`Parser::impl_parameters_self_leaves`), each open unless an input or
/// the output names it, as `Message` of `impl<Message, ..> Widget<Message,
/// ..> for Sized` is in `labels(&self, ..)`, which names none.
#[cfg(feature = "rust-import")]
pub(super) fn leaves_parameter_open(
    item: &rawr_runtime::host::item::Definition,
    owner: &[ImmutableString],
    self_leaves: &[ImmutableString],
) -> bool {
    let signature = item.signature();
    let named = |name: &str| {
        signature
            .parameters()
            .iter()
            .chain(std::iter::once(signature.output()))
            .any(|ty| ty.mentions_parameter(name))
    };
    if self_leaves.iter().any(|name| !named(name)) {
        return true;
    }
    let by_receiver = |name: &str| {
        item.receiver().is_some()
            && match signature.instance() {
                Some(instance) => instance.mentions_parameter(name),
                None => item
                    .receiver_parameters()
                    .unwrap_or(owner)
                    .iter()
                    .any(|own| own.as_str() == name),
            }
    };
    signature
        .type_parameters()
        .any(|(name, _)| !by_receiver(&name) && !named(&name))
}

/// The Rust name of the settled scalar `ty`, a number, `bool` or `char`,
/// as a facade names the members a crate's trait gives it
/// (`surface::scalar`).
#[cfg(feature = "rust-import")]
fn scalar_name(ty: &Ty) -> Option<&'static str> {
    match ty {
        Ty::Bool => Some("bool"),
        Ty::Char => Some("char"),
        Ty::Float(Float::F32) => Some("f32"),
        Ty::Float(Float::F64) => Some("f64"),
        Ty::Int(Int::Var(_)) => None,
        Ty::Int(kind) => Some(kind.name()),
        _ => None,
    }
}

impl Parser<'_> {
    /// The `Self` of the trait function `function`, which takes no `self`,
    /// that its output gives the type the call is expected to have: `E1` of
    /// `let e: E1 = Fail::fail("x")` for `fn fail(msg: &str) -> Self`.
    /// `None` when there is no expectation or it leaves `Self` open.
    fn expected_self(&mut self, function: &item::Function) -> Option<Ty> {
        let expected = self.coercion_target()?;
        let output = Ty::from_resolved(function.output.as_ref()?);
        let fresh = self.inference.fresh();
        let substitution = BTreeMap::from([(ImmutableString::from("Self"), fresh.clone())]);
        let output = instantiate(&output, &substitution);
        let checkpoint = self.inference.checkpoint();
        if !self.unify_type(&output, &expected) {
            self.inference.rollback(checkpoint);
            return None;
        }
        let self_ty = self.inference.resolve(&fresh);
        if contains_inference(&self_ty) {
            self.inference.rollback(checkpoint);
            return None;
        }
        self.inference.commit(checkpoint);
        Some(self_ty)
    }
}

/// `.member::<..>(arguments)` of a method call, its turbofish and
/// arguments the tokens given, written at `at`.
fn method_call_tokens(
    member: &str,
    turbofish: Option<Vec<(Token, Position)>>,
    arguments: Vec<(Token, Position)>,
    at: Position,
) -> Vec<(Token, Position)> {
    let mut tokens = vec![
        (Token::Period, at),
        (Token::Identifier(Box::new(member.into())), at),
    ];
    tokens.extend(turbofish.into_iter().flatten());
    if arguments.is_empty() {
        tokens.push((Token::Unit, at));
    } else {
        tokens.push((Token::LeftParen, at));
        tokens.extend(arguments);
        tokens.push((Token::RightParen, at));
    }
    tokens
}

/// A path call's first argument as the receiver of the method call it is:
/// its tokens, less the borrow a `&self` or `&mut self` method makes, and
/// where it is written, borrow and all.
struct PathReceiver {
    tokens: Vec<(Token, Position)>,
    written: Span,
}

/// The function of `Self`'s impl a call of a crate trait's function
/// without `self` calls (`Parser::crate_trait_function`).
#[cfg(feature = "rust-import")]
pub(super) enum CrateTraitFunction {
    /// A crate type's, as the facades hold it at the type.
    Host {
        items: Box<[rawr_runtime::host::item::Definition]>,
        dependency: Option<rawr_runtime::host::facade::Dependency>,
    },
    /// A program type's, of its impl of the trait.
    Script {
        self_ty: Ty,
        definition: Box<method::Definition>,
    },
    /// A crate type's method of its impl of the trait at `trait_path`,
    /// called on the first argument through that trait.
    Method { trait_path: ImmutableString },
    /// A crate type whose impl of the trait at `trait_path` doesn't hold:
    /// its where-clause isn't met at the type.
    Unproven { trait_path: ImmutableString },
}
