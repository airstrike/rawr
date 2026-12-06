//! What an item's text writes that reach follows (`reach`): its paths, the
//! macros it invokes, the methods it calls and the trait members its
//! qualified paths name. It is read from the item's tokens, so it holds
//! more than rustc resolves (a local of an item's name reads as the item)
//! and never less: reach may visit an item a program never runs, and
//! never misses one it does.

use std::collections::BTreeSet;

use rawr_resolve::project::polyglot::Token;

mod receiver;

pub(crate) use receiver::{returned, Receiver};

/// What one item's text writes.
#[derive(Debug, Default)]
pub(crate) struct Written {
    /// Each path, with what follows it.
    pub(crate) paths: Vec<Path>,
    /// Each method a `.name(..)` or `.name::<..>(..)` calls, and each
    /// associated item a path through a type parameter names
    /// (`T::default()`), by its name.
    pub(crate) methods: Vec<Call>,
    /// Each `<T as Trait>::member`, by the trait's path and the member's
    /// name.
    pub(crate) qualified: Vec<(Vec<String>, String)>,
}

/// A method an item calls, with its receiver when the tokens fix one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Call {
    pub(crate) name: String,
    pub(crate) receiver: Option<Receiver>,
}

impl Call {
    fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            receiver: None,
        }
    }
}

/// A path an item writes: `crate`, `self`, `super`, `Self` and `$crate`
/// as written, and `""` first for a leading `::`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Path {
    pub(crate) segments: Vec<String>,
    pub(crate) used: Use,
}

/// What a path is used as, from the token after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Use {
    /// `path!`: a macro.
    Macro,
    /// `path(`: a call, of a function or a tuple struct's constructor.
    Call,
    /// Anything else: a type, a value or a module.
    Other,
}

/// Words that start no path.
const KEYWORDS: &[&str] = &[
    "as",
    "async",
    "await",
    "break",
    "const",
    "continue",
    "dyn",
    "else",
    "enum",
    "extern",
    "false",
    "fn",
    "for",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "match",
    "mod",
    "move",
    "mut",
    "pub",
    "ref",
    "return",
    "static",
    "struct",
    "trait",
    "true",
    "type",
    "union",
    "unsafe",
    "use",
    "where",
    "while",
    "macro_rules",
];

impl Written {
    /// What the tokens `tokens` of `text` write, a name among `parameters`
    /// (the item's type and const parameters) being no item's.
    pub(crate) fn of(text: &str, tokens: &[(Token<'_>, usize)], parameters: &[String]) -> Self {
        let mut written = Self::default();
        let locals = locals(tokens);
        let bindings = receiver::Bindings::of(text, tokens, &locals);
        let lifetime = |at: usize| {
            at.checked_sub(1)
                .is_some_and(|before| text.as_bytes()[before] == b'\'')
        };
        let mut at = 0;
        while at < tokens.len() {
            let token = tokens[at].0;
            match token {
                Token::Punct(b'.') => {
                    if let Some((Token::Ident(name, _), _)) = tokens.get(at + 1) {
                        let called = matches!(
                            tokens.get(at + 2).map(|(token, _)| *token),
                            Some(Token::Punct(b'(') | Token::Punct(b':'))
                        );
                        if called {
                            written.methods.push(Call {
                                name: (*name).to_owned(),
                                receiver: bindings.receiver(tokens, at),
                            });
                        }
                        at += 2;
                        continue;
                    }
                    at += 1;
                }
                Token::Punct(b'$') => {
                    if let Some((Token::Ident("crate", _), _)) = tokens.get(at + 1) {
                        at = written.path(tokens, at + 1, parameters, &locals, "$crate");
                    } else {
                        // A macro's metavariable.
                        at += 2;
                    }
                }
                // `>::name`, past a type's arguments (`Vec::<T>::new`): an
                // associated item of a type rawr can't name here.
                Token::Punct(b'>')
                    if matches!(
                        (tokens.get(at + 1), tokens.get(at + 2), tokens.get(at + 3)),
                        (
                            Some((Token::Punct(b':'), _)),
                            Some((Token::Punct(b':'), _)),
                            Some((Token::Ident(..), _))
                        )
                    ) =>
                {
                    if let Some((Token::Ident(name, _), _)) = tokens.get(at + 3) {
                        written.methods.push(Call::named(name));
                    }
                    at += 4;
                }
                Token::Punct(b':')
                    if tokens.get(at + 1).map(|(token, _)| *token) == Some(Token::Punct(b':'))
                        && !matches!(
                            at.checked_sub(1).map(|before| tokens[before].0),
                            Some(Token::Ident(..) | Token::Punct(b'>'))
                        ) =>
                {
                    // A `::` that starts no path, as a macro repetition's
                    // `$(...)::*` separator, is passed over.
                    at = written
                        .path(tokens, at, parameters, &locals, "")
                        .max(at + 2);
                }
                Token::Ident("as", _) => {
                    // `<T as Trait>::member`.
                    let start = at + 1;
                    let end = match tokens.get(start) {
                        Some((Token::Ident(word, _), _)) => {
                            written.path(tokens, start, parameters, &locals, word)
                        }
                        _ => start,
                    };
                    let member = match (
                        tokens.get(end).map(|(token, _)| *token),
                        tokens.get(end + 1).map(|(token, _)| *token),
                        tokens.get(end + 2).map(|(token, _)| *token),
                        tokens.get(end + 3).map(|(token, _)| *token),
                    ) {
                        (
                            Some(Token::Punct(b'>')),
                            Some(Token::Punct(b':')),
                            Some(Token::Punct(b':')),
                            Some(Token::Ident(member, _)),
                        ) => Some(member),
                        _ => None,
                    };
                    if let (Some(member), Some(trait_path)) = (member, written.paths.last()) {
                        let trait_path = trait_path.segments.clone();
                        written.qualified.push((trait_path, member.to_owned()));
                        at = end + 4;
                    } else {
                        at = end.max(at + 1);
                    }
                }
                Token::Ident(word, start) if !lifetime(start) && !KEYWORDS.contains(&word) => {
                    at = written.path(tokens, at, parameters, &locals, word);
                }
                _ => at += 1,
            }
        }
        written
    }

    /// Reads the path whose first segment is at `at` (or whose leading
    /// `::` is), written `first` there, and returns the index past it.
    fn path(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        at: usize,
        parameters: &[String],
        locals: &BTreeSet<&str>,
        first: &str,
    ) -> usize {
        let mut segments = vec![first.to_owned()];
        let mut cursor = if first.is_empty() { at } else { at + 1 };
        loop {
            let colons = matches!(
                (tokens.get(cursor), tokens.get(cursor + 1)),
                (Some((Token::Punct(b':'), _)), Some((Token::Punct(b':'), _)))
            );
            if !colons {
                break;
            }
            match tokens.get(cursor + 2) {
                Some((Token::Ident(segment, _), _)) => {
                    segments.push((*segment).to_owned());
                    cursor += 3;
                }
                Some((Token::Punct(b'<'), _)) => {
                    // A turbofish: the arguments are read as paths of
                    // their own, after this one.
                    self.record(segments, Use::Other, parameters, locals);
                    return cursor + 3;
                }
                _ => break,
            }
        }
        let used = match tokens.get(cursor).map(|(token, _)| *token) {
            Some(Token::Punct(b'!'))
                if tokens.get(cursor + 1).map(|(token, _)| *token) != Some(Token::Punct(b'=')) =>
            {
                Use::Macro
            }
            Some(Token::Punct(b'(')) => Use::Call,
            _ => Use::Other,
        };
        self.record(segments, used, parameters, locals);
        cursor
    }

    /// Keeps a path, but one that starts at a type parameter or a local,
    /// which names a member of what the parameter is (`T::default()`) or
    /// nothing of an item.
    fn record(
        &mut self,
        segments: Vec<String>,
        used: Use,
        parameters: &[String],
        locals: &BTreeSet<&str>,
    ) {
        let Some(first) = segments.first() else {
            return;
        };
        if segments.len() == 1 && first.is_empty() {
            return;
        }
        if parameters.contains(first) {
            if let Some(member) = segments.get(1) {
                self.methods.push(Call::named(member));
            }
            return;
        }
        if segments.len() == 1
            && used == Use::Other
            && (locals.contains(first.as_str()) || matches!(first.as_str(), "self" | "_"))
        {
            return;
        }
        self.paths.push(Path { segments, used });
    }
}

/// The names a pattern binds in `tokens`: a `let`'s, a closure's and a
/// function's parameters, a `for` loop's and a match arm's. A name only
/// a local is never an item's path; a call of it may be an item's.
fn locals<'t>(tokens: &[(Token<'t>, usize)]) -> BTreeSet<&'t str> {
    let mut locals = BTreeSet::new();
    for (index, (token, _)) in tokens.iter().enumerate() {
        let next = tokens.get(index + 1).map(|(token, _)| *token);
        match (token, next) {
            // `name: Type` of a parameter or a field pattern.
            (Token::Ident(name, _), Some(Token::Punct(b':')))
                if tokens.get(index + 2).map(|(token, _)| *token) != Some(Token::Punct(b':'))
                    && index
                        .checked_sub(1)
                        .is_none_or(|before| tokens[before].0 != Token::Punct(b':')) =>
            {
                locals.insert(*name);
            }
            (Token::Ident("let" | "for" | "mut" | "ref", _), Some(Token::Ident(name, _))) => {
                locals.insert(name);
            }
            (Token::Punct(b'|'), Some(Token::Ident(name, _))) => {
                locals.insert(name);
            }
            (Token::Punct(b','), Some(Token::Ident(name, _)))
                if tokens.get(index + 2).map(|(token, _)| *token) == Some(Token::Punct(b'|')) =>
            {
                locals.insert(name);
            }
            _ => {}
        }
    }
    locals
}

#[cfg(test)]
mod tests {
    use super::{Use, Written};

    fn written(text: &str, parameters: &[&str]) -> Written {
        let tokens = rawr_resolve::project::polyglot::placed(text);
        let parameters = parameters
            .iter()
            .map(|name| (*name).to_owned())
            .collect::<Vec<_>>();
        Written::of(text, &tokens, &parameters)
    }

    fn paths(written: &Written) -> Vec<(String, Use)> {
        written
            .paths
            .iter()
            .map(|path| (path.segments.join("::"), path.used))
            .collect()
    }

    /// A `::` that starts no path, as a macro repetition's separator, is
    /// passed over: it names nothing, and the read goes on past it.
    #[test]
    fn a_separator_of_colons_starts_no_path() {
        let body = "macro_rules! joined { ($($segment:ident)::*) => { $($segment)::* }; }\n\
                    fn after() { done() }";
        let found = paths(&written(body, &[]));
        assert!(found.iter().all(|(path, _)| !path.is_empty()), "{found:?}");
        assert!(found.contains(&("done".to_owned(), Use::Call)), "{found:?}");
    }

    /// A body's paths, turbofish arguments read on their own, its method
    /// calls, its macro calls with `$crate`, and a qualified path's trait
    /// member; a local and a type parameter name no item.
    #[test]
    fn a_body_writes_its_paths_methods_and_macros() {
        let body = "fn view<M: Clone>(item: M) -> Element<'_, M> {\n\
                    let content = text::Text::new(\"x\");\n\
                    let shown = content.padding(10).into();\n\
                    let made = Vec::<Row<M>>::new();\n\
                    $crate::column![shown];\n\
                    M::default();\n\
                    <Panel as core::Widget>::size(&made);\n\
                    container(content)\n\
                    }";
        let written = written(body, &["M"]);
        let found = paths(&written);
        for expected in [
            ("view", Use::Other),
            ("Clone", Use::Other),
            ("Element", Use::Other),
            ("text::Text::new", Use::Call),
            ("Vec", Use::Other),
            ("Row", Use::Other),
            ("$crate::column", Use::Macro),
            ("Panel", Use::Other),
            ("core::Widget", Use::Other),
            ("container", Use::Call),
        ] {
            assert!(
                found.contains(&(expected.0.to_owned(), expected.1)),
                "{expected:?} in {found:?}"
            );
        }
        assert!(
            !found.iter().any(|(path, _)| path == "item" || path == "M"),
            "{found:?}"
        );
        assert!(
            !found.iter().any(|(path, _)| path == "content"),
            "{found:?}"
        );
        let methods = written
            .methods
            .iter()
            .map(|call| call.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(methods, ["padding", "into", "new", "default"]);
        assert_eq!(
            written.qualified,
            [(
                vec!["core".to_owned(), "Widget".to_owned()],
                "size".to_owned()
            )]
        );
    }

    /// A call's receiver is read where one binding or one callee fixes
    /// it: `self`, a typed parameter, a `let` of a constructor's call and
    /// a chain on it. A local bound twice, or by a closure, has none.
    #[test]
    fn a_calls_receiver_is_read_where_its_binding_fixes_it() {
        use super::Receiver;
        let body = "fn view(&self, panel: &Panel, other: Other) {\n\
                    let made = Text::new(\"x\").padding(1);\n\
                    self.draw();\n\
                    panel.size();\n\
                    made.layout();\n\
                    let other = 1;\n\
                    other.wrap();\n\
                    items.iter().map(|item| item.shown());\n\
                    }";
        let written = written(body, &[]);
        let receiver = |name: &str| {
            written
                .methods
                .iter()
                .find(|call| call.name == name)
                .unwrap_or_else(|| panic!("no call of {name}"))
                .receiver
                .clone()
        };
        let path = |segments: &[&str]| segments.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(receiver("draw"), Some(Receiver::SelfValue));
        assert_eq!(receiver("size"), Some(Receiver::Typed(path(&["Panel"]))));
        assert_eq!(
            receiver("layout"),
            Some(Receiver::Method(
                Box::new(Receiver::Returned(path(&["Text", "new"]))),
                "padding".to_owned()
            ))
        );
        assert_eq!(receiver("wrap"), None);
        assert_eq!(receiver("shown"), None);
    }
}
