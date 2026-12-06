//! A crate module's file as the program module that holds its generic
//! items (`crate_source`).

/// The crate module's file `text` with only its generic items, its `use`
/// declarations and its `macro_rules!` definitions at their places
/// (`polyglot::generic_items`), everything else blank but its line breaks,
/// and a glob import of the crate module at `path` after them, when the
/// program can name it (`located::Located::nameable`), then a
/// function that binds each concrete item (`bound`). The generic inherent
/// methods of the crate's concrete types are their trait's, which is
/// declared after the module's text (`crate_source::inherent`). Rawr
/// reads the concrete items only as far as their bounds, so a concrete
/// item it can't parse is no error. The binding functions bind the
/// derives of the types the module names from elsewhere too, `imported`.
/// A runner's program, whose runner is built, takes no binding functions
/// ([`Bindings::Left`]), and a check's binds only the concrete items
/// `bound` names (`prepared`). A generic item stays only when `reached` has its
/// name (an instance included it, D1130.1). `registry` is the program's path to
/// the module's forwarders in its crate's canonical copy (`canonical`),
/// whose glob gives its bodies the module's private items as rustc lets
/// the module's own name them. A module the program can't name takes its
/// public items there too ([`rawr_runtime::naming::ITEMS`]): each module has one route to
/// its items. Each binding its bindings leave out comes with it
/// (`bound::LeftOut`).
pub(crate) fn text<S: AsRef<str>>(
    text: &str,
    path: Option<&[S]>,
    registry: Option<&[S]>,
    bindings: Bindings,
    imported: &[super::bound::Derived],
    reached: &dyn Fn(&str) -> bool,
    bound: &dyn Fn(&str) -> bool,
    instances: &super::bound::Instances,
) -> (String, super::bound::LeftOut) {
    let items = super::super::polyglot::generic_items(text, reached);
    let mut generic = String::with_capacity(text.len());
    for (at, character) in text.char_indices() {
        let inside = items.kept.iter().any(|range| range.contains(&at));
        if inside || matches!(character, '\n' | '\r') {
            generic.push(character);
        } else {
            generic.push_str(&" ".repeat(character.len_utf8()));
        }
    }
    let mut replaced = items.replaced;
    replaced.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
    for (range, written) in replaced {
        generic.replace_range(range, &written);
    }
    generic.push_str(&items.declared);
    generic.push_str(APPENDED);
    if let Some(path) = path {
        generic.push_str(&glob(path));
    }
    if let Some(registry) = registry {
        generic.push_str(&format!("use {}::*;\n", joined(registry)));
        if path.is_none() {
            generic.push_str(&format!(
                "use {}::{}::*;\n",
                joined(registry),
                rawr_runtime::naming::ITEMS
            ));
        }
    }
    let mut left_out = super::bound::LeftOut::new();
    if bindings == Bindings::Written {
        let (functions, left) = super::bound::functions_left_out(text, imported, bound, instances);
        generic.push_str(&functions);
        left_out = left;
    }
    (generic, left_out)
}

/// `text` with each of its public `use` declarations blank but its line
/// breaks. A module opened for its prepared items alone (`prepared`)
/// binds no generic item, and its glob of the native module re-exports
/// every public name, so a re-export through a private child module, as
/// iced's `layout` has `mod limits; pub use limits::Limits;`, needn't
/// resolve from the program module.
pub(crate) fn without_reexports(text: &str) -> String {
    let tokens = super::super::polyglot::placed(text);
    let mut kept = text.to_owned();
    for item in super::super::polyglot::module_items(text, &tokens) {
        if item.keyword != "use" || !super::bound::public(&tokens, &item) {
            continue;
        }
        let blank = text[item.bytes.clone()]
            .chars()
            .map(|character| match character {
                '\n' | '\r' => character.to_string(),
                _ => " ".repeat(character.len_utf8()),
            })
            .collect::<String>();
        kept.replace_range(item.bytes.clone(), &blank);
    }
    kept
}

/// Each of `text`'s public `use` declarations, one per line: what
/// [`without_reexports`] blanks, which the module run from source still
/// resolves, so both forms demand its paths (D1122.2). Then each of its
/// `use` declarations, public or not, one per line: the names its public
/// ones' paths may start at, as iced's `pub use crate::core::Code;` starts
/// at `use iced_winit::core;`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn reexports(text: &str) -> (String, String) {
    let tokens = super::super::polyglot::placed(text);
    let mut public = String::new();
    let mut every = String::new();
    for item in super::super::polyglot::module_items(text, &tokens) {
        if item.keyword != "use" {
            continue;
        }
        let declared = &text[item.bytes.clone()];
        if super::bound::public(&tokens, &item) {
            public.push_str(declared);
            public.push('\n');
        }
        every.push_str(declared);
        every.push('\n');
    }
    (public, every)
}

/// The line before the globs and bindings rawr appends to a module's text
/// ([`text`]): what follows it is rawr's, never the module's.
const APPENDED: &str = "\n// rawr: the module's own globs and bindings follow\n";

/// Whether byte `at` of `text`, a program module's text, is in one of the
/// crate module's own items other than a `use`: a body the program runs
/// from source, as `text()`'s literal of a native `Text` with private
/// fields, which no binding holds. Its failure is the check's to settle by
/// what runs from source (D1120.2), not a binding's to refuse (D1120.4).
#[cfg_attr(
    not(all(feature = "rust-import", not(target_arch = "wasm32"))),
    allow(dead_code, reason = "only a Cargo package's check refuses bindings")
)]
pub(crate) fn in_own_item(text: &str, at: usize) -> bool {
    if text.rfind(APPENDED).is_some_and(|start| at >= start) {
        return false;
    }
    let tokens = super::super::polyglot::placed(text);
    super::super::polyglot::module_items(text, &tokens)
        .into_iter()
        .any(|item| item.keyword != "use" && item.bytes.contains(&at))
}

/// The name a prepared module's `use` that rawr's check refused is kept
/// by (D1120.4), an import it can't resolve that no binding's text holds,
/// as glam's `use core::arch::aarch64::*;`: `use` and its tree, written
/// with no spaces. One that starts at a sysroot crate names the same in
/// every module, so it is refused in each ([`without_refused_imports`]);
/// any other only in its own, by its start. A failure at one name of a
/// group, as `LocalPinned` of `use parts::{LocalPinned, Pinned};`, refuses
/// that name alone: the key adds where the name starts in the `use`.
#[cfg_attr(
    not(all(feature = "rust-import", not(target_arch = "wasm32"))),
    allow(dead_code, reason = "only a Cargo package's check refuses bindings")
)]
pub(crate) fn refused_import(text: &str, at: usize) -> Option<String> {
    let tokens = super::super::polyglot::placed(text);
    let item = super::super::polyglot::module_items(text, &tokens)
        .into_iter()
        .find(|item| item.keyword == "use" && item.bytes.contains(&at))?;
    refused_import_in(text, &tokens, &item.bytes, at)
}

/// [`refused_import`] at `at` in the `use` at `bytes` of `text`, whose
/// tokens are `tokens`: a module's imports are keyed by one tokenizing of
/// its text.
fn refused_import_in(
    text: &str,
    tokens: &[(super::super::polyglot::Token<'_>, usize)],
    bytes: &std::ops::Range<usize>,
    at: usize,
) -> Option<String> {
    use super::super::polyglot::Token;
    // A glob rawr appends after the module's text ([`APPENDED`]), as its
    // registry's, is never the module's own import to refuse.
    if text.rfind(APPENDED).is_some_and(|start| at >= start) {
        return None;
    }
    let first = tokens.partition_point(|(_, placed)| *placed < bytes.start);
    let last = tokens.partition_point(|(_, placed)| *placed < bytes.end);
    let mut tree = String::new();
    for (token, _) in &tokens[first..last] {
        match token {
            Token::Ident(name, _) => {
                if tree.ends_with(|last: char| last.is_alphanumeric() || last == '_') {
                    tree.push(' ');
                }
                tree.push_str(name);
            }
            Token::Punct(byte) => tree.push(char::from(*byte)),
            _ => {}
        }
    }
    // The item's attributes and visibility come before its keyword.
    let tree = &tree[tree.find("use")?..];
    // A sysroot crate's path names the same in every module; any other,
    // as softbuffer's `use backend_dispatch::*;` of its own child module,
    // only in its own.
    let sysroot = [
        "use core::",
        "use std::",
        "use alloc::",
        "use ::core::",
        "use ::std::",
    ]
    .iter()
    .any(|start| tree.starts_with(start));
    // The innermost name of a group the failure is at. Its key is the
    // `use` up to its first group, which refusing a name never blanks,
    // and the name, so a group with a name already blank keys it alike.
    let named = group_names(tokens, bytes)
        .into_iter()
        .filter(|name| name.contains(&at))
        .min_by_key(|name| name.len());
    Some(match (named, tree.find('{')) {
        (Some(name), Some(brace)) => {
            let head = &tree[..=brace];
            let written = text[name.clone()]
                .chars()
                .filter(|character| !character.is_whitespace())
                .collect::<String>();
            if sysroot {
                format!("{head}#{written}")
            } else {
                format!("{head}@{}#{}", bytes.start, name.start - bytes.start)
            }
        }
        _ if sysroot => tree.to_owned(),
        _ => format!("{tree}@{}", bytes.start),
    })
}

/// The byte range of each name in a group of the `use` at `bytes`, by
/// `tokens`: `B` and `C` of `use a::{B, c::C};`'s `c::C`, and `c::C` itself.
fn group_names(
    tokens: &[(super::super::polyglot::Token<'_>, usize)],
    bytes: &std::ops::Range<usize>,
) -> Vec<std::ops::Range<usize>> {
    use super::super::polyglot::Token;
    let mut names = Vec::new();
    // Where the name open in each group so far starts.
    let mut open: Vec<Option<usize>> = Vec::new();
    let mut end = bytes.start;
    for (token, at) in tokens.iter().filter(|(_, at)| bytes.contains(at)) {
        match token {
            Token::Punct(b'{') => open.push(None),
            Token::Punct(b',') => {
                if let Some(start) = open.last_mut().and_then(Option::take) {
                    names.push(start..end);
                }
            }
            Token::Punct(b'}') => {
                if let Some(Some(start)) = open.pop() {
                    names.push(start..end);
                }
            }
            _ => {
                if let Some(start @ None) = open.last_mut() {
                    *start = Some(*at);
                }
            }
        }
        end = at
            + match token {
                Token::Ident(name, _) => name.len(),
                Token::Punct(_) => 1,
                Token::Str(text) => text.len() + 2,
            };
    }
    names
}

/// `text` with each `use` blank, but its line breaks, that `refused` says
/// rawr's check refused ([`refused_import`]), and each refused name of a
/// group blank with its comma: the module's bindings take their names from
/// its other imports, and a binding that needed the refused one fails and
/// is refused on its own.
pub(crate) fn without_refused_imports(text: &str, refused: &dyn Fn(&str) -> bool) -> String {
    let tokens = super::super::polyglot::placed(text);
    let blank = |kept: &mut String, bytes: std::ops::Range<usize>| {
        let spaces = text[bytes.clone()]
            .chars()
            .map(|character| match character {
                '\n' | '\r' => character.to_string(),
                _ => " ".repeat(character.len_utf8()),
            })
            .collect::<String>();
        kept.replace_range(bytes, &spaces);
    };
    let mut kept = text.to_owned();
    for item in super::super::polyglot::module_items(text, &tokens) {
        if item.keyword != "use" {
            continue;
        }
        let key = |at| refused_import_in(text, &tokens, &item.bytes, at);
        if key(item.bytes.start).is_some_and(|name| refused(&name)) {
            blank(&mut kept, item.bytes.clone());
            continue;
        }
        for name in group_names(&tokens, &item.bytes) {
            if !key(name.start).is_some_and(|key| refused(&key)) {
                continue;
            }
            // The name and the comma after it, else the one before it.
            let after = text[name.end..item.bytes.end]
                .find(|character: char| !character.is_whitespace())
                .map(|offset| name.end + offset)
                .filter(|&at| text.as_bytes()[at] == b',');
            let before = text[item.bytes.start..name.start]
                .rfind(|character: char| !character.is_whitespace())
                .map(|offset| item.bytes.start + offset)
                .filter(|&at| text.as_bytes()[at] == b',');
            match (after, before) {
                (Some(comma), _) => blank(&mut kept, name.start..comma + 1),
                (None, Some(comma)) => blank(&mut kept, comma..name.end),
                (None, None) => blank(&mut kept, name),
            }
        }
    }
    kept
}

/// `text`, a kept module's program text, with each name a `use` binds that
/// `unheld` holds blank, with its comma, and a `use` that binds only such
/// names blank whole: the module re-exports an item that runs from source,
/// which no seed includes, so no check can bind the name, as iced's `pub
/// use crate::core::{.., never}` names iced_core's generic `never` (#2698).
/// A program path to it is routed to its own module (`Prepared::routes`).
pub(crate) fn without_unheld_reexports(
    text: &str,
    unheld: &std::collections::BTreeSet<String>,
) -> String {
    use super::super::polyglot::Token;
    if unheld.is_empty() {
        return text.to_owned();
    }
    let tokens = super::super::polyglot::placed(text);
    let blank = |kept: &mut String, bytes: std::ops::Range<usize>| {
        let spaces = text[bytes.clone()]
            .chars()
            .map(|character| match character {
                '\n' | '\r' => character.to_string(),
                _ => " ".repeat(character.len_utf8()),
            })
            .collect::<String>();
        kept.replace_range(bytes, &spaces);
    };
    // The name a `use` tree at `bytes` binds: its last identifier, the
    // alias after `as` too, unless it ends in a group or a glob.
    let bound = |bytes: &std::ops::Range<usize>| {
        let mut last = None;
        for (token, _) in tokens.iter().filter(|(_, at)| bytes.contains(at)) {
            last = match token {
                Token::Ident(name, _) => Some(*name),
                Token::Punct(b'{' | b'}' | b'*') => None,
                _ => last,
            };
        }
        last.filter(|name| !matches!(*name, "self" | "_"))
    };
    let mut kept = text.to_owned();
    for item in super::super::polyglot::module_items(text, &tokens) {
        if item.keyword != "use" {
            continue;
        }
        let names = group_names(&tokens, &item.bytes);
        if names.is_empty() {
            if bound(&item.bytes).is_some_and(|name| unheld.contains(name)) {
                blank(&mut kept, item.bytes.clone());
            }
            continue;
        }
        for name in names {
            let written = &text[name.clone()];
            if written.contains(['{', '*'])
                || !bound(&name).is_some_and(|bound| unheld.contains(bound))
            {
                continue;
            }
            // The name and the comma after it, else the one before it.
            let after = text[name.end..item.bytes.end]
                .find(|character: char| !character.is_whitespace())
                .map(|offset| name.end + offset)
                .filter(|&at| text.as_bytes()[at] == b',');
            let before = text[item.bytes.start..name.start]
                .rfind(|character: char| !character.is_whitespace())
                .map(|offset| item.bytes.start + offset)
                .filter(|&at| text.as_bytes()[at] == b',');
            match (after, before) {
                (Some(comma), _) => blank(&mut kept, name.start..comma + 1),
                (None, Some(comma)) => blank(&mut kept, comma..name.end),
                (None, None) => blank(&mut kept, name),
            }
        }
    }
    kept
}

/// `text`, a prepared module's program text, with each `use` blank whose
/// names the rest of the text never writes: its items are native, so an
/// import none of its bindings name does nothing, and one of an item its
/// crate restricts would name what no other crate can (harfrust's
/// `pub(crate) use cache::LookupCache;`). A glob stays.
pub(crate) fn without_unused_imports(text: &str) -> String {
    use super::super::polyglot::Token;
    let tokens = super::super::polyglot::placed(text);
    let items = super::super::polyglot::module_items(text, &tokens);
    let uses = items
        .iter()
        .filter(|item| item.keyword == "use")
        .collect::<Vec<_>>();
    // A macro's own text names it, as naga's `macro_rules! resolve` beside
    // `pub(super) use resolve;`: no binding does.
    let inside = |at: usize| {
        items
            .iter()
            .any(|item| matches!(item.keyword, "use" | "macro_rules") && item.bytes.contains(&at))
    };
    let written = tokens
        .iter()
        .filter(|(_, at)| !inside(*at))
        .filter_map(|(token, _)| match token {
            Token::Ident(name, _) => Some(*name),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    let mut kept = text.to_owned();
    for item in &uses {
        let own = tokens
            .iter()
            .filter(|(_, at)| item.bytes.contains(at))
            .map(|(token, _)| token)
            .collect::<Vec<_>>();
        let glob = own.iter().any(|token| **token == Token::Punct(b'*'));
        let used = own.iter().any(|token| match token {
            Token::Ident(name, _) => {
                !matches!(
                    *name,
                    "use" | "pub" | "crate" | "super" | "self" | "as" | "in"
                ) && written.contains(name)
            }
            _ => false,
        });
        if glob || used {
            continue;
        }
        let blank = text[item.bytes.clone()]
            .chars()
            .map(|character| match character {
                '\n' | '\r' => character.to_string(),
                _ => " ".repeat(character.len_utf8()),
            })
            .collect::<String>();
        kept.replace_range(item.bytes.clone(), &blank);
    }
    kept
}

/// Whether a program module of a crate module's generic items has the
/// functions that bind its concrete items.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Bindings {
    /// The check that builds the runner reads them, so the runner binds
    /// every concrete item.
    Written,
    /// The runner's own compile of the program, whose runner is built.
    Left,
}

/// The public glob import of the native crate module at `path` that a
/// program module of its generic items ends with. In that module the
/// crate's name is the native crate's (`resolve::package`).
fn glob<S: AsRef<str>>(path: &[S]) -> String {
    format!("\npub use {}::*;\n", joined(path))
}

/// `path` written with `::` between its segments.
fn joined<S: AsRef<str>>(path: &[S]) -> String {
    path.iter()
        .map(AsRef::as_ref)
        .collect::<Vec<_>>()
        .join("::")
}

#[cfg(test)]
mod tests {
    /// The import a check refused, which no binding's text holds, is gone
    /// from the module's text, its line kept, and the others stay.
    #[test]
    fn a_refused_import_is_blank() {
        let text = "use core::arch::aarch64::*;\nuse super::Near;\npub struct V(u8);\n";
        assert_eq!(
            super::refused_import(text, 10).as_deref(),
            Some("use core::arch::aarch64::*;")
        );
        assert_eq!(
            super::refused_import(text, 30).as_deref(),
            Some("use super::Near;@28")
        );
        assert_eq!(super::refused_import(text, 50), None);
        // The registry glob rawr appends is never refused as the module's.
        let appended = format!(
            "{text}{}use crate::__rawr_registry::m::*;\n",
            super::APPENDED
        );
        let glob = appended.rfind("use crate").expect("the appended glob");
        assert_eq!(super::refused_import(&appended, glob + 4), None);
        // A failure in the module's own struct is in no import, and in no
        // binding either, so it refuses neither.
        assert!(super::in_own_item(text, 50));
        assert!(!super::in_own_item(text, 10));
        assert!(!super::in_own_item(&appended, glob + 4));
        let kept =
            super::without_refused_imports(text, &|name| name == "use core::arch::aarch64::*;");
        assert_eq!(kept.len(), text.len());
        assert_eq!(
            kept.lines().map(str::trim).collect::<Vec<_>>(),
            ["", "use super::Near;", "pub struct V(u8);"]
        );
    }

    /// A kept module's re-export of a from-source item no seed includes
    /// leaves that name out, the group's others kept, and a `use` of it
    /// alone goes whole (#2698).
    #[test]
    fn an_unheld_reexport_is_blank_alone() {
        let text = "pub use crate::core::{Alignment, Length, never};\n\
                    pub use crate::core::never as unreachable;\n\
                    pub use crate::core::theme;\n";
        let unheld = ["never", "unreachable"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let kept = super::without_unheld_reexports(text, &unheld);
        assert_eq!(kept.len(), text.len());
        assert_eq!(
            kept.lines()
                .map(|line| line.split_whitespace().collect::<String>())
                .collect::<Vec<_>>(),
            [
                "pubusecrate::core::{Alignment,Length};",
                "",
                "pubusecrate::core::theme;"
            ]
        );
        let none = std::collections::BTreeSet::new();
        assert_eq!(super::without_unheld_reexports(text, &none), text);
    }

    /// A failure at one name of a `use` group refuses that name alone, as
    /// rustc's E0432 is at it: the group's other names stay.
    #[test]
    fn a_refused_name_of_a_group_is_blank_alone() {
        let text = "pub use parts::{LocalPinned, Pinned, tally::{Shown, Kept}};\n";
        let at = |name: &str| text.find(name).expect("the name");
        let local = super::refused_import(text, at("LocalPinned")).expect("a key");
        assert_eq!(local, "use parts::{@0#16");
        let kept_name = super::refused_import(text, at("Kept")).expect("a key");
        // The path before the group is the whole `use`'s.
        assert_eq!(
            super::refused_import(text, at("parts")).as_deref(),
            Some("use parts::{LocalPinned,Pinned,tally::{Shown,Kept}};@0")
        );
        let kept = super::without_refused_imports(text, &|name| name == local || name == kept_name);
        assert_eq!(kept.len(), text.len());
        assert_eq!(
            kept.split_whitespace().collect::<String>(),
            "pubuseparts::{Pinned,tally::{Shown}};"
        );
        // A name refused once another is blank keys alike, as the check
        // reads the text the earlier refusal left.
        let pinned = at(" Pinned") + 1;
        assert_eq!(
            super::refused_import(&kept, pinned),
            super::refused_import(text, pinned)
        );
        let sysroot = "use core::arch::{a, b};\n";
        assert_eq!(
            super::refused_import(sysroot, sysroot.find('b').expect("b")).as_deref(),
            Some("use core::arch::{#b")
        );
    }

    /// A prepared module keeps an import its bindings name and a glob,
    /// and drops the rest.
    #[test]
    fn a_prepared_module_drops_the_imports_nothing_names() {
        let text = "pub(crate) use cache::LookupCache;\nuse super::Plan;\nuse super::*;\n\
                    macro_rules! resolve { () => { resolve!() } }\npub(super) use resolve;\n\
                    fn __rawr_bind_0() -> Plan { Plan::new() }\n";
        let kept = super::without_unused_imports(text);
        assert!(!kept.contains("LookupCache"), "{kept}");
        assert!(!kept.contains("use resolve;"), "{kept}");
        assert!(kept.contains("use super::Plan;"), "{kept}");
        assert!(kept.contains("use super::*;"), "{kept}");
        assert_eq!(kept.len(), text.len());
    }

    /// A module's generic function, generic type with each of its impls,
    /// and generic type alias stay at their places with its imports; its
    /// concrete types, their impls, an alias with only lifetime parameters
    /// and its other concrete items go, one rawr can't parse included, the
    /// glob of the crate module comes after them, and functions that bind
    /// the concrete items.
    #[test]
    fn a_module_keeps_its_generic_items_and_imports_at_their_places() {
        let text = "use std::fmt::Debug;\n\
                    pub struct Tint { pub red: u8 }\n\
                    static SHADED: Counter = Counter { count: 0 };\n\
                    fn darken<'a>(tint: &'a Tint) -> &'a Tint { tint }\n\
                    pub fn shade(tint: impl Into<Tint>) -> Tint { darken(tint.into()) }\n\
                    #[derive(Clone)]\n\
                    pub struct Panel<M> { items: Vec<M> }\n\
                    impl<M: Debug> Panel<M> { pub fn len(&self) -> usize { self.items.len() } }\n\
                    impl From<[u8; 1]> for Tint { fn from([red]: [u8; 1]) -> Self { Tint { red } } }\n\
                    impl Panel<u8> { pub fn first(&self) -> u8 { self.items[0] } }\n\
                    pub type Shading<'a, T> = Box<dyn Fn(&T) -> Tint + 'a>;\n\
                    pub type Named<'a> = &'a str;\n";
        let generic = super::text(
            text,
            Some(&["events", "tinted"][..]),
            None,
            super::Bindings::Written,
            &[],
            &|_| true,
            &|_| true,
            &Default::default(),
        )
        .0;
        let (kept, bound) = generic
            .split_once("\n#[allow(dead_code)]")
            .unwrap_or((&generic, ""));
        let lines = kept.lines().map(str::trim_end).collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                "use std::fmt::Debug;",
                "",
                "",
                "",
                "pub fn shade(tint: impl Into<Tint>) -> Tint { darken(tint.into()) }",
                "#[derive(Clone)]",
                "pub struct Panel<M> { items: Vec<M> }",
                "impl<M: Debug> Panel<M> { pub fn len(&self) -> usize { self.items.len() } }",
                "",
                "impl Panel<u8> { pub fn first(&self) -> u8 { self.items[0] } }",
                "pub type Shading<'a, T> = Box<dyn Fn(&T) -> Tint + 'a>;",
                "",
                "",
                "// rawr: the module's own globs and bindings follow",
                "",
                "pub use events::tinted::*;",
            ]
        );
        assert!(bound.contains("darken(__a0)"), "{bound}");
    }

    /// A generic method of a concrete type's inherent impl is its trait's,
    /// declared after the text, its visibility blank, and the impl's
    /// concrete method goes, named by a binding function instead.
    #[test]
    fn a_concrete_types_generic_method_is_its_inherent_traits() {
        let text = "impl Style {\n\
                    pub fn tint(&self) -> Tint { self.tint }\n\
                    pub fn retinted(self, tint: impl Into<Tint>) -> Self { Self { tint: tint.into(), ..self } }\n\
                    }\n";
        let generic = super::text(
            text,
            Some(&["events", "tinted"][..]),
            None,
            super::Bindings::Written,
            &[],
            &|_| true,
            &|_| true,
            &Default::default(),
        )
        .0;
        let (kept, bound) = generic
            .split_once("\n#[allow(dead_code)]")
            .unwrap_or((&generic, ""));
        let lines = kept.lines().map(str::trim_end).collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                "impl __rawr_inherent__Style for Style {",
                "",
                "    fn retinted(self, tint: impl Into<Tint>) -> Self { Self { tint: tint.into(), ..self } }",
                "}",
                "",
                "pub trait __rawr_inherent__Style {",
                "    fn retinted(self, tint: impl Into<Tint>) -> Self;",
                "}",
                "",
                "// rawr: the module's own globs and bindings follow",
                "",
                "pub use events::tinted::*;",
            ]
        );
        assert!(bound.contains("Style::tint(__a0)"), "{bound}");
    }

    /// An inherent impl whose parameters are lifetimes alone is of a
    /// concrete type, as rustc instantiates no lifetime: its generic method
    /// is its trait's, the trait taking the impl's lifetimes, as iced's
    /// `impl<'a> Element<'a, ..>` gives `new(impl Widget + 'a)`. One with a
    /// type parameter stays native.
    #[test]
    fn a_lifetime_only_inherent_impls_generic_method_is_its_traits() {
        let text = "impl<'a> Stack<'a> {\n\
                    pub fn new(item: impl Stacked + 'a) -> Self { Self(Box::new(item)) }\n\
                    }\n\
                    impl<T> Plate<T> {\n\
                    pub fn with(item: impl Stacked) -> u8 { 0 }\n\
                    }\n";
        let generic = super::text(
            text,
            Some(&["events", "stacked"][..]),
            None,
            super::Bindings::Left,
            &[],
            &|_| true,
            &|_| true,
            &Default::default(),
        )
        .0;
        for declared in [
            "impl<'a> __rawr_inherent__Stack<'a> for Stack<'a> {",
            "pub trait __rawr_inherent__Stack<'a> {",
            "    fn new(item: impl Stacked + 'a) -> Self;",
        ] {
            assert!(generic.contains(declared), "{declared}:\n{generic}");
        }
        assert!(!generic.contains("__rawr_inherent__Plate"), "{generic}");
    }

    /// Each inherent impl of a type that gives generic methods is a trait
    /// of its own, as two `impl Tally` blocks are, so the two never clash.
    #[test]
    fn two_inherent_impls_of_a_type_are_two_traits() {
        let text = "impl Tally {\n\
                    pub fn diff(&mut self, items: &mut [impl Shown]) {}\n\
                    }\n\
                    impl Tally {\n\
                    pub fn marked<M>(&mut self, items: &mut [impl Diffed<M>]) {}\n\
                    }\n";
        let generic = super::text(
            text,
            Some(&["events", "tinted"][..]),
            None,
            super::Bindings::Left,
            &[],
            &|_| true,
            &|_| true,
            &Default::default(),
        )
        .0;
        for declared in [
            "impl __rawr_inherent__Tally for Tally {",
            "impl __rawr_inherent__Tally__1 for Tally {",
            "pub trait __rawr_inherent__Tally {",
            "pub trait __rawr_inherent__Tally__1 {",
        ] {
            assert!(generic.contains(declared), "{declared}:\n{generic}");
        }
    }

    /// A crate trait's generic impl for a crate type runs from source, and
    /// one for a reference or a primitive stays native, as iced's `impl<..>
    /// Widget<..> for &str` beside `Text`'s.
    #[test]
    fn a_trait_impl_runs_from_source_only_for_a_named_type() {
        let text = "impl<M> Diffed<M> for Label {\n\
                    fn label(&mut self) -> String { String::new() }\n\
                    }\n\
                    impl<M> Diffed<M> for &str {\n\
                    fn label(&mut self) -> String { String::new() }\n\
                    }\n\
                    impl<'a, M> Diffed<M> for Text<'a> {}\n\
                    impl<T> Meta for Option<T> where T: Meta {}\n";
        let generic = super::text(
            text,
            Some(&["events", "tinted"][..]),
            None,
            super::Bindings::Left,
            &[],
            &|_| true,
            &|_| true,
            &Default::default(),
        )
        .0;
        assert!(
            generic.contains("impl<M> Diffed<M> for Label {"),
            "{generic}"
        );
        assert!(!generic.contains("for &str"), "{generic}");
        // A lifetime of the self type is no type parameter, and an impl
        // whose self type names its own type parameter stays native.
        assert!(generic.contains("for Text<'a> {}"), "{generic}");
        assert!(!generic.contains("for Option<T>"), "{generic}");
        // One for a type the program reaches by no name stays native.
        let unreached = super::text(
            text,
            Some(&["events", "tinted"][..]),
            None,
            super::Bindings::Left,
            &[],
            &|name| name != "Label",
            &|_| true,
            &Default::default(),
        )
        .0;
        assert!(!unreached.contains("for Label {"), "{unreached}");
    }

    /// A module's re-exports, which its prepared form blanks, are what
    /// both forms demand: its `pub use` declarations alone, as
    /// [`super::without_reexports`] reads them.
    #[test]
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    fn a_modules_reexports_are_its_public_uses() {
        let text = "use std::fmt;\npub use parts::tally::{LocalPinned, Pinned};\npub(crate) use super::Near;\npub struct V(u8);\n";
        assert_eq!(
            super::reexports(text).0,
            "pub use parts::tally::{LocalPinned, Pinned};\n"
        );
        assert!(!super::without_reexports(text).contains("parts"));
    }
}
