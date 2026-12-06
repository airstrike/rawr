//! A `&mut` local given new borrows (T107, D573.4): `r = &mut b`, or
//! `prev = r` of another `&mut` local. A `&mut` local that keeps one
//! borrow is the place it borrows (`places.rs`). One given new borrows
//! refers to a place that only the run decides, as in a loop that moves it
//! on to the next local, so it is a runtime local of its own holding where
//! the local it borrows is: `r = __rawr_slot_of_b` (`KEYWORD_SLOT_OF`).
//! Each use is `__rawr_through_r`, which the evaluator resolves to that
//! local itself, as it resolves a local's name, so a call or a write
//! through `r` reaches the place and nothing is copied.
//!
//! Where a local is, is its index in the function's scope, or the receiver.
//! A local keeps its index while it lives, and NLL keeps a borrowed local
//! alive while the borrow is used. An async body's locals move between
//! scopes at each `.await`, so there a local is found by its name, as a
//! place's root is there (`located_root`), unless a later binding of the
//! block takes that name.

use super::*;
use rawr_runtime::engine::{KEYWORD_LEND, KEYWORD_SLOT_OF, KEYWORD_THIS, KEYWORD_THROUGH};

impl Parser<'_> {
    /// Whether the whole local `name` may be what a `&mut` local refers to:
    /// a mutable local of the body that is not itself a place, a `&mut`
    /// parameter's copy, or the receiver `this`.
    fn reborrow_root(&self, name: &str) -> bool {
        let Some(binding) = self.bindings.get(name) else {
            return false;
        };
        let aliased = self
            .aliases
            .get(name)
            .is_some_and(|(aliased, _)| *aliased == binding.declaration)
            || self.entry_aliases.contains_key(name)
            || self.cell_guards.contains_key(name);
        !aliased
            && binding.mutable
            && match binding.kind {
                BindingKind::Local => true,
                BindingKind::Receiver { .. } => name == KEYWORD_THIS,
                BindingKind::Invocation => false,
            }
    }

    /// The `&mut` local given new borrows that `place` reaches, by name.
    fn selector_of(&self, binding: &str, place: &origin::Fragment) -> bool {
        place
            .as_str()
            .strip_prefix(KEYWORD_THROUGH)
            .is_some_and(|name| name == binding)
            && self.bindings.get(binding).is_some_and(|local| {
                self.reborrow_selectors
                    .get(binding)
                    .is_some_and(|(declaration, _)| *declaration == local.declaration)
            })
    }

    /// What a `&mut` local given new borrows holds for `value`, a `&mut`
    /// to a whole local (`&mut b`, or `r` of a `let r = &mut b;`), to a
    /// field or an element below one (`&mut s.right`, `&mut v[1]`), or
    /// another such local (`prev = r`): the runtime text of where its
    /// referent is (a local's slot, or a part's path), and whether it is
    /// another such local's. `None` where a new borrow can't be held yet.
    pub(super) fn reborrow_source(&mut self, value: &ParsedExpr) -> Option<(String, bool)> {
        let lvalue = value.lvalue.as_ref()?;
        let root = match lvalue {
            Lvalue::Binding { binding, .. } => binding,
            Lvalue::Place { binding, place, .. } if self.selector_of(binding, place) => {
                return Some((binding.to_string(), true));
            }
            Lvalue::Place { binding, place, .. } if place.as_str() == binding.as_str() => binding,
            Lvalue::Place { binding, .. } | Lvalue::Field(lvalue::Field { binding, .. }) => {
                return self.part_source(binding, lvalue);
            }
            Lvalue::Nested(nested) => return self.part_source(&nested.binding, lvalue),
            Lvalue::Slice(_) => return None,
        };
        if !self.reborrow_root(root) {
            return None;
        }
        if !self.in_async_body() {
            return Some((format!("{KEYWORD_SLOT_OF}{root}"), false));
        }
        // The path of the whole local, by its name.
        (!self.root_shadowed_later(root)).then(|| (format!("[{root:?}]"), false))
    }

    /// What a `&mut` local given new borrows holds for the field or
    /// element `lvalue` below the local `root`: the part's path, its
    /// indexes read once, here. `None` for a part of anything but a whole
    /// local of the body, or one through a borrow guard.
    fn part_source(&mut self, root: &str, lvalue: &Lvalue) -> Option<(String, bool)> {
        if !self.reborrow_root(root) {
            return None;
        }
        let located = self.place_located(lvalue)?;
        Some((located.as_str().to_string(), false))
    }

    /// Whether the value ahead is a `&mut` borrow: `&mut place`, or a
    /// `&mut` local named whole (`r;`).
    pub(super) fn borrow_ahead(&mut self) -> bool {
        let first = self.peek().clone();
        match (first, self.peek_second().clone()) {
            (Token::Ampersand, Token::Mut) => true,
            (Token::Identifier(name), Token::SemiColon) => {
                self.bindings.get(name.as_str()).is_some_and(|binding| {
                    matches!(
                        self.inference.resolve(&binding.ty),
                        Ty::Reference { mutable: true, .. }
                    )
                })
            }
            _ => false,
        }
    }

    /// Whether the local `name`, just declared, is given a new value
    /// before its block ends: `name = ..` as a statement ahead.
    pub(super) fn rebound_later(&self, name: &str) -> bool {
        let mut ahead = self.input.clone();
        let mut depth = 0usize;
        let mut previous = Token::EOF;
        while let Some((token, _)) = ahead.next() {
            match &token {
                Token::EOF => return false,
                Token::LeftBrace | Token::MapStart => depth += 1,
                Token::RightBrace => match depth.checked_sub(1) {
                    Some(outer) => depth = outer,
                    None => return false,
                },
                Token::Identifier(identifier)
                    if identifier.as_str() == name
                        && !matches!(previous, Token::Period | Token::DoubleColon)
                        && matches!(ahead.peek(), Some((Token::Equals, _))) =>
                {
                    return true;
                }
                _ => {}
            }
            previous = token;
        }
        false
    }

    /// Whether the whole local that `value` borrows `&mut` is shadowed
    /// before the block ends: a `let` or a `for` ahead binds its name. A
    /// `&mut` local that is the place it borrows names that local by name,
    /// which would then reach the new one (T125), so it holds where the
    /// local is instead, as one given new borrows does.
    pub(super) fn shadowed_later(&self, value: &ParsedExpr) -> bool {
        match value.lvalue.as_ref() {
            Some(Lvalue::Binding { binding, .. }) => self.root_shadowed_later(binding),
            Some(Lvalue::Place { binding, place, .. }) if place.as_str() == binding.as_str() => {
                self.root_shadowed_later(binding)
            }
            _ => false,
        }
    }

    /// Whether a `let`, a `for` or a closure's parameter ahead, before the
    /// block ends, binds the name `root`.
    pub(super) fn root_shadowed_later(&self, root: &str) -> bool {
        let mut ahead = self.input.clone();
        let mut depth = 0usize;
        // The depth of the pattern of a `let` or a `for` being read.
        let mut pattern: Option<usize> = None;
        // The depth of the closure parameters being read, between their
        // `|`s, and whether a parameter's type is being read.
        let mut parameters: Option<usize> = None;
        let mut typed = false;
        let mut previous = Token::EOF;
        while let Some((token, _)) = ahead.next() {
            if let Some(inner) = parameters.as_mut() {
                match &token {
                    Token::EOF => return false,
                    Token::Pipe if *inner == 0 => parameters = None,
                    Token::LeftParen | Token::LeftBracket => *inner += 1,
                    Token::RightParen | Token::RightBracket => *inner = inner.saturating_sub(1),
                    Token::Colon if *inner == 0 => typed = true,
                    Token::Comma if *inner == 0 => typed = false,
                    Token::Identifier(identifier)
                        if identifier.as_str() == root
                            && !typed
                            && !matches!(previous, Token::Period | Token::DoubleColon)
                            && !matches!(ahead.peek(), Some((Token::DoubleColon, _))) =>
                    {
                        return true;
                    }
                    _ => {}
                }
                previous = token;
                continue;
            }
            match &token {
                // A `|` after an operand is `BitOr`. Anywhere else it opens
                // a closure's parameters.
                Token::Pipe if !ends_operand(&previous) => {
                    parameters = Some(0);
                    typed = false;
                }
                Token::EOF => return false,
                Token::Let | Token::For => pattern = Some(0),
                Token::LeftBrace | Token::MapStart | Token::LeftParen | Token::LeftBracket => {
                    if let Some(inner) = pattern.as_mut() {
                        *inner += 1;
                    } else if !matches!(token, Token::LeftParen | Token::LeftBracket) {
                        depth += 1;
                    }
                }
                Token::RightBrace | Token::RightParen | Token::RightBracket => {
                    match pattern.as_mut() {
                        Some(inner) if *inner > 0 => *inner -= 1,
                        Some(_) => pattern = None,
                        None if matches!(token, Token::RightBrace) => match depth.checked_sub(1) {
                            Some(outer) => depth = outer,
                            None => return false,
                        },
                        None => {}
                    }
                }
                Token::Equals | Token::SemiColon | Token::In | Token::Else => pattern = None,
                Token::Colon if pattern == Some(0) => pattern = None,
                Token::Identifier(identifier)
                    if identifier.as_str() == root
                        && !matches!(previous, Token::Period | Token::DoubleColon)
                        && !matches!(
                            ahead.peek(),
                            Some((Token::DoubleColon | Token::LeftParen | Token::LeftBrace, _))
                        )
                        && (pattern.is_some() || Self::arm_pattern_ahead(ahead.clone())) =>
                {
                    return true;
                }
                _ => {}
            }
            previous = token;
        }
        false
    }

    /// Whether the name just read may be in a match arm's pattern: a `=>`
    /// follows before a `;`, a `=` or a block. A use in an arm's guard
    /// counts too, which only makes the `&mut` local hold where its
    /// referent is when it need not.
    fn arm_pattern_ahead(mut ahead: impl Iterator<Item = (Token, Position)>) -> bool {
        ahead
            .find(|(token, _)| {
                matches!(
                    token,
                    Token::DoubleArrow
                        | Token::SemiColon
                        | Token::Equals
                        | Token::LeftBrace
                        | Token::EOF
                )
            })
            .is_some_and(|(token, _)| token == Token::DoubleArrow)
    }

    /// `name` (declared at `declaration`, of the type `ty`, a `&mut`) is a
    /// `&mut` local given new borrows, whose runtime local of the same name
    /// holds where its referent is. `mutable` is whether it was declared
    /// `let mut`.
    pub(super) fn select_local(
        &mut self,
        name: ImmutableString,
        declaration: Span,
        ty: Ty,
        mutable: bool,
    ) {
        self.bindings.insert(
            name.clone(),
            Binding {
                ty: ty.clone(),
                // Writes through it need the place it refers to, which
                // was borrowed `&mut`; whether it may be given a new
                // borrow is `mutable`.
                mutable: true,
                available: true,
                declaration,
                kind: BindingKind::Local,
            },
        );
        self.reborrow_selectors
            .insert(name.clone(), (declaration, mutable));
        let place = Lvalue::Place {
            binding: name.clone(),
            ty,
            place: origin::Fragment::plain(format!("{KEYWORD_THROUGH}{name}")),
        };
        self.aliases.insert(name, (declaration, place));
    }

    /// The `&mut` local given new borrows that `lvalue`, the left side of
    /// an assignment of the type `target`, is as a whole (not `*r`): its
    /// name and whether it was declared `let mut`.
    pub(super) fn rebound_selector(
        &self,
        target: &Ty,
        lvalue: &Lvalue,
    ) -> Option<(ImmutableString, bool)> {
        let Lvalue::Place { binding, place, .. } = lvalue else {
            return None;
        };
        if !self.selector_of(binding, place) {
            return None;
        }
        let local = self.bindings.get(binding)?;
        let (_, mutable) = self.reborrow_selectors.get(binding)?;
        (self.inference.resolve(target) == self.inference.resolve(&local.ty))
            .then(|| (binding.clone(), *mutable))
    }

    /// `r = value;` of the `&mut` local given new borrows `selector`
    /// (`target` is the use of `r`, of the type `target_ty`): the statement
    /// giving it where what `value` borrows is, and the value's span. A
    /// `&mut` local `value` names whole is `moved` where no reference is
    /// expected (a `let s;` of no known type).
    pub(super) fn rebind_selector(
        &mut self,
        target: Span,
        target_ty: &Ty,
        selector: ImmutableString,
        mutable: bool,
        moved: bool,
    ) -> Result<(origin::Fragment, Span), Error> {
        let declaration = self
            .bindings
            .get(&selector)
            .map_or(Span::NONE, |binding| binding.declaration);
        if !mutable {
            return Err(Error::ImmutableBinding {
                binding: selector,
                mutation: target,
                declaration,
                declared: declaration,
                matched: self.matched_bindings.contains(&declaration.start()),
            });
        }
        let borrowing =
            matches!(self.peek(), Token::Ampersand) && matches!(self.peek_second(), Token::Mut);
        let outer = self.mutable_borrow;
        if borrowing {
            self.mutable_borrow = Some(self.expression_stack.len() + 1);
        }
        let value_start = self.flow().value_start();
        // `r = if c { &mut a } else { &mut b };` (`chosen.rs`).
        let chosen = if self.peek_block_like() {
            self.choose_ahead()
        } else {
            None
        };
        let outer_chosen = std::mem::replace(&mut self.chosen, chosen);
        let replacement = self.parse_expr();
        let chosen = std::mem::replace(&mut self.chosen, outer_chosen);
        self.mutable_borrow = outer;
        let replacement = replacement?;
        if moved {
            self.move_unless_reborrowed(&replacement, None);
        }
        self.require_type(target_ty, &replacement.ty, replacement.span)?;
        let chose = match chosen.map(|chosen| chosen.chose()) {
            Some(Err(refused)) => {
                return Err(Error::UnsupportedNominalSyntax {
                    construct: crate::resolve::Unsupported::said(
                        "a `&mut` chosen by a branch, of a place that is not a local of \
                                the body or a part of one: not supported in Rawr yet",
                    ),
                    source: refused,
                });
            }
            Some(Ok(chose)) => chose,
            None => false,
        };
        let source = if chose {
            Some((replacement.rendered_source().as_str().to_string(), false))
        } else {
            self.reborrow_source(&replacement)
        };
        let Some((source, _)) = source else {
            return Err(Error::UnsupportedNominalSyntax {
                construct: crate::resolve::Unsupported::said(format!(
                    "giving the `&mut` local `{selector}` a borrow of a field or an element: \
                     not supported in Rawr yet"
                )),
                source: replacement.span,
            });
        };
        // A borrow a `move` closure took is given a new one.
        if let Some(binding) = self.bindings.get_mut(selector.as_str()) {
            binding.available = true;
        }
        let whole = span(target.start(), replacement.span.end());
        let into = self.flow().rebound(target.start(), whole);
        if let Some(into) = into {
            self.flow().claim(into, replacement.span, value_start, true);
        }
        self.effect(target.start());
        Ok((
            origin::Fragment::plain(format!("{selector} = {source};")),
            replacement.span,
        ))
    }

    /// `f(&s)` to a script function's `&` parameter (`declared`, `expected`
    /// at this call), of a value Rust moves: the whole local `s`, or
    /// `self`, is lent (`KEYWORD_LEND`), so the call reads it where it is
    /// and nothing is copied (D568). A part of a local, a local in an async
    /// body, or a reference filling a type parameter, which the body may
    /// move as a value, is passed as before.
    pub(super) fn lend_argument(
        &self,
        declared: &resolved::Type,
        expected: &Ty,
        argument: &mut ParsedExpr,
    ) {
        let (
            resolved::Type::Reference { mutable: false, .. },
            Ty::Reference {
                mutable: false,
                target,
            },
        ) = (declared, self.inference.resolve(expected))
        else {
            return;
        };
        if !self.moves_by_value(&target) {
            return;
        }
        if let Some((_, place)) = self.shared_borrow(argument) {
            argument.source = origin::Fragment::call(KEYWORD_LEND, [place]);
        }
    }

    /// The `&mut` arguments at `lent`, which an async function's future
    /// holds for its life (`lent_parameters`): each place is lent
    /// (`KEYWORD_LEND`), so the future changes it where it is and nothing
    /// is copied back. A place reached through copies of the fields on the
    /// way (`nested_parts`) or a range of elements has no place of its own
    /// to lend.
    pub(super) fn lend_mutable(
        &self,
        arguments: &mut [ParsedExpr],
        lent: &[usize],
    ) -> Result<(), Error> {
        for &index in lent {
            let Some(argument) = arguments.get_mut(index) else {
                continue;
            };
            match &argument.lvalue {
                Some(Lvalue::Binding { .. } | Lvalue::Field(_) | Lvalue::Place { .. }) => {
                    argument.source =
                        origin::Fragment::call(KEYWORD_LEND, [argument.source.clone()]);
                }
                _ => {
                    return Err(Error::UnsupportedNominalSyntax {
                        construct: crate::resolve::Unsupported::said(
                            "a `&mut` borrow of this place, held by an async function's \
                                    future: not supported in Rawr yet",
                        ),
                        source: argument.span,
                    });
                }
            }
        }
        Ok(())
    }

    /// The `&mut` arguments at `copied`, whose values the call gives back
    /// (`copied_call`): each that is a local of this body, or a chain of
    /// fields below one, moves in, since what the call gives back is
    /// stored there (D568). A parameter's place and `self`'s are lent
    /// (`KEYWORD_LEND`), so the call changes them where they are and
    /// nothing is copied (D1150.1). A call that fails leaves what it
    /// changed through them, as Rust does (D1150.2).
    pub(super) fn move_copied_in(&self, arguments: &mut [ParsedExpr], copied: &[usize]) {
        for &index in copied {
            let Some(argument) = arguments.get_mut(index) else {
                continue;
            };
            if self.in_async_body() || !argument.prelude.is_empty() {
                continue;
            }
            if argument.lvalue.is_none() && self.mutable_receiver_place(argument).is_some() {
                argument.source = origin::Fragment::call(KEYWORD_LEND, [argument.source.clone()]);
                continue;
            }
            let (root, place) = match &argument.lvalue {
                Some(Lvalue::Binding { binding, .. } | Lvalue::Place { binding, .. })
                    if argument.source.as_str() == binding.as_str() =>
                {
                    (binding.clone(), argument.source.clone())
                }
                Some(Lvalue::Field(_) | Lvalue::Nested(_)) => {
                    let Some(field) = fields_below_local(argument) else {
                        continue;
                    };
                    field
                }
                _ => continue,
            };
            // A function's `&mut` receiver parameter is `self`, the
            // caller's place.
            if root == KEYWORD_THIS {
                argument.source = origin::Fragment::call(KEYWORD_LEND, [place]);
                continue;
            }
            let plain = !root.starts_with("__rawr")
                && !self.aliases.contains_key(root.as_str())
                && !self.entry_aliases.contains_key(root.as_str())
                && !self.cell_guards.contains_key(root.as_str());
            let Some(binding) = self.bindings.get(root.as_str()).filter(|_| plain) else {
                continue;
            };
            let keyword = match binding.kind {
                BindingKind::Local
                    if self.parameter_declarations.contains(&binding.declaration) =>
                {
                    KEYWORD_LEND
                }
                BindingKind::Local => rawr_runtime::engine::KEYWORD_MOVE,
                BindingKind::Receiver { .. } => KEYWORD_LEND,
                BindingKind::Invocation => continue,
            };
            argument.source = origin::Fragment::call(keyword, [place]);
        }
    }

    /// What the `&` borrow `value` borrows where it is: the whole local,
    /// `self`, or a chain of fields and members below one (each slot a
    /// literal), and that place's text. `None` for any other value, one a
    /// coercion changed, or one in an async body, whose locals move
    /// between scopes.
    pub(super) fn shared_borrow(
        &self,
        value: &ParsedExpr,
    ) -> Option<(ImmutableString, origin::Fragment)> {
        if self.in_async_body() || !value.prelude.is_empty() {
            return None;
        }
        let (name, place) = self
            .borrowed_fields
            .get(&value.span)
            .filter(|(_, place)| place.as_str() == value.source.as_str())
            .cloned()
            .unwrap_or_else(|| (value.source.as_str().into(), value.source.clone()));
        let local = name.as_str() == KEYWORD_THIS
            || is_valid_identifier(name.as_str())
                && !name.starts_with("__rawr")
                && self
                    .bindings
                    .get(name.as_str())
                    .is_some_and(|binding| matches!(binding.kind, BindingKind::Local))
                && !self.entry_aliases.contains_key(name.as_str())
                && !self.cell_guards.contains_key(name.as_str());
        local.then_some((name, place))
    }
}

/// Whether `token` may end an operand, so that a `|` after it is `BitOr`.
fn ends_operand(token: &Token) -> bool {
    if let Token::Identifier(name) = token {
        return name.as_str() != "move";
    }
    matches!(
        token,
        Token::IntegerConstant(_)
            | Token::FloatConstant(_)
            | Token::CharConstant(_)
            | Token::StringConstant(_)
            | Token::ByteStringConstant(_)
            | Token::ByteConstant(_)
            | Token::True
            | Token::False
            | Token::RightParen
            | Token::RightBracket
            | Token::RightBrace
    )
}

#[cfg(test)]
mod tests {
    use super::super::copies_tests::copies;

    const TAIL: &str =
        "a.total() * 1000000 + b.total() * 10000 + low.len() as i64 * 10 + high.len() as i64";

    /// A `&mut` local given new borrows reaches a native value that has no
    /// `Clone`, and a large `Vec` of them used in a loop, as the place
    /// itself: the run copies no `Tally`, as the same calls made on the
    /// locals by name copy none. A copy of the referent at each use would
    /// add copies for each call through `r`, and one per element already
    /// pushed for each `push` through `v`.
    #[test]
    fn rebound_borrow_reaches_its_referent_without_a_copy() {
        let through = copies(&format!(
            "let mut a = Tally::new();
            let mut b = Tally::new();
            let mut r = &mut a;
            for n in 0..10 {{
                r.add(n);
                if n == 4 {{
                    r = &mut b;
                }}
            }}
            let mut low = Vec::new();
            let mut high = Vec::new();
            let mut v = &mut low;
            for n in 0..4000 {{
                v.push(Tally::new());
                if n == 999 {{
                    v = &mut high;
                }}
            }}
            {TAIL}"
        ));
        let named = copies(&format!(
            "let mut a = Tally::new();
            let mut b = Tally::new();
            for n in 0..10 {{
                if n <= 4 {{
                    a.add(n);
                }} else {{
                    b.add(n);
                }}
            }}
            let mut low = Vec::new();
            let mut high = Vec::new();
            for n in 0..4000 {{
                if n <= 999 {{
                    low.push(Tally::new());
                }} else {{
                    high.push(Tally::new());
                }}
            }}
            {TAIL}"
        ));
        let expected = (10 * 1000000 + 35 * 10000 + 1000 * 10 + 3000, 0);
        assert_eq!(through, expected, "a copy stood in for the borrow");
        assert_eq!(named, expected);

        // A pattern's `&mut` bindings reach their parts of the place: `ref
        // mut` and default binding modes, through `Option`, a tuple and
        // `get_mut`, pushing into a 4000-element `Vec` of `Tally`. The
        // same calls on locals by name copy nothing, and neither do these.
        let bound = copies(
            "let mut slot = Some(Vec::new());
            let mut pair = (Tally::new(), 0);
            let mut all = vec![Tally::new()];
            for n in 0..4000 {
                match slot {
                    Some(ref mut v) => v.push(Tally::new()),
                    None => {}
                }
                if let Some(v) = &mut slot {
                    v.push(Tally::new());
                }
                match &mut pair {
                    (t, count) => {
                        t.add(n);
                        *count += 1;
                    }
                }
                match all.get_mut(0) {
                    Some(t) => t.add(1),
                    None => {}
                }
            }
            let len = match &mut slot {
                Some(v) => v.len() as i64,
                None => 0,
            };
            let paired = match &mut pair {
                (t, count) => t.total() * 10 + *count,
            };
            let first = match all.get_mut(0) {
                Some(t) => t.total(),
                None => 0,
            };
            len * 1000000000 + paired + first * 100000",
        );
        let named = copies(
            "let mut v = Vec::new();
            let mut t = Tally::new();
            let mut count = 0;
            let mut first = Tally::new();
            for n in 0..4000 {
                v.push(Tally::new());
                v.push(Tally::new());
                t.add(n);
                count += 1;
                first.add(1);
            }
            v.len() as i64 * 1000000000 + t.total() * 10 + count + first.total() * 100000",
        );
        let expected = (8000 * 1000000000 + 7998000 * 10 + 4000 + 4000 * 100000, 0);
        assert_eq!(
            bound, expected,
            "a copy stood in for a pattern's `&mut` binding"
        );
        assert_eq!(named, expected);
    }
}
