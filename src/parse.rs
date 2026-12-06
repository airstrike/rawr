//! Parsed Rawr compilation units.

use crate::{item, source, Position, Span};

/// Parsed source items and the statements they surround.
///
/// A unit is not runnable on its own: the compiler resolves it into a
/// program first.
///
/// ```compile_fail
/// let engine = rawr::Engine::new();
/// let unit = engine.parse_unit("40 + 2").unwrap();
/// let _ = engine.eval_ast::<i64>(&unit);
/// ```
#[derive(Clone, Debug)]
pub struct Unit {
    /// Source text used to produce this unit.
    source: source::Map,
    /// Source-level Rawr items.
    items: Box<[item::Parsed]>,
    /// Original imports before legacy hoisting and deduplication.
    imports: Box<[item::Use]>,
    /// Accepted inner attributes of this source file.
    inner_attributes: Box<[item::Attribute]>,
    /// The `macro_rules!` definitions among the items, in source order.
    macros: Box<[item::MacroRules]>,
    /// Where the expansions of the macro calls among the items are laid
    /// out, on lines of `source` past the file's.
    expansions: Box<[crate::diagnostic::source::Expansion]>,
    /// The calls of crates' macros where an item goes, which the parse
    /// leaves as they are.
    calls: Box<[item::MacroCall]>,
    /// Where the first statement outside the items starts, when there is one.
    statements: Option<Position>,
    /// The source with the items blanked: the statements, which the checker
    /// reads as the body of `fn main`.
    script_source: String,
}

impl Unit {
    pub(crate) fn new(
        source: source::Map,
        items: Box<[item::Parsed]>,
        statements: Option<Position>,
        script_source: String,
    ) -> Self {
        Self {
            source,
            items,
            imports: Box::default(),
            inner_attributes: Box::default(),
            macros: Box::default(),
            expansions: Box::default(),
            calls: Box::default(),
            statements,
            script_source,
        }
    }

    pub(crate) fn with_scope(
        mut self,
        imports: Box<[item::Use]>,
        inner_attributes: Box<[item::Attribute]>,
    ) -> Self {
        self.imports = imports;
        self.inner_attributes = inner_attributes;
        self
    }

    pub(crate) fn with_macros(mut self, macros: Box<[item::MacroRules]>) -> Self {
        self.macros = macros;
        self
    }

    pub(crate) fn with_expansions(
        mut self,
        expansions: Box<[crate::diagnostic::source::Expansion]>,
    ) -> Self {
        self.expansions = expansions;
        self
    }

    pub(crate) fn with_calls(mut self, calls: Box<[item::MacroCall]>) -> Self {
        self.calls = calls;
        self
    }

    /// The calls of crates' macros where an item goes, which the parse
    /// leaves as they are.
    pub(crate) fn calls(&self) -> &[item::MacroCall] {
        &self.calls
    }

    /// Where the expansions of the macro calls among the items are laid
    /// out, past the file's lines.
    pub(crate) fn expansions(&self) -> &[crate::diagnostic::source::Expansion] {
        &self.expansions
    }

    /// This unit with what a call among its items expands to laid out
    /// after its text: `text` is the unit's with that after it, which holds
    /// `expansions`, the call's `items` join the unit's, and `masked` is
    /// what its script no longer holds, as the call.
    #[cfg(feature = "rust-import")]
    pub(crate) fn lay_out(
        &mut self,
        text: String,
        expansions: Box<[crate::diagnostic::source::Expansion]>,
        items: Vec<item::Parsed>,
        masked: &[crate::Span],
    ) {
        let mut imports = self.imports.to_vec();
        imports.extend(items.iter().filter_map(|item| match item {
            item::Parsed::Use(used) => Some(used.clone()),
            _ => None,
        }));
        imports.sort_by_key(|used| used.span.start());
        self.imports = imports.into_boxed_slice();
        self.items = self.items.iter().cloned().chain(items).collect();
        self.source = source::Map::new(text);
        self.expansions = expansions;
        if !masked.is_empty() {
            self.script_source =
                source::Map::new(self.script_source.as_str()).without(masked.iter().copied());
            self.statements = crate::parser::first_statement(&self.script_source);
        }
    }

    /// Read `syntax`, the tokens of an expansion laid out of a call at
    /// `at` (on the file's own lines), as the innermost body that holds the
    /// call reads its own, so the resolver reads the paths among them as
    /// that body's.
    #[cfg(feature = "rust-import")]
    pub(crate) fn extend_body(&mut self, at: Position, syntax: &item::BodySyntax) {
        let body = self
            .items
            .iter_mut()
            .flat_map(|parsed| match parsed {
                item::Parsed::Function(function) => std::slice::from_mut(function),
                item::Parsed::Impl(item::Impl { functions, .. })
                | item::Parsed::Trait(item::Trait { functions, .. }) => &mut functions[..],
                item::Parsed::Module(_)
                | item::Parsed::Use(_)
                | item::Parsed::Struct(_)
                | item::Parsed::Enum(_)
                | item::Parsed::TypeAlias(_) => &mut [],
            })
            .filter(|function| contains(function.body_span, at))
            .max_by_key(|function| function.body_span.start());
        if let Some(function) = body {
            function.body_syntax = function.body_syntax.followed_by(syntax);
        }
    }

    /// The calls of crates' macros among the items, taken to expand.
    #[cfg(feature = "rust-import")]
    pub(crate) fn take_calls(&mut self) -> Vec<item::MacroCall> {
        std::mem::take(&mut self.calls).into_vec()
    }

    /// This unit with `items` after its own, which its text doesn't hold.
    #[cfg(feature = "rust-import")]
    pub(crate) fn with_items(mut self, items: &[item::Parsed]) -> Self {
        self.items = self.items.iter().chain(items).cloned().collect();
        self
    }

    /// The `macro_rules!` definitions among the items, in source order.
    #[must_use]
    pub fn macros(&self) -> &[item::MacroRules] {
        &self.macros
    }

    /// Every original import, with its lexical scope, before hoisting or deduplication.
    #[must_use]
    pub fn imports(&self) -> &[item::Use] {
        &self.imports
    }

    /// Accepted inner attributes at the beginning of this source file.
    /// Unsupported prelude-changing attributes cause parsing to fail.
    #[must_use]
    pub fn inner_attributes(&self) -> &[item::Attribute] {
        &self.inner_attributes
    }

    /// Where rustc puts a `use` it suggests among the module's items: at
    /// its first `use`, else at its first item, attributes included.
    #[must_use]
    pub(crate) fn use_placement(&self) -> Option<Position> {
        let module = |header: &item::Header| header.scope.is_none();
        let first_use = self
            .imports
            .iter()
            .filter(|used| module(&used.header) && used.scope.is_none())
            .map(|used| used.header.written_span(used.span).start())
            .min();
        first_use.or_else(|| {
            let items = self
                .items
                .iter()
                .filter(|item| module(item.header()))
                .map(|item| item.header().written_span(item.span()).start());
            let macros = self
                .macros
                .iter()
                .map(|rules| rules.header.written_span(rules.span).start());
            items.chain(macros).min()
        })
    }

    /// Access the parsed unit's source text and positions.
    #[must_use]
    pub const fn source(&self) -> &source::Map {
        &self.source
    }

    /// Access the parsed Rawr item shells.
    #[must_use]
    pub fn items(&self) -> &[item::Parsed] {
        &self.items
    }

    /// The items, to stand one in for another the resolver reads elsewhere.
    #[cfg(feature = "rust-import")]
    pub(crate) fn items_mut(&mut self) -> &mut [item::Parsed] {
        &mut self.items
    }

    /// The items, where the statements start and the statements' source.
    pub(crate) fn parts(&self) -> (&[item::Parsed], Option<Position>, &str) {
        (&self.items, self.statements, &self.script_source)
    }

    pub(crate) fn into_parts(self) -> (source::Map, Box<[item::Parsed]>, Option<Position>, String) {
        (self.source, self.items, self.statements, self.script_source)
    }
}

/// Whether `at` is inside `block`, its braces included.
pub(crate) fn contains(block: Span, at: Position) -> bool {
    block.start() <= at && at <= block.end()
}

#[cfg(test)]
mod tests {
    use crate::{item, Engine, Position, Span};

    fn span(source: &str, fragment: &str) -> Span {
        let start = source.find(fragment).unwrap();
        Span::new(
            Position::new(1, start as u16 + 1),
            Position::new(1, (start + fragment.len()) as u16 + 1),
        )
    }

    #[test]
    fn lexical_imports_preserve_duplicate_locations_and_innermost_blocks() {
        let source = "use dep::Trait; fn left() { use dep::Trait; { use dep::Trait; } fn nested() { use dep::Trait; } } fn right() { use dep::Trait; }";
        let unit = Engine::new().parse_unit(source).unwrap();
        let imports = unit.imports();
        assert_eq!(imports.len(), 5);
        assert_eq!(imports[0].scope, None);
        assert_eq!(
            imports[1].scope,
            Some(span(
                source,
                "{ use dep::Trait; { use dep::Trait; } fn nested() { use dep::Trait; } }"
            ))
        );
        assert_eq!(imports[2].scope, Some(span(source, "{ use dep::Trait; }")));
        let nested = source.find("fn nested()").unwrap();
        assert_eq!(
            imports[3].scope.unwrap().start(),
            Position::new(1, (nested + "fn nested() ".len()) as u16 + 1)
        );
        let right = source.find("fn right()").unwrap();
        assert_eq!(
            imports[4].scope.unwrap().start(),
            Position::new(1, (right + "fn right() ".len()) as u16 + 1)
        );
        assert!(imports
            .windows(2)
            .all(|pair| pair[0].span.start() < pair[1].span.start()));
        // Each block's import is an item of its block.
        let scopes = unit
            .items()
            .iter()
            .filter(|item| matches!(item, item::Parsed::Use(_)))
            .map(item::Parsed::scope)
            .collect::<Vec<_>>();
        assert_eq!(scopes.len(), 5);
        assert!(imports.iter().all(|used| scopes.contains(&used.scope)));
    }

    #[test]
    fn block_items_are_declared_in_their_innermost_blocks() {
        // A body's `const`, `struct` and `fn` are items of their blocks
        // (#1631); a module's stay the module's.
        let source = "const N: u32 = 1; fn main() { const N: u32 = 2; { struct P; } fn f() { const M: u32 = 3; } }";
        let unit = Engine::new().parse_unit(source).unwrap();
        let scope = |name: &str| {
            unit.items()
                .iter()
                .filter_map(|item| match item {
                    item::Parsed::Function(function) if function.name.text == name => {
                        Some(item.scope())
                    }
                    item::Parsed::Struct(declared) if declared.name.text == name => {
                        Some(item.scope())
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let body = span(
            source,
            "{ const N: u32 = 2; { struct P; } fn f() { const M: u32 = 3; } }",
        );
        assert_eq!(scope("N"), [None, Some(body)]);
        assert_eq!(scope("P"), [Some(span(source, "{ struct P; }"))]);
        assert_eq!(scope("f"), [Some(body)]);
        assert_eq!(scope("M"), [Some(span(source, "{ const M: u32 = 3; }"))]);
        assert_eq!(scope("main"), [None]);
    }

    #[test]
    fn lexical_imports_keep_grouped_anonymous_global_and_glob_paths() {
        let source = "fn left() { use ::dep::{Trait as _, nested::{Other as _, more::*}}; } fn right() { use dep::nested::more::*; }";
        let unit = Engine::new().parse_unit(source).unwrap();
        assert_eq!(unit.imports().len(), 4);
        let left = span(
            source,
            "{ use ::dep::{Trait as _, nested::{Other as _, more::*}}; }",
        );
        assert!(unit.imports()[..3]
            .iter()
            .all(|used| used.scope == Some(left)));
        let named = unit
            .imports()
            .iter()
            .flat_map(item::Use::bindings)
            .collect::<Vec<_>>();
        assert_eq!(named.len(), 2);
        assert!(named.iter().all(|(name, _)| name.text.starts_with("_ ")));
        let paths = named
            .iter()
            .map(|(_, path)| path.iter().map(|part| part.as_str()).collect::<Vec<_>>())
            .collect::<Vec<_>>();
        assert!(paths.contains(&vec!["dep", "Trait"]));
        assert!(paths.contains(&vec!["dep", "nested", "Other"]));
        assert!(unit.imports()[..3].iter().all(item::Use::global));
        let globs = unit
            .imports()
            .iter()
            .filter(|used| matches!(used.tree, item::UseTree::Glob { .. }))
            .collect::<Vec<_>>();
        assert_eq!(globs.len(), 2);
        assert_ne!(globs[0].scope, globs[1].scope);
    }

    /// A group with no prefix imports each member on its own, as
    /// zerocopy's `use {FromZeros as FromZeroes, ..};` does.
    #[test]
    fn an_import_group_with_no_prefix_imports_each_member() {
        let source = "use {Zeros as Zeroes, layout::Ref as Verified};";
        let unit = Engine::new().parse_unit(source).unwrap();
        let named = unit
            .imports()
            .iter()
            .flat_map(item::Use::bindings)
            .map(|(name, path)| {
                let path = path.iter().map(|part| part.as_str()).collect::<Vec<_>>();
                (name.text.to_string(), path.join("::"))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            named,
            [
                ("Zeroes".to_owned(), "Zeros".to_owned()),
                ("Verified".to_owned(), "layout::Ref".to_owned()),
            ]
        );
    }

    #[test]
    fn lexical_imports_exclude_disabled_items_and_parser_failures_do_not_leak() {
        let engine = Engine::new();
        let source = "#[cfg(test)] fn disabled() { use dep::Hidden; } fn enabled() { let text = \"use dep::Fake; { }\"; use dep::Visible; }";
        let unit = engine.parse_unit(source).unwrap();
        assert_eq!(unit.imports().len(), 1);
        assert_eq!(unit.imports()[0].bindings()[0].0.text, "Visible");
        assert!(engine
            .parse_unit("#![allow(dead_code)] fn broken() { use dep::Leaked;")
            .is_err());
        let clean = engine.parse_unit("fn clean() {}").unwrap();
        assert!(clean.imports().is_empty());
        assert!(clean.inner_attributes().is_empty());
    }

    #[test]
    fn lexical_imports_retain_lints_and_refuse_unsupported_prelude_changes() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit("#![allow(dead_code)] use dep::Trait;")
            .unwrap();
        assert_eq!(unit.inner_attributes().len(), 1);
        assert_eq!(
            unit.inner_attributes()[0].path.segments[0].name.text,
            "allow"
        );
        for attribute in ["no_std", "no_implicit_prelude"] {
            let error = engine
                .parse_unit(format!("#![{attribute}] fn main() {{}}"))
                .unwrap_err();
            assert!(error.to_string().contains("unsupported inner attribute"));
            assert!(error.to_string().contains(attribute));
        }
    }

    /// A qualified type whose trait's arguments and path end in one `>>`
    /// reads as it does with the two apart, as rustc reads it.
    #[test]
    fn a_qualified_type_closes_with_its_traits_double_angle() {
        let engine = Engine::new();
        for written in [
            "fn sum(a: i32) -> <i32 as Joined<i32>>::Output { a }",
            "fn sum(a: i32) -> <i32 as Joined<i32> >::Output { a }",
            "fn sum(a: Vec<i32>) -> <Vec<i32>>::Item { a }",
        ] {
            engine
                .parse_unit(written)
                .unwrap_or_else(|error| panic!("{written}: {error}"));
        }
    }
}
