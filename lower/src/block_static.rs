//! Statics declared in a block, written or expanded (D862), and the keys a
//! `thread_local!` call in a block declares (`thread_local`). Each is named
//! only in its block. One of a native type is a place for the program's
//! life (`place::statics`), keyed by its site and its block's declarations,
//! and initialized the first time its block runs. One of another type keeps
//! its value in the interpreter, by the same key: its initializer runs at
//! its first read, and every read shares the value it made (#2519). One of
//! literals alone is its initializer at each read, as a constant is.
//!
//! A block's statics are all declared before any is initialized, and they
//! are initialized in order. An initializer may name a static not written
//! yet, itself or a sibling after it, as tracing's `META` and `__CALLSITE`
//! refer to each other. The statics written from then on, through the
//! write of the one named, are a cycle, which the runner builds as
//! `place::cycle` does (D865). Each needs its type's layout from the
//! import driver, with no pointer to a static inside an enum variant or a
//! union, or the cycle is refused.

use super::*;
use std::hash::{Hash, Hasher};

/// What a module's static a crate body declares is to its reads
/// ([`Parser::module_static`]).
pub(super) enum ModuleStatic {
    /// The crate's one instance, at the symbol rustc exported.
    Bound { symbol: ImmutableString, ty: Ty },
    /// Native code's, with no record to reach it by (#2798).
    Refused,
}

/// A static the blocks being parsed declare, as its name reads.
pub(super) struct Declared {
    name: ImmutableString,
    ty: Ty,
    kind: Kind,
}

enum Kind {
    /// A native place, by its key, and how far its block has come with it.
    Native {
        key: ImmutableString,
        progress: Progress,
    },
    /// A value in the interpreter: its initializer's tokens, and the key it
    /// is kept by, `None` for literals alone.
    Interpreted {
        value: Vec<(Token, Position)>,
        key: Option<ImmutableString>,
    },
    /// A `thread_local!` key of a `LocalKey<T>`, `T` the declared type: its
    /// initializer's tokens and the key each thread's value is found by.
    ThreadLocal {
        value: Vec<(Token, Position)>,
        key: ImmutableString,
    },
}

/// How far a block has come with one of its native statics.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Progress {
    /// Not written yet, and named by no initializer.
    Declared,
    /// Named by an initializer before it is written: the statics written
    /// from then on, through its own write, are a cycle (D865).
    Named,
    Written,
}

/// A native static's initializer, which runs once its block's statics are
/// all declared.
struct Initializer {
    name: ImmutableString,
    key: ImmutableString,
    ty: Ty,
    declaration: Span,
    value: Vec<(Token, Position)>,
}

/// A crate body's native static bound where native code holds it
/// (D1198.3): its key, and the symbol the floor exported it at.
struct Bound {
    name: ImmutableString,
    key: ImmutableString,
    symbol: ImmutableString,
    ty: Ty,
    declaration: Span,
}

/// One declaration taken out of a block: its tokens from `static` through
/// the `;`, and its attributes'.
struct Declaration {
    attributes: Vec<(Token, Position)>,
    tokens: Vec<(Token, Position)>,
}

impl Parser<'_> {
    /// Whether a `static` item, perhaps after attributes, starts the next
    /// statement.
    pub(super) fn static_ahead(&mut self) -> bool {
        let mut ahead = self.input.clone().map(|(token, _)| token);
        if !self.attribute_ahead() {
            return declares(&mut ahead);
        }
        loop {
            match ahead.next() {
                Some(Token::Hash) => {}
                Some(token) => return declares(&mut std::iter::once(token).chain(ahead)),
                None => return false,
            }
            let Some(Token::LeftBracket) = ahead.next() else {
                return false;
            };
            let mut depth = 0_usize;
            for token in ahead.by_ref() {
                match token {
                    Token::LeftBracket | Token::LeftParen | Token::LeftBrace => depth += 1,
                    Token::RightBracket if depth == 0 => break,
                    Token::RightBracket | Token::RightParen | Token::RightBrace => {
                        depth = depth.saturating_sub(1);
                    }
                    Token::EOF => return false,
                    _ => {}
                }
            }
        }
    }

    /// The statics the current block declares from here to its end: each
    /// named from here on, and each initialized here, in order.
    pub(super) fn parse_block_statics(&mut self) -> Result<(), Error> {
        let declarations = self.take_block_statics();
        let group = self.fingerprint(&declarations);
        let mut initializers = Vec::with_capacity(declarations.len());
        let mut bound = Vec::new();
        let mut refused = Vec::new();
        for (ordinal, declaration) in declarations.into_iter().enumerate() {
            self.splice_tokens(declaration.attributes);
            if !self.outer_attributes()? {
                continue;
            }
            self.splice_tokens(declaration.tokens);
            if !is_static(&self.peek()) {
                self.parse_block_thread_locals(ordinal, group)?;
                continue;
            }
            let (_, keyword) = self.next();
            if matches!(self.peek(), Token::Mut) {
                return Err(Error::UnsupportedNominalSyntax {
                    construct: rawr_resolve::Unsupported::construct("a `static mut`")
                        .with_help("store the value in the program's state"),
                    source: point_span(self.position()),
                });
            }
            let (name, name_span) = self.expect_name("static name")?;
            self.expect(Token::Colon, "':' after a static's name")?;
            let start = self.position();
            let ahead = self.input.clone();
            let ty = self.parse_local_type()?;
            let equals = self.expect(Token::Equals, "'=' after a static's type")?;
            // Every thread shares a static, so its type is `Sync`.
            if let Some((last, at)) = ahead.take_while(|(_, at)| *at < equals).last()
                && let Some(error) =
                    self.unshared_static(&ty, span(start, text_end(at, &last.to_string())))
            {
                return Err(error);
            }
            let value = self.static_value()?;
            let key = self.static_key(name_span, keyword, ordinal, group);
            let symbol = matches!(ty, Ty::Host { .. })
                .then(|| self.exported_static(&name, name_span))
                .flatten();
            let copied = symbol.is_some() || self.copied_static(&name, name_span, &ty, &value);
            if !copied {
                refused.push((name.clone(), span(keyword, name_span.end())));
            }
            let kind = if let Some(symbol) = symbol {
                bound.push(Bound {
                    name: name.clone(),
                    key: key.clone(),
                    symbol,
                    ty: ty.clone(),
                    declaration: span(keyword, name_span.end()),
                });
                Kind::Native {
                    key,
                    progress: Progress::Written,
                }
            } else if !copied && matches!(ty, Ty::Host { .. }) {
                Kind::Native {
                    key,
                    progress: Progress::Written,
                }
            } else if matches!(ty, Ty::Host { .. }) {
                initializers.push(Initializer {
                    name: name.clone(),
                    key: key.clone(),
                    ty: ty.clone(),
                    declaration: span(keyword, name_span.end()),
                    value,
                });
                Kind::Native {
                    key,
                    progress: Progress::Declared,
                }
            } else {
                let plain = constant::plain_initializer(value.iter().map(|(token, _)| token));
                let kept = rawr_runtime::place::statics::KEPT;
                let key = (!plain).then(|| format!("{kept}{key}").into());
                Kind::Interpreted { value, key }
            };
            self.block_statics.push(Declared { name, ty, kind });
        }
        // A refused static fails before anything of its block runs.
        for (name, declaration) in refused {
            self.refuse_static(&name, declaration);
        }
        // A bound static is in its slot before any initializer of the
        // block can name it.
        for bound in bound {
            self.bind_static(bound);
        }
        for initializer in initializers {
            let key = initializer.key.clone();
            self.initialize_static(initializer)?;
            let progress =
                self.block_statics
                    .iter_mut()
                    .find_map(|declared| match &mut declared.kind {
                        Kind::Native { key: own, progress } if *own == key => Some(progress),
                        _ => None,
                    });
            if let Some(progress) = progress {
                *progress = Progress::Written;
            }
        }
        self.last_type = Ty::Unit;
        self.last_expression = None;
        Ok(())
    }

    /// The keys of the `thread_local!` call next, at `ordinal` among the
    /// block's declarations, `group` their fingerprint: each a `LocalKey<T>`
    /// named from here on, whose initializer runs at a first access on a
    /// thread. A key needn't be `Sync`, as each thread has its own value.
    fn parse_block_thread_locals(&mut self, ordinal: usize, group: u64) -> Result<(), Error> {
        while !matches!(self.peek(), Token::Bang) {
            self.next();
        }
        self.next();
        let (open, _) = self.next();
        let close = match open {
            Token::LeftParen => Token::RightParen,
            Token::LeftBracket => Token::RightBracket,
            _ => Token::RightBrace,
        };
        while self.peek() != close {
            let enabled = self.outer_attributes()?;
            if matches!(self.peek(), Token::Pub) {
                self.next();
                if matches!(self.peek(), Token::LeftParen) {
                    while !matches!(self.next().0, Token::RightParen | Token::EOF) {}
                }
            }
            let (word, keyword) = self.next();
            if !is_static(&word) {
                return Err(no_thread_local_rule(&word, keyword));
            }
            let (name, name_span) = self.expect_name("thread-local key name")?;
            self.expect(Token::Colon, "':' after a thread-local key's name")?;
            let ty = self.parse_local_type()?;
            self.expect(Token::Equals, "'=' after a thread-local key's type")?;
            // `const { init }`: the block is the initializer.
            let constant = matches!(self.peek(), Token::Const);
            if constant {
                self.next();
            }
            let value = self.thread_local_value(&close)?;
            if !enabled {
                continue;
            }
            // A crate body's thread-local is copied only when a copy can't
            // be told from native code's, as a static is (D1198.5).
            if self.crate_body() && !(constant && self.deeply_immutable(&ty, &mut Vec::new())) {
                self.refuse_static(&name, span(keyword, name_span.end()));
            }
            self.wrote_place();
            let file = self.source_identity();
            let line = keyword.line().unwrap_or_default();
            let column = keyword.position().unwrap_or_default();
            let key = format!("{file}:{line}:{column}#{ordinal}@{group:016x}").into();
            self.block_statics.push(Declared {
                name,
                ty,
                kind: Kind::ThreadLocal { value, key },
            });
        }
        self.next();
        if close != Token::RightBrace && matches!(self.peek(), Token::SemiColon) {
            self.next();
        }
        Ok(())
    }

    /// The tokens of a thread-local key's initializer, through its `;` or
    /// up to the call's `close`, neither among them. The next key's
    /// `static` where the `;` goes is rustc's error.
    fn thread_local_value(&mut self, close: &Token) -> Result<Vec<(Token, Position)>, Error> {
        let mut tokens = Vec::new();
        let mut depth = 0_usize;
        loop {
            if depth == 0 && self.peek() == *close {
                return Ok(tokens);
            }
            let (token, position) = self.next();
            match token {
                Token::LeftParen | Token::LeftBracket | Token::LeftBrace | Token::MapStart => {
                    depth += 1;
                }
                Token::RightParen | Token::RightBracket | Token::RightBrace => {
                    depth = depth.saturating_sub(1);
                }
                Token::SemiColon if depth == 0 => return Ok(tokens),
                Token::EOF => return Ok(tokens),
                ref word if depth == 0 && is_static(word) => {
                    return Err(no_thread_local_rule(word, position));
                }
                _ => {}
            }
            tokens.push((token, position));
        }
    }

    /// The tokens of a static's initializer, through its `;`, which is not
    /// among them.
    fn static_value(&mut self) -> Result<Vec<(Token, Position)>, Error> {
        let mut tokens = Vec::new();
        let mut depth = 0_usize;
        loop {
            let (token, position) = self.next();
            match token {
                Token::LeftParen | Token::LeftBracket | Token::LeftBrace | Token::MapStart => {
                    depth += 1;
                }
                Token::RightParen | Token::RightBracket | Token::RightBrace => {
                    depth = depth.saturating_sub(1);
                }
                Token::SemiColon if depth == 0 => return Ok(tokens),
                Token::EOF => {
                    return Err(Error::UnsupportedNominalSyntax {
                        construct: "a `static` item without its `;`".into(),
                        source: point_span(position),
                    });
                }
                _ => {}
            }
            tokens.push((token, position));
        }
    }

    /// `if reserved { settle(value, layout) }` for the native static `key`:
    /// its value made and moved into its place the first time its block
    /// runs.
    fn initialize_static(&mut self, initializer: Initializer) -> Result<(), Error> {
        let Initializer {
            name,
            key,
            ty,
            declaration,
            value,
        } = initializer;
        let at = declaration.start();
        let mut tokens = Vec::with_capacity(value.len() + 2);
        tokens.push((Token::LeftBrace, at));
        tokens.extend(value);
        tokens.push((Token::RightBrace, at));
        self.splice_tokens(tokens);
        let mut value = self.parse_expr_expecting(Some(&ty))?;
        self.coerce_expr(&ty, &mut value)?;
        let layout = self.static_layout(&name, &ty, declaration)?;
        let key = origin::Fragment::plain(format!("{key:?}"));
        let reserved = self.prelude_op(PreludeOp::StaticReserved, [key.clone()]);
        let settle = self.prelude_op(
            PreludeOp::StaticSettle,
            [key, value.rendered_source(), layout],
        );
        let mut statement = origin::Fragment::plain("if ");
        statement.push(reserved);
        statement.push_text(" { ");
        statement.push(settle);
        statement.push_text("; }");
        self.write_output(statement, declaration);
        Ok(())
    }

    /// `if reserved { bind(place) }` for the bound static `bound`: its slot
    /// given the place of the static native code holds, the first time its
    /// block runs. Its initializer never runs.
    #[cfg(feature = "rust-import")]
    fn bind_static(&mut self, bound: Bound) {
        let Bound {
            name,
            key,
            symbol,
            ty,
            declaration,
        } = bound;
        let place = self.push_op(Op::ExportedStatic {
            symbol,
            name,
            ty,
            span: declaration,
        });
        let place = self.op_call(&place, []);
        let key = origin::Fragment::plain(format!("{key:?}"));
        let reserved = self.prelude_op(PreludeOp::StaticReserved, [key.clone()]);
        let bind = self.prelude_op(PreludeOp::StaticBind, [key, place]);
        let mut statement = origin::Fragment::plain("if ");
        statement.push(reserved);
        statement.push_text(" { ");
        statement.push(bind);
        statement.push_text("; }");
        self.write_output(statement, declaration);
    }

    /// Whether the static `name` written at `name_span`, of type `ty`, whose
    /// initializer is `value`, may be copied: any static of the program's,
    /// and a crate body's only when a copy can't be told from the one
    /// native code holds (D1198.5). That is one no `UnsafeCell` is
    /// reachable from, as the floor's record says, or as rawr sees of a
    /// type it runs from source. Every static's initializer is constant.
    fn copied_static(
        &self,
        name: &str,
        name_span: Span,
        ty: &Ty,
        value: &[(Token, Position)],
    ) -> bool {
        if !self.crate_body() {
            return true;
        }
        if let Some(deep) = self.recorded_immutable(name, name_span) {
            return deep;
        }
        match ty {
            Ty::Host { .. } => false,
            _ => {
                constant::plain_initializer(value.iter().map(|(token, _)| token))
                    || self.deeply_immutable(ty, &mut Vec::new())
            }
        }
    }

    /// What a module's static that a crate body run from source declares
    /// is to its reads (D1198.3–5): the crate's one instance at the symbol
    /// rustc exported from the floor, or a refusal where the record holds
    /// none and a copy could be told from it. `None` for a copy, which any
    /// other static is, as the program's statics are.
    pub(super) fn module_static(&self, definition: &item::Function) -> Option<ModuleStatic> {
        if !self.crate_body() || !definition.body.static_item {
            return None;
        }
        let name = definition.name.text.as_str();
        let span = definition.name.span;
        let ty = definition.output.as_ref().map(Ty::from_resolved)?;
        if matches!(ty, Ty::Host { .. })
            && let Some(symbol) = self.exported_static(name, span)
        {
            return Some(ModuleStatic::Bound { symbol, ty });
        }
        let value = self.input.clone().collect::<Vec<_>>();
        (!self.copied_static(name, span, &ty, &value)).then_some(ModuleStatic::Refused)
    }

    /// The read of the module's static `definition` bound at `symbol`, of
    /// type `ty`: its first read takes the place native code holds, and
    /// every read shares it. Its initializer never runs (D1198.3).
    #[cfg(feature = "rust-import")]
    pub(super) fn bound_module_static(
        &mut self,
        definition: &item::Function,
        symbol: ImmutableString,
        ty: Ty,
    ) -> origin::Fragment {
        let tokens = self
            .input
            .clone()
            .map(|(token, _)| token)
            .collect::<Vec<_>>();
        let key = format!(
            "{}{}",
            rawr_runtime::place::statics::KEPT,
            self.item_key(definition, &tokens)
        );
        let place = self.push_op(Op::ExportedStatic {
            symbol,
            name: definition.name.text.clone(),
            ty,
            span: definition.name.span,
        });
        let place = self.op_call(&place, []);
        self.kept_static(&key, place)
    }

    /// No static binds without rawr-import, where every body is the
    /// program's ([`Parser::crate_body`]).
    #[cfg(not(feature = "rust-import"))]
    pub(super) fn bound_module_static(
        &mut self,
        definition: &item::Function,
        symbol: ImmutableString,
        ty: Ty,
    ) -> origin::Fragment {
        let _ = (definition, symbol, ty);
        origin::Fragment::default()
    }

    /// The refusal of the module's static `definition`, which fails when a
    /// read first reaches it (D1198.5).
    pub(super) fn refuse_module_static(&mut self, definition: &item::Function) {
        self.refuse_static(&definition.name.text, definition.name.span);
    }

    /// `refused(message)` at `declaration`: the crate body's static `name`
    /// fails when its site first runs, naming itself and #2798, as native
    /// code holds its one instance and rawr can't reach it (D1198.5).
    fn refuse_static(&mut self, name: &str, declaration: Span) {
        let message = format!(
            "the static `{name}` of a crate body run from source is native code's, and rawr \
             can't reach the one instance native code holds; a copy would count apart from it \
             (#2798)"
        );
        let message = origin::Fragment::plain(format!("{message:?}"));
        let mut statement = self.prelude_op(PreludeOp::StaticRefused, [message]);
        statement.push_text(";");
        self.write_output(statement, declaration);
    }

    /// Whether no interior mutability is reachable from a value of `ty`, so
    /// a copy of it can't be told from the static native code holds by
    /// what it holds (D1198.5): scalars, text, function pointers, and
    /// shared references, sequences, tuples and the program's own types of
    /// them. A cell, a lock, a counted pointer and a crate type rawr can't
    /// see into count as mutable.
    fn deeply_immutable(&self, ty: &Ty, visiting: &mut Vec<(type_def::Id, Box<[Ty]>)>) -> bool {
        match self.inference.resolve(ty) {
            Ty::Never
            | Ty::Unit
            | Ty::Bool
            | Ty::Char
            | Ty::Int(_)
            | Ty::Float(_)
            | Ty::String
            | Ty::UnsizedStr
            | Ty::Str
            | Ty::Ordering
            | Ty::Fn { .. }
            | Ty::FnItem { .. } => true,
            Ty::Reference {
                mutable: false,
                target: inner,
            }
            | Ty::Boxed(inner)
            | Ty::Option(inner)
            | Ty::Array { element: inner, .. } => self.deeply_immutable(&inner, visiting),
            Ty::Result(ok, err) => {
                self.deeply_immutable(&ok, visiting) && self.deeply_immutable(&err, visiting)
            }
            Ty::Tuple(members) => members
                .iter()
                .all(|member| self.deeply_immutable(member, visiting)),
            Ty::Script(id, arguments) => {
                let key = (id, arguments.clone());
                if visiting.contains(&key) {
                    return true;
                }
                visiting.push(key);
                let immutable = self
                    .field_types(id, &arguments)
                    .iter()
                    .all(|field| self.deeply_immutable(field, visiting));
                visiting.pop();
                immutable
            }
            _ => false,
        }
    }

    /// Whether the source being lowered is a crate's own body run from
    /// source, whose statics native code may hold too.
    #[cfg(feature = "rust-import")]
    fn crate_body(&self) -> bool {
        self.models.crate_source()
    }

    /// Without rawr-import every body is the program's.
    #[cfg(not(feature = "rust-import"))]
    fn crate_body(&self) -> bool {
        false
    }

    /// Whether the floor's record says the static `name` written at
    /// `name_span` is deeply immutable, when it records exactly one there.
    #[cfg(all(feature = "rust-import", unix, not(target_arch = "wasm32")))]
    fn recorded_immutable(&self, name: &str, name_span: Span) -> Option<bool> {
        self.exported_record(name, name_span)
            .map(rawr_runtime::place::exported::Static::deeply_immutable)
    }

    /// No floor's record on this target.
    #[cfg(not(all(feature = "rust-import", unix, not(target_arch = "wasm32"))))]
    fn recorded_immutable(&self, _name: &str, _name_span: Span) -> Option<bool> {
        None
    }

    /// No static binds without rawr-import.
    #[cfg(not(feature = "rust-import"))]
    fn bind_static(&mut self, bound: Bound) {
        let Bound {
            name,
            key,
            symbol,
            ty,
            declaration,
        } = bound;
        let _ = (name, key, symbol, ty, declaration);
    }

    /// The symbol the running floor exported the static `name` at, when the
    /// source being lowered is a crate's own run from source and the
    /// floor's record holds exactly one static written at `name_span`, one
    /// that binds (D1198.3).
    #[cfg(all(feature = "rust-import", unix, not(target_arch = "wasm32")))]
    fn exported_static(&self, name: &str, name_span: Span) -> Option<ImmutableString> {
        let found = self.exported_record(name, name_span)?;
        found.binds().then(|| found.symbol().into())
    }

    /// The one static the running floor's record holds for the crate
    /// body's static `name` written at `name_span`, when the source being
    /// lowered is a crate's own run from source: by its file, the function
    /// whose body declares it, its column and, where the body keeps its
    /// file's lines, its line (`Exports::within`).
    #[cfg(all(feature = "rust-import", unix, not(target_arch = "wasm32")))]
    fn exported_record(
        &self,
        name: &str,
        name_span: Span,
    ) -> Option<&'static rawr_runtime::place::exported::Static> {
        use rawr_runtime::place::exported;
        if !self.crate_body() {
            return None;
        }
        let exports = exported::Exports::running().ok()?;
        let start = name_span.start();
        let identity = self.source_identity();
        // A piece's body is its function's text alone, at lines of its own.
        let (file, line) = match identity.split_once('#') {
            None => (identity.as_str(), Some(start.line()?)),
            Some((file, _)) => (file, None),
        };
        // A module's static is the item being lowered, outside any
        // function's body.
        let callable = self.callable.as_ref()?.name();
        let found = if callable == name {
            exports.module(std::path::Path::new(file), (line, start.position()?), name)
        } else {
            // A member of a crate type's impl is held by a function named
            // for its owner and itself (`naming::member`).
            let function = rawr_runtime::naming::member_of(callable)
                .map_or(callable, |(_, member)| member)
                .to_owned();
            exports.within(
                std::path::Path::new(file),
                &function,
                (line, start.position()?),
                name,
            )
        };
        match found {
            exported::Found::One(found) => Some(found),
            exported::Found::None | exported::Found::Ambiguous => None,
        }
    }

    /// No floor's statics bind on this target.
    #[cfg(not(all(feature = "rust-import", unix, not(target_arch = "wasm32"))))]
    fn exported_static(&self, _name: &str, _name_span: Span) -> Option<ImmutableString> {
        None
    }

    /// The layout of the static `name`'s type `ty`, as the runner takes it:
    /// `[size, pointer offsets..]`, or `()` when the import driver gave
    /// none. A static written while one that was named before its write
    /// isn't written yet is in a cycle, which needs the layout, with no
    /// pointer to a static inside an enum variant or a union.
    fn static_layout(
        &self,
        name: &str,
        ty: &Ty,
        declaration: Span,
    ) -> Result<origin::Fragment, Error> {
        let layout = match ty {
            Ty::Host { proof, .. } => proof.definition.layout(),
            _ => None,
        };
        let cycle = self.block_statics.iter().any(|declared| {
            matches!(
                declared.kind,
                Kind::Native {
                    progress: Progress::Named,
                    ..
                }
            )
        });
        let refused = match layout {
            _ if !cycle => None,
            None => Some("whose type's layout rawr can't determine,"),
            Some(layout) if layout.varied() => Some(
                "whose type has a pointer inside an enum variant or a union, as \
                 `Option<&'static T>` does,",
            ),
            Some(_) => None,
        };
        if let Some(reason) = refused {
            return Err(Error::UnsupportedNominalSyntax {
                construct: format!(
                    "a `static` `{name}` in a cycle of statics, which name each other before \
                     they are written, {reason}"
                )
                .into(),
                source: declaration,
            });
        }
        let Some(layout) = layout else {
            return Ok(origin::Fragment::plain("()"));
        };
        let words: Vec<String> = std::iter::once(layout.size())
            .chain(layout.pointers().iter().copied())
            .map(|word| word.to_string())
            .collect();
        Ok(origin::Fragment::plain(format!("[{}]", words.join(", "))))
    }

    /// A read of the static `name` the blocks being parsed declare: its
    /// native place, or its initializer. Either lives as long as the
    /// program, so a borrow of it is `'static`. A native static named
    /// before its block writes it starts a cycle.
    pub(super) fn block_static(
        &mut self,
        name: &str,
        name_span: Span,
    ) -> Option<Result<ParsedExpr, Error>> {
        let declared = self
            .block_statics
            .iter_mut()
            .rev()
            .find(|declared| declared.name.as_str() == name)?;
        if let Kind::Native { progress, .. } = &mut declared.kind
            && *progress == Progress::Declared
        {
            *progress = Progress::Named;
        }
        let ty = declared.ty.clone();
        let read = match &declared.kind {
            Kind::ThreadLocal { value, key } => {
                let (value, key) = (value.clone(), key.clone());
                return Some(self.block_thread_local(&key, value, ty, name_span));
            }
            Kind::Native { key, .. } => {
                let key = origin::Fragment::plain(format!("{key:?}"));
                let source = self.prelude_op(PreludeOp::StaticValue, [key]);
                Ok(self.operator_expr(source, ty.clone(), name_span))
            }
            Kind::Interpreted { value, key } => {
                let key = key.clone();
                let at = name_span.start();
                let mut tokens = Vec::with_capacity(value.len() + 2);
                tokens.push((Token::LeftParen, at));
                tokens.extend(value.iter().cloned());
                tokens.push((Token::RightParen, at));
                self.splice_tokens(tokens);
                self.parse_primary().and_then(|mut value| {
                    self.coerce_expr(&ty, &mut value)?;
                    let Some(key) = key else {
                        return Ok(value);
                    };
                    let read = self.kept_static(&key, value.rendered_source());
                    Ok(self.operator_expr(read, ty.clone(), value.span))
                })
            }
        };
        if let Ok(read) = &read {
            self.static_reads.insert(read.span);
            self.unmovable.insert(read, Unplaced::static_item(name));
            if self.may_hold_borrow(&ty) {
                self.flow().set_origins(read.span, Vec::new());
            }
        }
        Some(read)
    }

    /// A use of the block's thread-local key `key`, a `LocalKey<ty>` whose
    /// initializer is `value`'s tokens: its runtime value, which lives as
    /// long as the program, so a borrow of it is `'static`.
    fn block_thread_local(
        &mut self,
        key: &str,
        value: Vec<(Token, Position)>,
        ty: Ty,
        name_span: Span,
    ) -> Result<ParsedExpr, Error> {
        let at = name_span.start();
        let mut tokens = Vec::with_capacity(value.len() + 2);
        tokens.push((Token::LeftParen, at));
        tokens.extend(value);
        tokens.push((Token::RightParen, at));
        self.splice_tokens(tokens);
        let mut initializer = self.parse_primary()?;
        self.coerce_expr(&ty, &mut initializer)?;
        let source = self.local_key(key, initializer.rendered_source(), &ty, name_span)?;
        let read = self.operator_expr(
            source,
            Ty::Thread(thread::Kind::LocalKey, Box::new(ty)),
            name_span,
        );
        self.static_reads.insert(read.span);
        Ok(read)
    }

    /// The `static` declarations at the top level of the block from here to
    /// its end, taken out of the input with their attributes; the rest of
    /// the input stays as it is.
    fn take_block_statics(&mut self) -> Vec<Declaration> {
        let rest: Vec<(Token, Position)> =
            std::mem::replace(&mut self.input, Vec::new().into_iter().peekable()).collect();
        let mut declarations = Vec::new();
        let mut kept = Vec::with_capacity(rest.len());
        let mut depth = 0_usize;
        let mut boundary = true;
        let mut index = 0;
        while index < rest.len() {
            if depth == 0
                && boundary
                && let Some((attributes, end)) = declaration_at(&rest, index)
            {
                declarations.push(Declaration {
                    attributes: rest[index..attributes].to_vec(),
                    tokens: rest[attributes..=end].to_vec(),
                });
                index = end + 1;
                continue;
            }
            let (token, _) = &rest[index];
            match token {
                Token::LeftParen | Token::LeftBracket | Token::LeftBrace | Token::MapStart => {
                    depth += 1;
                }
                Token::RightParen | Token::RightBracket | Token::RightBrace if depth == 0 => {
                    break;
                }
                Token::RightParen | Token::RightBracket | Token::RightBrace => depth -= 1,
                Token::EOF => break,
                _ => {}
            }
            boundary = depth == 0 && matches!(token, Token::SemiColon | Token::RightBrace);
            kept.push(rest[index].clone());
            index += 1;
        }
        kept.extend(rest.into_iter().skip(index));
        self.input = kept.into_iter().peekable();
        declarations
    }

    /// What tells one block's statics apart from another's at the same
    /// site, and from an earlier declaration of them: every token of the
    /// block's declarations, with where each `line!` and `column!` is, and
    /// the statics whose initializer the block is in.
    fn fingerprint(&self, declarations: &[Declaration]) -> u64 {
        self.wrote_place();
        let mut hasher = std::hash::DefaultHasher::new();
        for declared in &self.block_statics {
            if let Kind::Native { key, .. } = &declared.kind {
                key.as_str().hash(&mut hasher);
            }
        }
        for declaration in declarations {
            hash_tokens(
                declaration.attributes.iter().chain(&declaration.tokens),
                &mut hasher,
            );
        }
        hasher.finish()
    }

    /// The key of the static `name` declared at `keyword`, the
    /// `ordinal`th of its block's declarations, `group` their
    /// fingerprint: a written one's site the models computed, which every
    /// body that names it reads it by, else one of an expansion's.
    fn static_key(
        &self,
        name_span: Span,
        keyword: Position,
        ordinal: usize,
        group: u64,
    ) -> ImmutableString {
        self.wrote_place();
        let file = self.source_identity();
        if let Some(site) = self.models.block_static_site(name_span.start()) {
            return format!("{file}:{site}").into();
        }
        let line = keyword.line().unwrap_or_default();
        let column = keyword.position().unwrap_or_default();
        format!("{file}:{line}:{column}#{ordinal}@{group:016x}").into()
    }

    /// The key the written block static `definition` is read by, from an
    /// item nested in its block or from its own: its site the models
    /// computed, and the interpreter's mark when it keeps the value, or
    /// `None` when its initializer is literals alone.
    pub(super) fn written_static_key(
        &self,
        definition: &item::Function,
        native: bool,
    ) -> Option<ImmutableString> {
        let site = self
            .models
            .block_static_site(definition.name.span.start())?;
        self.wrote_place();
        let key = format!("{}:{site}", self.source_identity());
        if native {
            return Some(key.into());
        }
        let tokens: Vec<Token> = self.input.clone().map(|(token, _)| token).collect();
        if constant::plain_initializer(tokens.iter()) {
            return None;
        }
        Some(format!("{}{key}", rawr_runtime::place::statics::KEPT).into())
    }
}

/// Each written block static's site (D862), by where its name is: its line
/// and column, its place among its block's written statics and a
/// fingerprint of all of them. An edit of one of a block's statics gives
/// each a new key, so a cycle of them is made again whole; any other edit
/// keeps them all.
pub(super) fn sites(
    program: &rawr_resolve::Program,
    engine: &Engine,
) -> BTreeMap<(rawr_runtime::program::source::Id, Position), ImmutableString> {
    let mut blocks = BTreeMap::<_, Vec<&item::Function>>::new();
    for shell in program.items().iter() {
        if let item::Kind::Function(function) = &shell.kind
            && function.body.static_item
            && let Some(block) = shell.scope()
        {
            blocks
                .entry((shell.source, block))
                .or_default()
                .push(function);
        }
    }
    let mut sites = BTreeMap::new();
    for ((source, _), mut statics) in blocks {
        statics.sort_by_key(|function| function.header.span.start());
        let mut hasher = std::hash::DefaultHasher::new();
        for function in &statics {
            let text = function
                .body
                .text
                .as_deref()
                .unwrap_or_else(|| program.source().text_at(source));
            let declaration = Span::new(function.header.span.start(), function.body.span.end());
            let tokens = lex_rust(engine, &source_span(text, declaration));
            hash_tokens(
                tokens.iter().filter(|(token, _)| *token != Token::EOF),
                &mut hasher,
            );
        }
        let group = hasher.finish();
        for (ordinal, function) in statics.iter().enumerate() {
            let keyword = function.header.span.start();
            let line = keyword.line().unwrap_or_default();
            let column = keyword.position().unwrap_or_default();
            sites.insert(
                (source, function.name.span.start()),
                format!("{line}:{column}#{ordinal}@{group:016x}").into(),
            );
        }
    }
    sites
}

/// Hash each of `tokens`, with where each `line!` and `column!` is.
fn hash_tokens<'t>(
    tokens: impl Iterator<Item = &'t (Token, Position)>,
    hasher: &mut std::hash::DefaultHasher,
) {
    for (token, position) in tokens {
        let text = token.to_string();
        text.hash(hasher);
        if matches!(text.as_str(), "line" | "column") {
            position.line().hash(hasher);
            position.position().hash(hasher);
        }
    }
}

fn is_static(token: &Token) -> bool {
    matches!(token, Token::Reserved(word) if word.as_str() == "static")
}

/// rustc's error for `token` at `position` in a `thread_local!` call, where
/// std's `macro_rules!` matcher has no rule for it.
fn no_thread_local_rule(token: &Token, position: Position) -> Error {
    Error::Syntax {
        message: format!(
            "no rules expected {}",
            rawr_runtime::parser::item::found(token)
        )
        .into(),
        label: "no rules expected this token in macro call".into(),
        help: None,
        at: span(position, text_end(position, &token.to_string())),
    }
}

/// Whether `tokens` start a declaration a block's statics take: a `static`,
/// or a call of std's `thread_local!`, as the prelude or `std::` names it.
fn declares(tokens: &mut impl Iterator<Item = Token>) -> bool {
    let name = |token: Option<Token>, text: &str| matches!(token, Some(Token::Identifier(name)) if name.as_str() == text);
    match tokens.next() {
        Some(token) if is_static(&token) => true,
        Some(Token::Identifier(first)) if first.as_str() == "thread_local" => {
            matches!(tokens.next(), Some(Token::Bang))
        }
        Some(Token::Identifier(first)) if first.as_str() == "std" => {
            matches!(tokens.next(), Some(Token::DoubleColon))
                && name(tokens.next(), "thread_local")
                && matches!(tokens.next(), Some(Token::Bang))
        }
        _ => false,
    }
}

/// Where the `thread_local!` call starting at `at` ends: its closing
/// delimiter, or the `;` after one in parentheses or brackets.
fn thread_local_end(tokens: &[(Token, Position)], at: usize) -> Option<usize> {
    let bang = at
        + tokens[at..]
            .iter()
            .position(|(token, _)| matches!(token, Token::Bang))?;
    let braced = matches!(tokens.get(bang + 1)?.0, Token::LeftBrace);
    let mut depth = 0_usize;
    for (offset, (token, _)) in tokens[bang + 1..].iter().enumerate() {
        match token {
            Token::LeftParen | Token::LeftBracket | Token::LeftBrace | Token::MapStart => {
                depth += 1;
            }
            Token::RightParen | Token::RightBracket | Token::RightBrace => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let end = bang + 1 + offset;
                    let semicolon = matches!(tokens.get(end + 1), Some((Token::SemiColon, _)));
                    return Some(if !braced && semicolon { end + 1 } else { end });
                }
            }
            Token::EOF => return None,
            _ => {}
        }
    }
    None
}

/// The declaration starting at `index`, perhaps after attributes: where
/// its `static` is and where its `;` is.
fn declaration_at(tokens: &[(Token, Position)], index: usize) -> Option<(usize, usize)> {
    let mut at = index;
    while matches!(tokens.get(at), Some((Token::Hash, _))) {
        at += 1;
        if !matches!(tokens.get(at), Some((Token::LeftBracket, _))) {
            return None;
        }
        let mut depth = 0_usize;
        loop {
            at += 1;
            match &tokens.get(at)?.0 {
                Token::LeftBracket | Token::LeftParen | Token::LeftBrace => depth += 1,
                Token::RightBracket if depth == 0 => break,
                Token::RightBracket | Token::RightParen | Token::RightBrace => {
                    depth = depth.saturating_sub(1);
                }
                Token::EOF => return None,
                _ => {}
            }
        }
        at += 1;
    }
    let mut rest = tokens[at..].iter().map(|(token, _)| token.clone());
    if !declares(&mut rest) {
        return None;
    }
    if !is_static(&tokens.get(at)?.0) {
        return Some((at, thread_local_end(tokens, at)?));
    }
    let mut depth = 0_usize;
    for (offset, (token, _)) in tokens[at..].iter().enumerate() {
        match token {
            Token::LeftParen | Token::LeftBracket | Token::LeftBrace | Token::MapStart => {
                depth += 1;
            }
            Token::RightParen | Token::RightBracket | Token::RightBrace => {
                depth = depth.checked_sub(1)?;
            }
            Token::SemiColon if depth == 0 => return Some((at, at + offset)),
            Token::EOF => return None,
            _ => {}
        }
    }
    None
}
