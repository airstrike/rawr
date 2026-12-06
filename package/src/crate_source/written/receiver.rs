//! What a method call's receiver is, read from a body's tokens, for reach
//! to type through the crate index (D1129.1): `self`, a local whose one
//! binding fixes its type, a call whose callee's signature returns one,
//! and a chain of these. Anything else is no receiver, and its call goes
//! by name, an upper bound.

use std::collections::{BTreeMap, BTreeSet};

use super::KEYWORDS;
use rawr_resolve::project::polyglot::Token;

/// A method call's receiver, as its tokens write it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Receiver {
    /// `self`, of the impl's type.
    SelfValue,
    /// A value of the type a path names: a parameter's or a `let`'s
    /// annotation, or a struct literal.
    Typed(Vec<String>),
    /// What a call of the path returns: `Type::new(..)`, `container(..)`.
    Returned(Vec<String>),
    /// What the method of the name returns on the receiver.
    Method(Box<Receiver>, String),
}

/// Each local a body binds once in a way that fixes its value's receiver.
/// A local bound twice, or bound where no type is written, has none.
pub(super) struct Bindings<'t> {
    text: &'t str,
    typed: BTreeMap<&'t str, Option<Receiver>>,
    locals: &'t BTreeSet<&'t str>,
}

impl<'t> Bindings<'t> {
    /// The bindings of the tokens `tokens` of `text`, whose locals are
    /// `locals`.
    pub(super) fn of(
        text: &'t str,
        tokens: &[(Token<'t>, usize)],
        locals: &'t BTreeSet<&'t str>,
    ) -> Self {
        let mut bindings = Self {
            text,
            typed: BTreeMap::new(),
            locals,
        };
        for (at, (token, _)) in tokens.iter().enumerate() {
            match token {
                Token::Ident("fn", _) => bindings.parameters(tokens, at),
                Token::Ident("let", _) => bindings.binding(tokens, at),
                Token::Ident("for", _) | Token::Punct(b'|') | Token::Punct(b',') => {
                    // A `for`'s pattern, and a closure's parameters.
                    let bound = *token != Token::Punct(b',')
                        || tokens.get(at + 2).map(|(token, _)| *token) == Some(Token::Punct(b'|'));
                    if let Some((Token::Ident(name, _), _)) = tokens.get(at + 1)
                        && !KEYWORDS.contains(name)
                        && bound
                    {
                        bindings.bind(name, None);
                    }
                }
                _ => {}
            }
        }
        // A name standing alone in a variant's or a struct's pattern may
        // bind it again (`Some(name)`, `Point { name, .. }`).
        for (at, (token, _)) in tokens.iter().enumerate() {
            let Token::Ident(name, _) = token else {
                continue;
            };
            let before = at.checked_sub(1).map(|before| tokens[before].0);
            let after = tokens.get(at + 1).map(|(token, _)| *token);
            let alone = matches!(before, Some(Token::Punct(b'(' | b',' | b'{' | b'@')))
                && matches!(after, Some(Token::Punct(b')' | b',' | b'}' | b'@')));
            if alone && bindings.typed.contains_key(name) && within_pattern(tokens, at) {
                bindings.typed.insert(name, None);
            }
        }
        bindings
    }

    fn bind(&mut self, name: &'t str, receiver: Option<Receiver>) {
        self.typed
            .entry(name)
            .and_modify(|known| *known = None)
            .or_insert(receiver);
    }

    /// The parameters of the function whose `fn` is at `at`, each bound to
    /// its written type.
    fn parameters(&mut self, tokens: &[(Token<'t>, usize)], at: usize) {
        // `fn name<..>(`: a `fn` type names no parameter.
        if !matches!(tokens.get(at + 1), Some((Token::Ident(..), _))) {
            return;
        }
        let open = match tokens.get(at + 2).map(|(token, _)| *token) {
            Some(Token::Punct(b'<')) => angles_end(tokens, at + 2).map(|close| close + 1),
            _ => Some(at + 2),
        };
        let Some(open) = open
            .filter(|open| tokens.get(*open).map(|(token, _)| *token) == Some(Token::Punct(b'(')))
        else {
            return;
        };
        let Some(close) = matching(tokens, open) else {
            return;
        };
        let mut start = open + 1;
        let mut depth = 0_usize;
        for index in open + 1..=close {
            match tokens[index].0 {
                Token::Punct(b'(' | b'[' | b'<') => depth += 1,
                Token::Punct(b')' | b']') if index < close => depth = depth.saturating_sub(1),
                Token::Punct(b'>')
                    if index
                        .checked_sub(1)
                        .is_none_or(|before| tokens[before].0 != Token::Punct(b'-')) =>
                {
                    depth = depth.saturating_sub(1);
                }
                _ => {}
            }
            let end = index == close || (depth == 0 && tokens[index].0 == Token::Punct(b','));
            if end {
                self.parameter(tokens, start, index);
                start = index + 1;
            }
        }
    }

    /// The parameter `tokens[start..end]`, `name: Type` or `mut name: Type`.
    fn parameter(&mut self, tokens: &[(Token<'t>, usize)], start: usize, end: usize) {
        let mut at = start;
        if matches!(tokens.get(at), Some((Token::Ident("mut", _), _))) {
            at += 1;
        }
        let (Some((Token::Ident(name, _), _)), Some((Token::Punct(b':'), _))) =
            (tokens.get(at), tokens.get(at + 1))
        else {
            return;
        };
        if at + 2 >= end || KEYWORDS.contains(name) || *name == "self" {
            return;
        }
        let receiver = self.type_path(tokens, at + 2).map(Receiver::Typed);
        self.bind(name, receiver);
    }

    /// The `let` at `at`: `let name: Type`, or `let name = expression;`
    /// whose whole expression has a receiver.
    fn binding(&mut self, tokens: &[(Token<'t>, usize)], at: usize) {
        let mut name_at = at + 1;
        if matches!(
            tokens.get(name_at),
            Some((Token::Ident("mut" | "ref", _), _))
        ) {
            name_at += 1;
        }
        let Some((Token::Ident(name, _), _)) = tokens.get(name_at) else {
            return;
        };
        if KEYWORDS.contains(name) {
            return;
        }
        let receiver = match tokens.get(name_at + 1).map(|(token, _)| *token) {
            Some(Token::Punct(b':'))
                if tokens.get(name_at + 2).map(|(token, _)| *token) != Some(Token::Punct(b':')) =>
            {
                self.type_path(tokens, name_at + 2).map(Receiver::Typed)
            }
            Some(Token::Punct(b'='))
                if tokens.get(name_at + 2).map(|(token, _)| *token) != Some(Token::Punct(b'=')) =>
            {
                let start = name_at + 2;
                statement_end(tokens, start).and_then(|end| {
                    let (receiver, from) = self.expression(tokens, end)?;
                    (from == start).then_some(receiver)
                })
            }
            // `let Some(x) = ..` and the like bind no plain name.
            Some(Token::Punct(b'(' | b'{')) | Some(Token::Punct(b':')) => return,
            _ => None,
        };
        self.bind(name, receiver);
    }

    fn type_path(&self, tokens: &[(Token<'t>, usize)], at: usize) -> Option<Vec<String>> {
        type_path(self.text, tokens, at)
    }

    /// The receiver of the method call whose `.` is at `dot`.
    pub(super) fn receiver(&self, tokens: &[(Token<'t>, usize)], dot: usize) -> Option<Receiver> {
        self.expression(tokens, dot).map(|(receiver, _)| receiver)
    }

    /// The receiver of the expression that ends just before `end`, and
    /// where it starts.
    fn expression(&self, tokens: &[(Token<'t>, usize)], end: usize) -> Option<(Receiver, usize)> {
        let last = end.checked_sub(1)?;
        let before = |at: usize| at.checked_sub(1).map(|before| tokens[before].0);
        match tokens[last].0 {
            Token::Ident("self", _) if !matches!(before(last), Some(Token::Punct(b'.' | b':'))) => {
                Some((Receiver::SelfValue, last))
            }
            Token::Ident(name, _)
                if !KEYWORDS.contains(&name)
                    && !matches!(before(last), Some(Token::Punct(b'.' | b':'))) =>
            {
                Some((self.typed.get(name)?.clone()?, last))
            }
            Token::Punct(b')') => {
                let open = opening(tokens, last)?;
                let callee = open.checked_sub(1)?;
                let Token::Ident(name, _) = tokens[callee].0 else {
                    return None;
                };
                if KEYWORDS.contains(&name) {
                    return None;
                }
                if before(callee) == Some(Token::Punct(b'.')) {
                    let (inner, start) = self.expression(tokens, callee - 1)?;
                    return Some((Receiver::Method(Box::new(inner), name.to_owned()), start));
                }
                let (path, start) = path_before(tokens, open)?;
                if path.len() == 1 && self.locals.contains(path[0].as_str()) {
                    return None;
                }
                Some((Receiver::Returned(path), start))
            }
            Token::Punct(b'}') => {
                // A struct literal, never a block a `match`, `if`, `while`
                // or `for` heads.
                let open = opening(tokens, last)?;
                let (path, start) = path_before(tokens, open)?;
                let headed = matches!(
                    before(start),
                    Some(Token::Ident("match" | "if" | "while" | "in", _))
                );
                if headed || (path.len() == 1 && self.locals.contains(path[0].as_str())) {
                    return None;
                }
                Some((Receiver::Typed(path), start))
            }
            _ => None,
        }
    }
}

/// The type path the function whose signature is `signature` returns,
/// as [`type_path`] reads it: `None` for a function that returns `()`.
pub(crate) fn returned(signature: &str) -> Option<Vec<String>> {
    let tokens = rawr_resolve::project::polyglot::placed(signature);
    let at = tokens
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident("fn", _)))?;
    let open = match tokens.get(at + 2).map(|(token, _)| *token) {
        Some(Token::Punct(b'<')) => angles_end(&tokens, at + 2)? + 1,
        _ => at + 2,
    };
    if tokens.get(open).map(|(token, _)| *token) != Some(Token::Punct(b'(')) {
        return None;
    }
    let close = matching(&tokens, open)?;
    let arrow = matches!(
        (tokens.get(close + 1), tokens.get(close + 2)),
        (Some((Token::Punct(b'-'), _)), Some((Token::Punct(b'>'), _)))
    );
    if !arrow {
        return None;
    }
    type_path(signature, &tokens, close + 3)
}

/// The type path a type written at `at` of `text`'s tokens names: past
/// `&`, lifetimes and `mut`, a path of names. A slice's, tuple's,
/// `dyn`'s or `impl`'s type names none.
fn type_path(text: &str, tokens: &[(Token<'_>, usize)], mut at: usize) -> Option<Vec<String>> {
    let lifetime = |start: usize| {
        start
            .checked_sub(1)
            .is_some_and(|before| text.as_bytes()[before] == b'\'')
    };
    loop {
        match tokens.get(at)?.0 {
            Token::Punct(b'&') => at += 1,
            Token::Ident("mut", _) => at += 1,
            Token::Ident(_, start) if lifetime(start) => at += 1,
            _ => break,
        }
    }
    let mut segments = Vec::new();
    loop {
        let Token::Ident(segment, start) = tokens.get(at)?.0 else {
            return None;
        };
        if lifetime(start) || (KEYWORDS.contains(&segment) && segment != "crate") {
            return None;
        }
        segments.push(segment.to_owned());
        let colons = matches!(
            (tokens.get(at + 1), tokens.get(at + 2)),
            (Some((Token::Punct(b':'), _)), Some((Token::Punct(b':'), _)))
        );
        if !colons {
            return Some(segments);
        }
        at += 3;
    }
}

/// The path of names that ends just before `end`, and where it starts,
/// when nothing that makes it part of a longer expression is before it.
fn path_before(tokens: &[(Token<'_>, usize)], end: usize) -> Option<(Vec<String>, usize)> {
    let mut at = end.checked_sub(1)?;
    let mut segments = Vec::new();
    loop {
        let Token::Ident(segment, _) = tokens[at].0 else {
            return None;
        };
        if KEYWORDS.contains(&segment) && !matches!(segment, "crate" | "self" | "super") {
            return None;
        }
        segments.push(segment.to_owned());
        let colons = at >= 3
            && tokens[at - 1].0 == Token::Punct(b':')
            && tokens[at - 2].0 == Token::Punct(b':')
            && matches!(tokens[at - 3].0, Token::Ident(..));
        if !colons {
            break;
        }
        at -= 3;
    }
    let joined = at
        .checked_sub(1)
        .is_some_and(|before| match tokens[before].0 {
            Token::Punct(b'.' | b':' | b'>') => true,
            Token::Ident(word, _) => !KEYWORDS.contains(&word),
            _ => false,
        });
    if joined {
        return None;
    }
    segments.reverse();
    Some((segments, at))
}

/// The `>` that closes the `<` at `open`, past each `->`.
fn angles_end(tokens: &[(Token<'_>, usize)], open: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for index in open..tokens.len() {
        match tokens[index].0 {
            Token::Punct(b'<') => depth += 1,
            Token::Punct(b'>') if tokens[index - 1].0 != Token::Punct(b'-') => {
                depth -= 1;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

/// The bracket that closes the one at `open`.
fn matching(tokens: &[(Token<'_>, usize)], open: usize) -> Option<usize> {
    let (opens, closes) = pair(tokens[open].0)?;
    let mut depth = 0_usize;
    for (index, (token, _)) in tokens.iter().enumerate().skip(open) {
        if *token == Token::Punct(opens) {
            depth += 1;
        } else if *token == Token::Punct(closes) {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

/// The bracket that opens the one at `close`.
fn opening(tokens: &[(Token<'_>, usize)], close: usize) -> Option<usize> {
    let (opens, closes) = match tokens[close].0 {
        Token::Punct(b')') => (b'(', b')'),
        Token::Punct(b'}') => (b'{', b'}'),
        Token::Punct(b']') => (b'[', b']'),
        _ => return None,
    };
    let mut depth = 0_usize;
    for index in (0..=close).rev() {
        let token = tokens[index].0;
        if token == Token::Punct(closes) {
            depth += 1;
        } else if token == Token::Punct(opens) {
            depth -= 1;
            if depth == 0 {
                return Some(index);
            }
        }
    }
    None
}

fn pair(token: Token<'_>) -> Option<(u8, u8)> {
    match token {
        Token::Punct(b'(') => Some((b'(', b')')),
        Token::Punct(b'{') => Some((b'{', b'}')),
        Token::Punct(b'[') => Some((b'[', b']')),
        _ => None,
    }
}

/// Where the statement that starts at `start` ends: its `;` outside any
/// bracket.
fn statement_end(tokens: &[(Token<'_>, usize)], start: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (index, (token, _)) in tokens.iter().enumerate().skip(start) {
        match token {
            Token::Punct(b'(' | b'[' | b'{') => depth += 1,
            Token::Punct(b')' | b']' | b'}') => depth = depth.checked_sub(1)?,
            Token::Punct(b';') if depth == 0 => return Some(index),
            _ => {}
        }
    }
    None
}

/// Whether the name at `at` stands in a pattern's brackets: the bracket
/// that holds it follows a capitalized path (`Some(`, `Point {`), or `|`
/// or `=>` follows that bracket's close.
fn within_pattern(tokens: &[(Token<'_>, usize)], at: usize) -> bool {
    let mut depth = 0_usize;
    for index in (0..at).rev() {
        match tokens[index].0 {
            Token::Punct(b')' | b'}' | b']') => depth += 1,
            Token::Punct(b'(' | b'{' | b'[') if depth > 0 => depth -= 1,
            Token::Punct(b'(' | b'{') => {
                return index.checked_sub(1).is_some_and(|before| {
                    matches!(
                        tokens[before].0,
                        Token::Ident(name, _)
                            if name.starts_with(|c: char| c.is_ascii_uppercase())
                    )
                });
            }
            _ => {}
        }
    }
    false
}
