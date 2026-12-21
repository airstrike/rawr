//! Paths into std written in a body: `std::mem`'s and `std::thread`'s
//! functions, `size_of`, std's aliases through a crate's re-exports, and
//! the errors for std items Rawr doesn't have.

use super::type_id::Spelling;
use super::*;

impl<'a> Parser<'a> {
    /// The type Rawr's std holds at `path` under its root, as
    /// `num::IntErrorKind`.
    pub(super) fn std_held(&self, path: &str) -> Option<Ty> {
        let path = format!("{}::{path}", rawr_runtime::std_facade::ROOT);
        let definition = self.models.host.type_(&path)?.clone();
        Some(Ty::Host {
            proof: HostTyProof::new(
                definition,
                None,
                self.models.host.type_owner(&path).cloned(),
            ),
            arguments: Box::default(),
        })
    }

    /// A path into std written in an expression, from its first segment
    /// `name`, as rustc resolves it (D711): `core::thread::sleep` is
    /// rustc's E0433, since core has no `thread`, and an unstable item is
    /// E0658. A local or an import of that name is the program's.
    #[inline(never)]
    pub(super) fn check_std_path(&self, name: &str, name_span: Span) -> Result<(), Error> {
        if self.models.get(name).is_some()
            || self.models.import(name).is_some()
            || self.bindings.contains_key(name)
        {
            return Ok(());
        }
        let (path, reference, next) = self.peek_path(name, name_span);
        let kind = match next {
            Some(Token::LeftParen) => "function",
            _ => "value",
        };
        let checked = rawr_resolve::std_path::check(
            &path,
            rawr_runtime::std_table::Namespace::Value,
            kind,
            reference,
        );
        // A std type's method Rawr doesn't run by its path is the method on
        // its first argument, which it may (`std_type_method`).
        if checked.is_err()
            && matches!(next, Some(Token::LeftParen))
            && self.std_type_method(&path, reference)
        {
            return Ok(());
        }
        checked.map(|_| ())
    }

    /// Whether `path` names a method of a std type, as
    /// `std::fmt::Formatter::write_str` does: one that takes `self`, or one
    /// the table doesn't list, as a trait impl's. It is the method on its
    /// first argument. An associated function, as `String::from`, has no
    /// receiver to be called on.
    pub(super) fn std_type_method(&self, path: &str, reference: Span) -> bool {
        let Some((owner, _)) = path.rsplit_once("::") else {
            return false;
        };
        let method = match rawr_resolve::std_path::check(
            path,
            rawr_runtime::std_table::Namespace::Value,
            "function",
            reference,
        ) {
            Err(_) => true,
            Ok(Some(rawr_runtime::std_table::Resolved::Member {
                member: Some(member),
                ..
            })) => member.receiver().is_some(),
            Ok(_) => false,
        };
        method
            && matches!(
                rawr_resolve::std_path::check(owner, rawr_runtime::std_table::Namespace::Type, "type", reference),
                Ok(Some(rawr_runtime::std_table::Resolved::Path(resolved))) if resolved.is_type()
            )
    }

    /// The std path `segments` name: as written when no `use` binds the
    /// first, or through the std module a `use` binds it to, as
    /// `fmt::Formatter` after `use std::fmt`. `None` for a path through any
    /// other import.
    pub(super) fn std_module_path(&self, segments: &[(ImmutableString, Span)]) -> Option<String> {
        let written = segments
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join("::");
        let first = segments.first()?.0.as_str();
        let Some(binding) = self.models.import(first) else {
            return Some(written);
        };
        let root = binding.qualified.split("::").next().unwrap_or_default();
        (matches!(binding.target, item::Import::Module) && rawr_runtime::std_table::is_root(root))
            .then(|| format!("{}{}", binding.qualified, &written[first.len()..]))
    }

    /// The path ahead from its first segment `name`, which is read: its
    /// segments up to a turbofish or anything else, their span, and the
    /// token after them, which is the `::` of a turbofish (#1980).
    pub(super) fn peek_path(&self, name: &str, name_span: Span) -> (String, Span, Option<Token>) {
        let mut ahead = self.input.clone();
        let mut path = name.to_owned();
        let mut end = name_span.end();
        let mut next = ahead.next();
        loop {
            let Some((Token::DoubleColon, _)) = next else {
                break;
            };
            // `super::super::f` goes on through its second `super`.
            let leading = path.split("::").all(|segment| segment == "super");
            let Some((segment, position)) =
                ahead
                    .clone()
                    .next()
                    .and_then(|(token, position)| match token {
                        Token::Identifier(segment) => Some((segment, position)),
                        Token::Reserved(keyword) if leading && keyword.as_str() == "super" => {
                            Some((keyword, position))
                        }
                        _ => None,
                    })
            else {
                break;
            };
            ahead.next();
            path.push_str("::");
            path.push_str(segment.as_str());
            end = text_end(position, segment.as_str());
            next = ahead.next();
        }
        (
            path,
            span(name_span.start(), end),
            next.map(|(token, _)| token),
        )
    }

    /// rawr's error for a use of `name`, which no local, item or import of
    /// the program's names, when it is a std item Rawr can't run yet: a
    /// path into std, a name a `use` brought in from std, or one of std's
    /// prelude (D712.1).
    pub(super) fn std_not_yet(&self, name: &str, reference: Span) -> Option<Error> {
        let first = name.split("::").next().unwrap_or(name);
        let binding = self.models.import(first);
        let qualified = rawr_resolve::std_path::qualified(
            name,
            binding.map(|binding| binding.qualified.as_str()),
        )?;
        // A prelude name reads as written; another as its std path.
        let shown = if binding.is_none() && !rawr_runtime::std_table::is_root(first) {
            name
        } else {
            qualified.as_str()
        };
        rawr_resolve::std_path::not_yet(
            &qualified,
            shown,
            rawr_runtime::std_table::Namespace::Value,
            reference,
        )
    }

    /// rustc's E0658 when a further type argument follows the `read` ones
    /// of the builtin `name` and fills an unstable parameter, as `Vec<T,
    /// A>`'s `A` does.
    pub(super) fn unstable_argument(
        &mut self,
        name: &str,
        read: usize,
        at: Span,
    ) -> Result<(), Error> {
        if !matches!(self.peek(), Token::Comma) {
            return Ok(());
        }
        match rawr_resolve::std_path::unstable_argument(name, read, at) {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// rawr's error for a type `name` a `use` brought in from std, which
    /// Rawr has no representation for yet (D712.1).
    pub(super) fn std_type_not_yet(&self, name: &str, reference: Span) -> Option<Error> {
        let binding = self.models.import(name)?;
        rawr_resolve::std_path::not_yet(
            &binding.qualified,
            &binding.qualified,
            rawr_runtime::std_table::Namespace::Type,
            reference,
        )
    }

    /// The std free function the path ahead from its first segment `name`
    /// names, by its path, through a `use` (`identity` after `use
    /// std::convert::identity;`) or from std's prelude, when rawr runs it
    /// here: called, one whose body rawr has (`Body`); named as a
    /// value, any one the facade doesn't bind, which is the closure that
    /// calls it, as a fn item coerces to one. `None` for a name the program
    /// binds, a turbofish of a function that makes no iterator, or any
    /// other path.
    #[inline(never)]
    pub(super) fn std_function(&self, name: &str, name_span: Span) -> Option<StdFunction> {
        if self.bindings.contains_key(name)
            || self.generics.contains_key(name)
            || self.models.get(name).is_some()
            || self.models.function(name).is_some()
        {
            return None;
        }
        let (written, reference, next) = self.peek_path(name, name_span);
        let skip = 2 * (written.split("::").count() - 1);
        // `iter::empty::<u8>()`: a turbofish, then its call.
        let turbofish = matches!(next, Some(Token::DoubleColon));
        let called = match turbofish {
            true => self.called_after_turbofish(skip),
            false => matches!(next, Some(Token::LeftParen | Token::Unit)),
        };
        if turbofish && !called {
            return None;
        }
        let binding = self.models.import(name);
        if binding.is_some_and(|binding| {
            !rawr_runtime::std_table::is_root(
                binding.qualified.split("::").next().unwrap_or_default(),
            )
        }) {
            return None;
        }
        let qualified = rawr_resolve::std_path::qualified(
            &written,
            binding.map(|binding| binding.qualified.as_str()),
        )?;
        let segments = qualified.split("::").collect::<Vec<_>>();
        let rawr_runtime::std_table::Resolved::Path(path) =
            rawr_runtime::std_table::resolve(&segments, rawr_runtime::std_table::Namespace::Value)
                .ok()?
        else {
            return None;
        };
        if path.kind != "fn" || path.stability != rawr_runtime::std_table::Stability::Stable {
            return None;
        }
        let use_ = if called {
            let body = Body::of(path.definition)?;
            if turbofish && !matches!(body, Body::Iterator(_) | Body::TypeName) {
                return None;
            }
            Use::Call(body)
        } else {
            let facade = rawr_resolve::std_reexport(&qualified, &self.models.host);
            self.models
                .host
                .entry(&facade)
                .is_none()
                .then_some(Use::Value)?
        };
        let declaration = rawr_runtime::std_table::item(path.definition)?.declaration();
        let inputs = rawr_runtime::std_table::split_list(
            rawr_runtime::std_table::Declared::parse(declaration)?.inputs,
        )
        .into_iter()
        .filter(|input| !input.trim().is_empty())
        .count();
        Some(StdFunction {
            skip,
            turbofish,
            written,
            reference,
            use_,
            inputs,
        })
    }

    /// Whether the turbofish after the path's `skip` tokens ahead closes
    /// before a call's `(`.
    pub(super) fn called_after_turbofish(&self, skip: usize) -> bool {
        let mut ahead = self.input.clone().skip(skip);
        if !matches!(ahead.next(), Some((Token::DoubleColon, _)))
            || !matches!(ahead.next(), Some((Token::LessThan, _)))
        {
            return false;
        }
        let mut depth = 1_usize;
        while depth > 0 {
            depth = match ahead.next() {
                Some((Token::LessThan, _)) => depth + 1,
                Some((Token::GreaterThan, _)) => depth - 1,
                Some((Token::RightShift, _)) => depth.saturating_sub(2),
                Some((Token::EOF, _)) | None => return false,
                Some(_) => depth,
            };
        }
        matches!(ahead.next(), Some((Token::LeftParen | Token::Unit, _)))
    }

    /// The std function `function` names from its first segment, which is
    /// read: its call, or the closure that calls it (`std_function`).
    pub(super) fn parse_std_function(
        &mut self,
        function: StdFunction,
    ) -> Result<ParsedExpr, Error> {
        for _ in 0..function.skip {
            self.next();
        }
        if function.turbofish {
            self.next();
            self.next();
            self.pending_turbofish = Some(self.parse_turbofish_types()?);
        }
        let Use::Call(body) = function.use_ else {
            return self.function_value_closure(
                &function.written,
                function.inputs,
                None,
                function.reference,
            );
        };
        match body {
            Body::Iterator(constructor) => {
                self.parse_iterator_source(constructor, &function.written, function.reference)
            }
            Body::Identity => self.parse_identity(&function),
            Body::TypeName => self.parse_type_name(&function),
            Body::SliceFromMut => self.parse_slice_from_mut(&function),
        }
    }

    /// The call of `core::slice::from_mut`, its path read: the view of the
    /// one element the borrowed place is (`eval::view::SINGLE`), so a
    /// write through the slice reaches the place, as core's
    /// `from_raw_parts_mut(s, 1)` does.
    fn parse_slice_from_mut(&mut self, function: &StdFunction) -> Result<ParsedExpr, Error> {
        // Given whole to a call's `&mut [T]` parameter, which stores the
        // element back when it returns.
        let argument = self.mutable_borrow == Some(self.expression_stack.len());
        let (arguments, end) =
            self.parse_borrowing_arguments(&format!("`{}` arguments", function.written))?;
        let call = span(function.reference.start(), end);
        let [value] = <[ParsedExpr; 1]>::try_from(arguments).map_err(|arguments| {
            Error::argument_count(
                rawr_resolve::Callee::Function,
                function.written.clone(),
                1,
                arguments.len(),
                call,
            )
        })?;
        let element = self.inference.fresh();
        let borrowed = Ty::Reference {
            mutable: true,
            target: Box::new(element.clone()),
        };
        self.require_type(&borrowed, &value.ty, value.span)?;
        let element = self.inference.resolve(&element);
        let refused = || Error::UnsupportedNominalSyntax {
            construct: rawr_resolve::Unsupported::said(
                "`slice::from_mut` of this place other than as a call's argument: not \
                 supported in Rawr yet",
            ),
            source: value.span,
        };
        let (binding, base) = match &value.lvalue {
            Some(Lvalue::Binding { binding, .. }) => {
                (binding.clone(), origin::Fragment::plain(binding.as_str()))
            }
            Some(Lvalue::Place { binding, place, .. }) => (binding.clone(), place.clone()),
            Some(Lvalue::Field(field)) => (field.binding.clone(), field.place()),
            _ => return Err(refused()),
        };
        if !argument || !matches!(self.peek(), Token::Comma | Token::RightParen) {
            return Err(refused());
        }
        let slice = Ty::sequence(sequence::Kind::Slice, element);
        let ty = Ty::Reference {
            mutable: true,
            target: Box::new(slice.clone()),
        };
        let lvalue = Lvalue::Slice(Box::new(lvalue::Slice {
            binding,
            ty: slice,
            base,
            low: "0".into(),
            high: "1".into(),
            inclusive: false,
            open: function.reference.start(),
            single: value.lvalue.clone().map(Box::new),
        }));
        let source = value.rendered_source().surrounded("[", "]");
        let mut sliced = self.operator_expr(source, ty, call);
        sliced.lvalue = Some(lvalue);
        Ok(sliced)
    }

    /// The call of `core::any::type_name::<T>()`, its path read: rustc's
    /// name of `T`, known where the body is read, as a monomorphised body
    /// knows it. A type rawr can't spell as rustc does is refused.
    fn parse_type_name(&mut self, function: &StdFunction) -> Result<ParsedExpr, Error> {
        let types = self.pending_turbofish.take().unwrap_or_default();
        let (arguments, end) =
            self.parse_call_arguments(&format!("`{}` arguments", function.written))?;
        let call = span(function.reference.start(), end);
        if !arguments.is_empty() {
            return Err(Error::argument_count(
                rawr_resolve::Callee::Function,
                function.written.clone(),
                0,
                arguments.len(),
                call,
            ));
        }
        let ty = match types.as_slice() {
            [ty] => self.inference.resolve(ty),
            _ => self.inference.fresh(),
        };
        let Some(name) = self.rustc_type_name(&ty) else {
            return Err(Error::UnsupportedNominalSyntax {
                construct: rawr_resolve::Unsupported::construct(format!(
                    "`std::any::type_name` of `{}`",
                    ty.name(&self.models)
                ))
                .with_help(
                    "rawr spells std's types, the program's own and a crate's by their path",
                ),
                source: call,
            });
        };
        self.flow().set_origins(call, Vec::new());
        Ok(self.literal(format!("{name:?}"), Ty::Str, call))
    }

    /// `ty` as rustc's `type_name` spells it: each nominal type by the path
    /// of its definition, with its type arguments and no lifetimes. `None`
    /// for a type still open, a generic parameter, or one whose definition
    /// path rawr doesn't know.
    fn rustc_type_name(&self, ty: &Ty) -> Option<String> {
        self.spelled(ty, Spelling::TypeName)
    }

    /// `ty` spelled as `spelling` says, each type argument too.
    pub(super) fn spelled(&self, ty: &Ty, spelling: Spelling) -> Option<String> {
        let list = |types: &[Ty]| {
            types
                .iter()
                .map(|ty| self.spelled(ty, spelling))
                .collect::<Option<Vec<_>>>()
                .map(|names| names.join(", "))
        };
        let applied = |head: &str, arguments: &[Ty]| match arguments {
            [] => Some(head.to_owned()),
            arguments => Some(format!("{head}<{}>", list(arguments)?)),
        };
        match ty {
            Ty::Never => Some("!".into()),
            Ty::Unit => Some("()".into()),
            Ty::UnsizedStr => Some("str".into()),
            Ty::Str => Some("&str".into()),
            // A literal's type still open is rustc's default for it, which
            // the program's `TypeId::of` observes.
            Ty::Int(Int::Var(_)) if spelling == Spelling::Key => Some("i32".into()),
            Ty::Float(Float::Var(_)) if spelling == Spelling::Key => Some("f64".into()),
            Ty::Const(value) if spelling == Spelling::Key => Some(value.to_string()),
            Ty::Reference { mutable, target } => Some(format!(
                "&{}{}",
                if *mutable { "mut " } else { "" },
                self.spelled(target, spelling)?
            )),
            Ty::Tuple(members) => match &members[..] {
                [one] => Some(format!("({},)", self.spelled(one, spelling)?)),
                members => Some(format!("({})", list(members)?)),
            },
            Ty::Array {
                element,
                kind: sequence::Kind::Array(sequence::Length::Fixed(length)),
            } => Some(format!("[{}; {length}]", self.spelled(element, spelling)?)),
            Ty::Array {
                element,
                kind: sequence::Kind::Slice,
            } => Some(format!("[{}]", self.spelled(element, spelling)?)),
            Ty::Script(definition, arguments) => {
                let key = self
                    .models
                    .definition(*definition)
                    .definition()
                    .key()
                    .clone();
                // A crate module a body reaches from the program is one
                // module the program names by its crate's path, as
                // `__rawr_crate____rawr_source_iced_widget__button` is
                // iced_widget's `button`, whose private `State` a body run
                // from source keys by that path (#2810).
                let modules = match key.modules().split_first() {
                    Some((first, rest))
                        if let Some(path) = rawr_runtime::naming::path_of(first) =>
                    {
                        path.into_iter()
                            .map(ImmutableString::from)
                            .chain(rest.iter().cloned())
                            .collect::<Vec<_>>()
                    }
                    _ => key.modules().to_vec(),
                };
                let modules = modules.as_slice();
                // A crate module's item rawr reads from source is under the
                // program's hidden dependency on its crate, whose path from
                // the crate's root is the item's own. rustc's `type_name`
                // has no such module.
                let root = match modules.first().map(ImmutableString::as_str) {
                    Some(first) if spelling == Spelling::Key => first
                        .strip_prefix(super::type_id::SOURCE_CRATE)
                        .map(|krate| (krate.to_owned(), 1)),
                    _ => None,
                };
                // One that the floor holds is its definition's identity, as
                // its native form is keyed: one key for every form of a
                // type (D1191.1).
                #[cfg(feature = "rust-import")]
                if root.is_some()
                    && let Some(identity) = self.floor_identity(modules, key.name())
                {
                    return applied(&super::type_id::identity_key(&identity), arguments);
                }
                let (root, skipped) = root.unwrap_or_else(|| (self.crate_root(), 0));
                if modules[skipped..]
                    .iter()
                    .any(|module| module.starts_with("__rawr"))
                {
                    return None;
                }
                let path = std::iter::once(root.as_str())
                    .chain(modules[skipped..].iter().map(ImmutableString::as_str))
                    .chain(std::iter::once(key.name()))
                    .collect::<Vec<_>>()
                    .join("::");
                applied(&path, arguments)
            }
            // A crate's type is its definition's identity, which every path
            // to it shares; a type Rawr's std holds as its Rust value is its
            // facade path, which the runtime knows the real id of
            // (`std_value::type_id`).
            #[cfg(feature = "rust-import")]
            Ty::Host { proof, arguments } if spelling == Spelling::Key => {
                let head = match proof.definition.identity().imported() {
                    Some(identity) => super::type_id::identity_key(identity),
                    None => proof.definition.path().to_string(),
                };
                applied(&head, arguments)
            }
            #[cfg(feature = "rust-import")]
            Ty::Host { proof, arguments } => {
                // A type rawr names by the alias that is its only name is
                // the alias's target to rustc, as `widgets::Renderer` is
                // `fallback::Renderer<backend::Gpu, backend::Soft>`.
                if let Some(spelled) = proof.definition.spelled() {
                    return Some(spelled.to_string());
                }
                let path = proof.definition.path();
                let path = path.split("::").collect::<Vec<_>>();
                if path.iter().any(|segment| segment.starts_with("__rawr")) {
                    return None;
                }
                applied(&path.join("::"), arguments)
            }
            ty => {
                let (definition, arguments) = super::std_impl::std_definition(ty)?;
                applied(definition, &arguments)
            }
        }
    }

    /// The call of `core::convert::identity`, its path read: `fn
    /// identity<T>(x: T) -> T { x }`, as core writes it.
    fn parse_identity(&mut self, function: &StdFunction) -> Result<ParsedExpr, Error> {
        let (arguments, end) =
            self.parse_call_arguments(&format!("`{}` arguments", function.written))?;
        let call = span(function.reference.start(), end);
        let [mut value] = <[ParsedExpr; 1]>::try_from(arguments).map_err(|arguments| {
            Error::argument_count(
                rawr_resolve::Callee::Function,
                function.written.clone(),
                1,
                arguments.len(),
                call,
            )
        })?;
        self.move_local(&mut value)?;
        let ty = self.inference.resolve(&value.ty);
        Ok(self.operator_expr(value.rendered_source(), ty, call))
    }

    /// A call of `std::mem`'s `swap`, `replace` or `take` at `name`, by
    /// its path (`std::mem::swap`, `mem::swap`) or imported (`swap`): the
    /// function and the tokens before its name.
    #[inline(never)]
    pub(super) fn mem_path(&mut self, name: &str) -> Option<(&'static str, usize)> {
        let tokens: [&Token; 5] = std::array::from_fn(|index| {
            let next = self.input.ahead(index);
            next.map_or(&Token::EOF, |(token, _)| token)
        });
        let function = |token: &Token| match token {
            Token::Identifier(name) => ["swap", "replace", "take", "size_of", "size_of_val"]
                .into_iter()
                .find(|function| *function == name.as_str()),
            _ => None,
        };
        // `std::mem::drop(x)` and `mem::drop(x)` are the prelude's `drop`.
        let qualified = |token: &Token| match token {
            Token::Identifier(name) if name.as_str() == "drop" => Some("drop"),
            token => function(token),
        };
        // Free, or imported from `std::mem` (`use std::mem::{self, swap}`).
        let unbound = |this: &Self, name: &str| {
            this.models.get(name).is_none()
                && this.models.function(name).is_none()
                && this.models.import(name).is_none_or(|binding| {
                    let path = binding.qualified.as_str();
                    let path = path.strip_suffix(name).unwrap_or(path);
                    matches!(path, "std::" | "core::" | "std::mem::" | "core::mem::")
                })
                && !this.bindings.contains_key(name)
        };
        let mem =
            |token: &Token| matches!(token, Token::Identifier(name) if name.as_str() == "mem");
        // `mem::swap(..)` names the module a `use` binds, as rustc reads
        // it: with none, `mem` names nothing (E0433, #808).
        let module = |this: &Self| {
            this.models.get("mem").is_none()
                && this.models.function("mem").is_none()
                && !this.bindings.contains_key("mem")
                && this.models.import("mem").is_some_and(|binding| {
                    matches!(binding.qualified.as_str(), "std::mem" | "core::mem")
                })
        };
        let (function, skip) = match name {
            "std" | "core"
                if *tokens[0] == Token::DoubleColon
                    && mem(tokens[1])
                    && *tokens[2] == Token::DoubleColon =>
            {
                (qualified(tokens[3])?, 4)
            }
            "mem" if *tokens[0] == Token::DoubleColon && module(self) => (qualified(tokens[1])?, 2),
            name if unbound(self, name) => {
                (function(&Token::Identifier(Box::new(name.into())))?, 0)
            }
            _ => return None,
        };
        let next = if function == "size_of" {
            Token::DoubleColon
        } else {
            Token::LeftParen
        };
        (*tokens[skip] == next).then_some((function, skip))
    }

    /// A call of `std::thread::sleep` at `name`, by its path or imported
    /// (`use std::thread;`, `use std::thread::sleep;`): the tokens before
    /// its name.
    #[inline(never)]
    pub(super) fn sleep_path(&mut self, name: &str) -> Option<usize> {
        let tokens: [&Token; 5] = std::array::from_fn(|index| {
            let next = self.input.ahead(index);
            next.map_or(&Token::EOF, |(token, _)| token)
        });
        let named = |token: &Token, wanted: &str| matches!(token, Token::Identifier(name) if name.as_str() == wanted);
        // Imported from `std::thread`, and not a local item or binding.
        let imported = |this: &Self, name: &str, from: &[&str]| {
            this.models.get(name).is_none()
                && this.models.function(name).is_none()
                && !this.bindings.contains_key(name)
                && this.models.import(name).is_some_and(|binding| {
                    let path = binding.qualified.as_str();
                    from.contains(&path.strip_suffix(name).unwrap_or(path))
                })
        };
        let skip = match name {
            "std" | "core"
                if *tokens[0] == Token::DoubleColon
                    && named(tokens[1], "thread")
                    && *tokens[2] == Token::DoubleColon
                    && named(tokens[3], "sleep") =>
            {
                4
            }
            "thread"
                if *tokens[0] == Token::DoubleColon
                    && named(tokens[1], "sleep")
                    && imported(self, name, &["std::", "core::"]) =>
            {
                2
            }
            "sleep" if imported(self, name, &["std::thread::", "core::thread::"]) => 0,
            _ => return None,
        };
        matches!(tokens[skip], Token::LeftParen).then_some(skip)
    }

    /// `size_of::<T>()` and `size_of_val(&value)`: rustc's size in bytes of
    /// a number, `bool`, `char`, `()` or an array of them. Another type's
    /// layout is rustc's own choice, so it is refused.
    #[inline(never)]
    pub(super) fn parse_size_of(
        &mut self,
        function: &str,
        name_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let ty = if function == "size_of" {
            self.expect(Token::DoubleColon, "'::' after `size_of`")?;
            self.expect(Token::LessThan, "'<' after `size_of::`")?;
            let ty = self.parse_local_type()?;
            self.expect_close_angle("'>' after `size_of`'s type")?;
            ty
        } else {
            self.inference.fresh()
        };
        let (mut arguments, end) = self.parse_call_arguments("`std::mem` arguments")?;
        let call = span(name_span.start(), end);
        let count = usize::from(function == "size_of_val");
        if arguments.len() != count {
            return Err(Error::argument_count(
                Callee::Function,
                rawr_resolve::Qualified("std::mem", function).to_string(),
                count,
                arguments.len(),
                call,
            ));
        }
        let ty = match arguments.first_mut() {
            Some(argument) => {
                let expected = Ty::Reference {
                    mutable: false,
                    target: Box::new(ty.clone()),
                };
                self.coerce_expr(&expected, argument)?;
                self.inference.resolve(&ty)
            }
            None => self.inference.resolve(&ty),
        };
        let Some(size) = primitive_size(&ty) else {
            return Err(Error::UnsupportedNominalSyntax {
                construct: rawr_resolve::Unsupported::construct(format!(
                    "`std::mem::{function}` of `{}`, whose layout is rustc's own,",
                    ty.name(&self.models)
                ))
                .with_help(
                    "only numbers, `bool`, `char`, `()` and arrays of them have a size in Rawr",
                ),
                source: call,
            });
        };
        // The argument is still evaluated, for its effects.
        let mut source = origin::Fragment::plain("{ ");
        if let Some(argument) = arguments.first() {
            source.push(argument.rendered_source());
            source.push_text("; ");
        }
        source.push_text(format!("{size} }}"));
        Ok(self.operator_expr(source, Ty::Int(Int::Usize), call))
    }

    /// `swap(&mut a, &mut b)`, `replace(&mut a, value)` (the old value) and
    /// `take(&mut a)` (the old value, `a` left as its `Default`).
    #[inline(never)]
    pub(super) fn parse_mem_call(
        &mut self,
        function: &str,
        name_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let (mut arguments, end) = self.parse_borrowing_arguments("`std::mem` arguments")?;
        let call = span(name_span.start(), end);
        let count = if function == "take" { 1 } else { 2 };
        if arguments.len() != count {
            return Err(Error::argument_count(
                Callee::Function,
                rawr_resolve::Qualified("std::mem", function).to_string(),
                count,
                arguments.len(),
                call,
            ));
        }
        let borrowed = if function == "swap" { 2 } else { 1 };
        let places = self.mutable_arguments(&arguments, 0..borrowed)?;
        let Ty::Reference { target, .. } = self.inference.resolve(&places[0].ty) else {
            unreachable!("a `&mut` place has a reference type");
        };
        let target = *target;
        if function == "swap" {
            let expected = Ty::Reference {
                mutable: true,
                target: Box::new(target.clone()),
            };
            self.require_type(&expected, &places[1].ty, places[1].span)?;
        } else if function == "replace" {
            self.coerce_expr(&target, &mut arguments[1])?;
        }
        // A crate value may be one native code lent, which only the
        // operation reaches where native code holds it (D1193.1).
        let lent = !matches!(places[0].lvalue, Some(Lvalue::Slice(_)))
            && matches!(target, Ty::Host { .. });
        if lent || matches!(target, Ty::Array { .. } | Ty::String) {
            let helper = self.push_op(Op::Prelude(PreludeOp::Memory));
            let operand = if function == "take" {
                if !self.type_provides(&target, capability::Kind::Default) {
                    return Err(Error::MissingCapability {
                        owner: target.name(&self.models),
                        capability: "Default".into(),
                        operation: call,
                        derive: matches!(target, Ty::Script(..)),
                        declared: self.declared_name(&target),
                        required_by: None,
                        formatted: None,
                        chain: rawr_resolve::Chain::default(),
                    });
                }
                self.default_source(&target, call)?
            } else {
                arguments[1].rendered_source()
            };
            let code = match function {
                "take" => 0,
                "replace" => 1,
                _ => 2,
            };
            let mut source = if places[0].lvalue.is_none() && !self.is_receiver(&places[0]) {
                places[0].rendered_source().surrounded("(", ")")
            } else {
                self.keyed_place(&places[0])?
            };
            source.push_text(format!(".{helper}({code}, "));
            source.push(operand);
            source.push_text(")");
            if function == "swap" {
                // Two native places swap where they are (`Swapped`); else
                // the second place takes the first's old value.
                let old = self.temporary("swapped");
                let swapped = self.prelude_op(PreludeOp::Swapped, [old.as_str().into()]);
                source = source.surrounded(&format!("{{ let {old} = "), "; if !");
                source.push(swapped);
                source.push_text(" { ");
                source.push(self.store_into(&places[1], &old)?);
                source.push_text(" } }");
            }
            return Ok(self.operator_expr(
                source,
                if function == "swap" { Ty::Unit } else { target },
                call,
            ));
        }
        let old = self.temporary("old");
        let mut source = origin::Fragment::plain(format!("{{ let {old} = "));
        source.push(places[0].rendered_source());
        source.push_text("; ");
        let ty = match function {
            "swap" => {
                let other = self.temporary("other");
                source.push_text(format!("let {other} = "));
                source.push(places[1].rendered_source());
                source.push_text("; ");
                source.push(self.store_into(&places[0], &other)?);
                source.push_text(" ");
                source.push(self.store_into(&places[1], &old)?);
                source.push_text(" }");
                Ty::Unit
            }
            "replace" => {
                let new = self.temporary("new");
                source.push_text(format!("let {new} = "));
                source.push(arguments[1].rendered_source());
                source.push_text("; ");
                source.push(self.store_into(&places[0], &new)?);
                source.push_text(format!(" {old} }}"));
                target
            }
            _ => {
                if !self.type_provides(&target, capability::Kind::Default) {
                    return Err(Error::MissingCapability {
                        owner: target.name(&self.models),
                        capability: "Default".into(),
                        operation: call,
                        derive: matches!(target, Ty::Script(..)),
                        declared: self.declared_name(&target),
                        required_by: None,
                        formatted: None,
                        chain: rawr_resolve::Chain::default(),
                    });
                }
                let new = self.temporary("new");
                let default = self.default_source(&target, call)?;
                source.push_text(format!("let {new} = "));
                source.push(default);
                source.push_text("; ");
                source.push(self.store_into(&places[0], &new)?);
                source.push_text(format!(" {old} }}"));
                target
            }
        };
        Ok(self.operator_expr(source, ty, call))
    }

    /// The path ahead, when it names a std item through a crate's re-export
    /// of it, as `serde::__private::Some` does, read as that item's own path
    /// (`std_alias`), so a pattern or an expression names the item (#593).
    pub(super) fn splice_std_alias(&mut self) {
        let start = self.position();
        let Token::Identifier(first) = self.peek() else {
            return;
        };
        if !matches!(self.peek_second(), Token::DoubleColon) {
            return;
        }
        let first = ImmutableString::from(first.as_str());
        // `Maybe::Some(x)` after `use std::option::Option as Maybe;`.
        if let Some(spelling) = self.prelude_alias(&first) {
            self.next();
            self.splice_tokens(vec![(Token::Identifier(Box::new(spelling.into())), start)]);
            return;
        }
        let mut ahead = self.input.clone();
        ahead.next();
        let mut path = first.to_string();
        while let Some((Token::DoubleColon, _)) = ahead.next() {
            let Some((Token::Identifier(segment), _)) = ahead.next() else {
                break;
            };
            path.push_str("::");
            path.push_str(segment.as_str());
        }
        let Some(std) = self.std_alias(&first, &path) else {
            return;
        };
        self.next();
        for _ in 1..path.split("::").count() {
            self.next();
            self.next();
        }
        let mut tokens = Vec::new();
        for segment in std.split("::") {
            if !tokens.is_empty() {
                tokens.push((Token::DoubleColon, start));
            }
            tokens.push((Token::Identifier(Box::new(segment.into())), start));
        }
        self.splice_tokens(tokens);
    }

    /// Whether a path's first segment `root` names nothing in scope: no
    /// crate the program reaches, no `use`, item or local of that name.
    pub(super) fn unresolved_root(&self, root: &str) -> bool {
        !matches!(root, "std" | "core" | "crate" | "self" | "super")
            && self.models.host.entry(root).is_none()
            && self.models.import(root).is_none()
            && self.models.get(root).is_none()
            && self.models.function(root).is_none()
            && !self.bindings.contains_key(root)
            && self
                .models
                .crates
                .as_ref()
                .is_none_or(|crates| crates.reach(root, Span::default()).is_err())
    }

    /// rustc's E0433 for the path `segments`, whose first segment names
    /// nothing in scope (`unresolved_root`), with the items it offers to
    /// import (#808) where std has a module of that name: for a path of
    /// three segments or more, the items named as its second, which the
    /// path then names directly; for one of two, those modules. None for a
    /// first segment no std module has, as `tokio` (#1149).
    pub(super) fn unresolved_root_error(&self, segments: &[(ImmutableString, Span)]) -> Error {
        let (root, root_span) = &segments[0];
        let modules = rawr_resolve::imports::std(root, Wanted::Path)
            .filter(|candidate| candidate.noun == "module")
            .collect::<Vec<_>>();
        let imports = match segments {
            _ if modules.is_empty() => Box::default(),
            [_, (item, item_span), _, ..] => {
                let mut candidates = self.own_candidates(item, Wanted::Path);
                candidates.extend(rawr_resolve::imports::std(item, Wanted::Path));
                Imports::new(candidates, self.models.use_placement()).with_direct(
                    rawr_resolve::Direct {
                        name: item.clone(),
                        prefix: Span::new(root_span.start(), item_span.start()),
                    },
                )
            }
            _ => Imports::new(modules, self.models.use_placement()),
        };
        Error::UnknownType {
            name: root.clone(),
            reference: Span::new(root_span.start(), text_end(root_span.start(), root)),
            path: true,
            imports,
        }
    }

    /// The std macro the path ahead names, from its first segment `first`,
    /// which is read: `concat` of `std::concat!`, or of a crate's re-export
    /// of it, as tracing's `$crate::__macro_support::concat!`. The rest of
    /// the path is taken, so its `!` is next. `None`, and nothing taken, for
    /// a path that names no std macro.
    pub(super) fn std_macro_path(
        &mut self,
        first: &str,
        first_span: Span,
    ) -> Option<ImmutableString> {
        if !matches!(self.peek(), Token::DoubleColon) {
            return None;
        }
        let (path, _, next) = self.peek_path(first, first_span);
        if next != Some(Token::Bang) {
            return None;
        }
        let local = self.bindings.contains_key(first)
            || self.models.get(first).is_some()
            || self.models.import(first).is_some();
        // A macro is std's at its crate's root, wherever it is defined:
        // core's `format_args` is `core::macros::builtin::format_args`.
        let std = if rawr_runtime::std_table::is_root(first) && !local {
            path.clone().into()
        } else {
            self.std_alias(&first.into(), &path)?
        };
        let name = std.rsplit("::").next()?;
        if !rawr_resolve::std_path::is_macro(&format!("std::{name}")) {
            return None;
        }
        let name = ImmutableString::from(name);
        for _ in 0..2 * path.matches("::").count() {
            self.next();
        }
        Some(name)
    }

    /// The miss of the crate's macro path ahead, from its first segment
    /// `first` at `position`, which is read: tracing's
    /// `$crate::__macro_support::file!` inside `concat!` before the
    /// re-export is known, as an expression's path misses it, so it is
    /// asked for. `None` for a path that names something or no crate.
    pub(super) fn macro_path_miss(&mut self, first: &str, position: Position) -> Option<Error> {
        if !matches!(self.peek(), Token::DoubleColon) || self.bindings.contains_key(first) {
            return None;
        }
        let (path, path_span, next) = self.peek_path(first, point_span(position));
        if next != Some(Token::Bang) || rawr_runtime::std_table::is_root(first) {
            return None;
        }
        let qualified = match self.models.import(first) {
            Some(binding) => format!("{}{}", binding.qualified, &path[first.len()..]),
            None if self.models.host.entry(first).is_some() => path,
            None => return None,
        };
        if self.models.host_items(&qualified).is_some() {
            return None;
        }
        let (module, item) = qualified.rsplit_once("::")?;
        Some(Error::NotInModule {
            module: module.into(),
            item: item.into(),
            reference: path_span,
        })
    }

    /// The tokens of the std path the path at `span` names through this
    /// crate's imports, written from std's root (`::std::fmt::Formatter`
    /// of `super::fmt::Formatter` after the parent's `use std::fmt;`), as
    /// the resolver spells it. `None` for any other path.
    pub(super) fn std_spelled(&self, span: Span) -> Option<Vec<(Token, Position)>> {
        let spelled = self.models.qualified_rust(span)?;
        if !rawr_runtime::std_table::is_root(spelled.first()?) {
            return None;
        }
        let at = span.start();
        let mut tokens = Vec::with_capacity(spelled.len() * 2);
        for segment in spelled {
            tokens.push((Token::DoubleColon, at));
            tokens.push((Token::Identifier(Box::new(segment.as_str().into())), at));
        }
        Some(tokens)
    }

    /// The name rawr's spellings read the std type `path` names here by:
    /// `Option` for `std::option::Option`.
    pub(super) fn std_name_of(&self, path: &str) -> Option<&'static str> {
        rawr_resolve::std_path::check(
            &self.std_scoped(path)?,
            rawr_runtime::std_table::Namespace::Type,
            "type",
            Span::NONE,
        )
        .ok()
        .flatten()
        .and_then(rawr_resolve::std_path::spelling)
    }

    /// The prelude's name of the std type that `name`, a `use` binding of
    /// another name, imports: `String` for `Text` after `use
    /// std::string::String as Text;`, so a body reads `Text::from(..)` as
    /// `String::from(..)` (#810). `None` for a name a local, a generic or
    /// an item of the program declares, for any other import, and where
    /// the program shadows the prelude's name.
    pub(super) fn prelude_alias(&self, name: &str) -> Option<&'static str> {
        if self.bindings.contains_key(name) || self.models.import(name).is_none() {
            return None;
        }
        let spelling = self.std_name_of(name)?;
        let shadowed =
            self.models.get(spelling).is_some() || self.models.import(spelling).is_some();
        (spelling != name
            && !shadowed
            && rawr_runtime::std_table::prelude(rawr_resolve::std_path::EDITION)
                .any(|prelude| prelude.path.rsplit("::").next() == Some(spelling)))
        .then_some(spelling)
    }

    /// The std path `name`, whose first segment is `first`, names through a
    /// crate's re-export of it, when it is one.
    pub(super) fn std_alias(&self, first: &ImmutableString, name: &str) -> Option<ImmutableString> {
        if self.models.get(first).is_some() || self.bindings.contains_key(first.as_str()) {
            return None;
        }
        let qualified = match self.models.import(first) {
            Some(binding) => format!("{}{}", binding.qualified, &name[first.len()..]),
            None => name.to_owned(),
        };
        let std = self.models.host.std_alias(&qualified)?;
        if !rawr_runtime::std_table::is_root(std.split("::").next()?) || *std == *qualified {
            return None;
        }
        // An item defined in a private module, or a member of one, goes by
        // a path std writes.
        let std = match rawr_runtime::std_table::any(&std) {
            None => std::iter::once(std.len())
                .chain(std.rmatch_indices("::").map(|(end, _)| end))
                .find_map(|end| {
                    let public = rawr_runtime::std_table::public_path(&std[..end])?;
                    Some(ImmutableString::from(format!("{public}{}", &std[end..])))
                })
                .unwrap_or(std),
            Some(_) => std,
        };
        // A variant of a std enum Rawr represents, as `std::result::Result::
        // Ok`, goes by the enum's own name: `Result::Ok`. That name is the
        // prelude's, which no type of the program's shadows; a member of
        // another std type, as `std::time::Duration::from_secs` of a
        // crate's `Span`, goes by its std path (#344).
        let prelude = |name: &str| {
            self.models.get(name).is_none()
                && rawr_runtime::std_table::prelude(rawr_resolve::std_path::EDITION)
                    .any(|prelude| prelude.path.rsplit("::").next() == Some(name))
        };
        let spelled = |path: &str| {
            rawr_resolve::std_path::check(
                path,
                rawr_runtime::std_table::Namespace::Type,
                "type",
                Span::NONE,
            )
            .ok()
            .flatten()
            .and_then(rawr_resolve::std_path::spelling)
        };
        if let Some((owner, variant)) = std.rsplit_once("::")
            && let Some(name) = spelled(owner)
            && prelude(name)
        {
            return Some(format!("{name}::{variant}").into());
        }
        Some(std)
    }
}

/// A std free function a path names, which rawr runs there
/// (`Parser::std_function`).
pub(super) struct StdFunction {
    /// The path as the program writes it.
    written: String,
    /// The tokens after its first segment up to its last.
    skip: usize,
    /// Whether a turbofish follows its last segment.
    turbofish: bool,
    reference: Span,
    use_: Use,
    /// How many inputs std declares it with.
    inputs: usize,
}

/// How a path uses a std function rawr runs.
enum Use {
    /// Called, with the body rawr runs for it.
    Call(Body),
    /// Named as a value: the closure that calls it.
    Value,
}

/// A std function whose call rawr runs from its own body
/// (`Parser::parse_std_function`).
#[derive(Clone, Copy)]
enum Body {
    /// `core::convert::identity`.
    Identity,
    /// `core::slice::from_mut`.
    SliceFromMut,
    /// `core::any::type_name`.
    TypeName,
    /// `std::iter::repeat` and std::iter's other iterator sources.
    Iterator(iterator::Constructor),
}

impl Body {
    /// The body of the std function `definition`, when rawr has it.
    fn of(definition: &str) -> Option<Self> {
        match definition {
            "core::convert::identity" => Some(Self::Identity),
            "core::slice::raw::from_mut" => Some(Self::SliceFromMut),
            "core::any::type_name" => Some(Self::TypeName),
            _ => iterator::Constructor::of(definition).map(Self::Iterator),
        }
    }
}
