//! A crate module's file as the program module that holds its generic
//! items (`crate_source`).

use std::collections::BTreeMap;

use rawr_resolve::project::polyglot::{module_items, placed, ModuleItem, Token};

/// A type a module declares, by its name, with the program's path to it
/// where an ancestor re-exports it
/// (`crate_source::located::Located::reexported`).
pub(crate) type Reexported = (String, Box<[rawr_runtime::ImmutableString]>);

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
/// `bound` names (`prepared`). A generic item stays only when `reached` asks
/// for it ([`Asked`]). Each binding its bindings leave out comes with it
/// (`bound::LeftOut`).
pub(crate) fn text<S: AsRef<str>>(
    text: &str,
    (path, reexported): (Option<&[S]>, &[Reexported]),
    bindings: Bindings,
    imported: &[super::bound::Derived],
    reached: &dyn Fn(Asked<'_>) -> bool,
    bound: &dyn Fn(&str) -> bool,
    instances: &super::bound::Instances,
) -> (String, super::bound::LeftOut) {
    let items = generic_items(text, reached);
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
    match path {
        Some(path) => generic.push_str(&glob(path)),
        // A module no other crate names has no glob: each type of it an
        // ancestor re-exports is imported from there, so its bindings
        // name it as its own text does, unless the module's text declares
        // it here, as a generic type the program runs from source.
        None => {
            let tokens = placed(&generic);
            let declared = module_items(&generic, &tokens)
                .into_iter()
                .filter_map(|item| item.name)
                .collect::<Vec<_>>();
            let imports = reexported
                .iter()
                .filter(|(name, _)| !declared.contains(&name.as_str()))
                .map(|(_, path)| format!("use {};\n", joined(path)))
                .collect::<String>();
            generic.push_str(&imports);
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
    let tokens = rawr_resolve::project::polyglot::placed(text);
    let mut kept = text.to_owned();
    for item in rawr_resolve::project::polyglot::module_items(text, &tokens) {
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
    let tokens = rawr_resolve::project::polyglot::placed(text);
    let mut public = String::new();
    let mut every = String::new();
    for item in rawr_resolve::project::polyglot::module_items(text, &tokens) {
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
    let tokens = rawr_resolve::project::polyglot::placed(text);
    rawr_resolve::project::polyglot::module_items(text, &tokens)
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
    let tokens = rawr_resolve::project::polyglot::placed(text);
    let item = rawr_resolve::project::polyglot::module_items(text, &tokens)
        .into_iter()
        .find(|item| item.keyword == "use" && item.bytes.contains(&at))?;
    refused_import_in(text, &tokens, &item.bytes, at)
}

/// [`refused_import`] at `at` in the `use` at `bytes` of `text`, whose
/// tokens are `tokens`: a module's imports are keyed by one tokenizing of
/// its text.
fn refused_import_in(
    text: &str,
    tokens: &[(rawr_resolve::project::polyglot::Token<'_>, usize)],
    bytes: &std::ops::Range<usize>,
    at: usize,
) -> Option<String> {
    use rawr_resolve::project::polyglot::Token;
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
    tokens: &[(rawr_resolve::project::polyglot::Token<'_>, usize)],
    bytes: &std::ops::Range<usize>,
) -> Vec<std::ops::Range<usize>> {
    use rawr_resolve::project::polyglot::Token;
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
    let tokens = rawr_resolve::project::polyglot::placed(text);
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
    for item in rawr_resolve::project::polyglot::module_items(text, &tokens) {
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

/// The names of the items of a crate module, whose text is `text`, that
/// its program module declares once an instance includes them, when it
/// runs from source: each struct, enum, union, alias or function the
/// module writes as an item that runs from source, generic or a private
/// type only from-source code holds ([`generic_items`]). A type a macro
/// declares, as `bitflags!`'s `Modifiers`, is no such item.
pub(crate) fn from_source_items(text: &str) -> std::collections::BTreeSet<String> {
    let tokens = placed(text);
    let items = module_items(text, &tokens);
    let interpreted = super::private::Touches::of(&tokens, &items).interpreted();
    items
        .iter()
        .filter(|item| matches!(item.keyword, "struct" | "enum" | "union" | "type" | "fn"))
        .filter_map(|item| {
            let name = item.name?;
            (item.generic || item.keyword != "type" && interpreted.contains(name))
                .then(|| name.to_owned())
        })
        .collect()
}

/// The name of each module `text`, a crate module's file, declares.
pub(crate) fn declared_modules(text: &str) -> Vec<String> {
    let tokens = placed(text);
    module_items(text, &tokens)
        .into_iter()
        .filter(|item| item.keyword == "mod")
        .filter_map(|item| item.name.map(str::to_owned))
        .collect()
}

/// `text`, a kept module's program text, with each name blank, with its
/// comma, that a `use` binds through a child module `children` holds but
/// whose program module doesn't declare it, and a `use` that binds only
/// such names blank whole. `children` holds each child no other crate
/// names, with the names its program module declares: what an instance
/// includes of its items that run from source, or nothing when it binds
/// only its prepared items. As iced_core's root's `pub use
/// background::Background;`, whose prepared `background` imports
/// `Background` back from the root, or `keyboard`'s `pub use
/// modifiers::Modifiers;` of a type `bitflags!` declares: nothing binds
/// the name there, and the module's glob of the native module binds it, as
/// a check's round that failed at it leaves it out (D1152.4, D1156.4).
pub(crate) fn without_uses_through_undeclared(
    text: &str,
    children: &BTreeMap<String, std::collections::BTreeSet<String>>,
) -> String {
    if children.is_empty() {
        return text.to_owned();
    }
    let tokens = placed(text);
    let mut undeclared = std::collections::BTreeSet::new();
    for item in module_items(text, &tokens) {
        if item.keyword != "use" {
            continue;
        }
        // The `use`'s tree: its header stops at a group's brace.
        let mut header = tokens
            .iter()
            .filter(|(_, at)| item.bytes.contains(at))
            .map(|(token, _)| *token)
            .skip_while(|token| !matches!(token, Token::Ident("use", _)))
            .skip(1)
            .skip_while(|token| *token == Token::Punct(b':'))
            .peekable();
        // `use self::background::..` starts at the child too.
        if header
            .peek()
            .is_some_and(|token| matches!(token, Token::Ident("self", _)))
        {
            header.next();
            while header.next_if_eq(&Token::Punct(b':')).is_some() {}
        }
        let Some(Token::Ident(first, _)) = header.next() else {
            continue;
        };
        let Some(declared) = children.get(first) else {
            continue;
        };
        // The names the `use` binds: the last word of each tree.
        let mut last = None;
        for token in header {
            match token {
                Token::Ident(name, _) => last = Some(name),
                Token::Punct(b',' | b'}' | b';') => {
                    if let Some(name) = last.take()
                        && !matches!(name, "self" | "_")
                        && !declared.contains(name)
                    {
                        undeclared.insert(name.to_owned());
                    }
                }
                Token::Punct(b'{' | b'*') => last = None,
                _ => {}
            }
        }
        if let Some(name) = last
            && !matches!(name, "self" | "_")
            && !declared.contains(name)
        {
            undeclared.insert(name.to_owned());
        }
    }
    without_uses_of(text, &undeclared, Uses::Every)
}

/// Each name `text` writes as the first segment of a path outside its
/// `use` items, as `text_input` of `text_input::Status`: what a module
/// its `use`s bind is used as.
pub(crate) fn path_heads(text: &str) -> std::collections::BTreeSet<String> {
    let tokens = placed(text);
    let uses = module_items(text, &tokens)
        .into_iter()
        .filter(|item| item.keyword == "use")
        .map(|item| item.bytes)
        .collect::<Vec<_>>();
    tokens
        .windows(3)
        .enumerate()
        .filter_map(|(index, window)| {
            let [(Token::Ident(head, _), at), (Token::Punct(b':'), _), (Token::Punct(b':'), _)] =
                window
            else {
                return None;
            };
            let after_path = index > 0 && matches!(tokens[index - 1].0, Token::Punct(b':'));
            (!after_path && !uses.iter().any(|bytes| bytes.contains(at)))
                .then(|| (*head).to_owned())
        })
        .collect()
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
    without_uses_of(text, unheld, Uses::Every)
}

/// `text`, a piece of a program module, with each name a `pub use` binds
/// that `globbed` holds blank, as [`without_unheld_reexports`] blanks
/// them: an earlier source of the module re-exports each through its
/// public glob, which is the module's binding of it (#2698). A private
/// `use` stays, as `use crate::core::layout;` beside the glob's function
/// `layout`, which binds the other namespace.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn without_globbed_reexports(
    text: &str,
    globbed: &std::collections::BTreeSet<String>,
) -> String {
    without_uses_of(text, globbed, Uses::Public)
}

/// Which `use` items [`without_uses_of`] reads.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Uses {
    Every,
    /// Those declared `pub` alone.
    Public,
}

/// `text` with each name of `names` a `use` of `uses` binds blank, with
/// its comma, and a `use` that binds only such names blank whole.
fn without_uses_of(text: &str, unheld: &std::collections::BTreeSet<String>, uses: Uses) -> String {
    use rawr_resolve::project::polyglot::Token;
    if unheld.is_empty() {
        return text.to_owned();
    }
    let tokens = rawr_resolve::project::polyglot::placed(text);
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
    for item in rawr_resolve::project::polyglot::module_items(text, &tokens) {
        if item.keyword != "use" || uses == Uses::Public && !super::bound::public(&tokens, &item) {
            continue;
        }
        let names = group_names(&tokens, &item.bytes);
        if names.is_empty() {
            if bound(&item.bytes).is_some_and(|name| unheld.contains(name)) {
                blank(&mut kept, item.bytes.clone());
            }
            continue;
        }
        // A group all of whose names go goes whole, so no empty group
        // names its path.
        if names.iter().all(|name| {
            let written = &text[name.clone()];
            !written.contains(['{', '*']) && bound(name).is_some_and(|bound| unheld.contains(bound))
        }) {
            blank(&mut kept, item.bytes.clone());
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
    use rawr_resolve::project::polyglot::Token;
    let tokens = rawr_resolve::project::polyglot::placed(text);
    let items = rawr_resolve::project::polyglot::module_items(text, &tokens);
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

/// What a crate module's text asks of each of its from-source items, as
/// it decides which to keep (`generic_items`): an item of the module by
/// its name, or a member of an owner's impls by the owner's name and its
/// own, a generic method of a concrete type's inherent impl or a trait's
/// provided method. A member is asked with its owner because the running
/// build holds a member where it holds its owner (D1156.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Asked<'a> {
    Item(&'a str),
    Member { owner: &'a str, name: &'a str },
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

/// The byte ranges of `text`'s module-level items that a crate's program
/// module keeps (`crate_source`), each from its first attribute through
/// its `}` or `;`: its `use` declarations and `macro_rules!` definitions,
/// its functions, structs, enums, unions and type aliases with a type or
/// const parameter (an argument-position `impl Trait` is one), as iced's
/// `StyleFn<'a, Theme>` is one, and the impls of those types. A generic
/// type is the program's own at the program's arguments, as rustc
/// compiles it in the program's crate. Of an inherent
/// impl of a concrete type, it keeps the methods with a type or const
/// parameter, as the impl of the type's inherent trait. Its concrete types
/// and their other impls are native, which this reads only as far as
/// their bounds.
/// A generic item `reached` asks for ([`Asked`]) is kept; any other
/// stays native.
pub(crate) fn generic_items(text: &str, reached: &dyn Fn(Asked<'_>) -> bool) -> Generic {
    let tokens = placed(text);
    let items = module_items(text, &tokens);
    // A concrete private type only from-source code holds runs from
    // source with it, as a generic type does (D1143.1).
    let interpreted = super::private::Touches::of(&tokens, &items).interpreted();
    let from_source = |item: &ModuleItem<'_>| {
        item.generic
            || item.keyword != "type" && item.name.is_some_and(|name| interpreted.contains(name))
    };
    // A private function runs from its crate's source wherever a body run
    // from source reaches it, as no binding can call it (D1197.2):
    // iced_widget's `State::interact` calls the module's private
    // `rail_moved`.
    let private_fn =
        |item: &ModuleItem<'_>| item.keyword == "fn" && !super::bound::public(&tokens, item);
    let generic_types = items
        .iter()
        .filter_map(|item| match item.keyword {
            "struct" | "enum" | "union" if from_source(item) => item.name,
            _ => None,
        })
        .filter(|name| reached(Asked::Item(name)))
        .collect::<Vec<_>>();
    // The module's own generic types and aliases, as iced's `StyleFn<'a,
    // Theme>`, whose impls follow them, kept or not.
    let declared_generic = items
        .iter()
        .filter_map(|item| match item.keyword {
            "struct" | "enum" | "union" | "type" if from_source(item) => item.name,
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut generic = Generic::default();
    // How many inherent impls of each owner gave generic methods so far:
    // each is a trait of its own, as two `impl Tally` blocks are.
    let mut inherent_impls = BTreeMap::<&str, usize>::new();
    let mut statics = Vec::new();
    for item in &items {
        let header = &tokens[item.header.clone()];
        // A crate trait stays native. Its provided methods the program
        // reaches are functions over its `Self` too (`provided`).
        if item.keyword == "trait" {
            generic
                .declared
                .push_str(&super::provided::templates(text, &tokens, item, reached));
            continue;
        }
        let whole = match item.keyword {
            "use" | "macro_rules" => true,
            "fn" | "struct" | "enum" | "union" | "type" => {
                (from_source(item) || private_fn(item))
                    && item.name.is_some_and(|name| reached(Asked::Item(name)))
            }
            // A module's static that from-source code reads, or that the
            // items kept here name, is kept after them (`statics`), and so
            // is a private const, which no binding reaches: iced_widget's
            // `State::rail_page_step` reads `RAIL_PAGE_STEP_FRACTION`, a
            // const its crate's source gives (D1197.2, D1198).
            "static" => {
                statics.push(item);
                false
            }
            "const" if !super::bound::public(&tokens, item) => {
                statics.push(item);
                false
            }
            // A crate trait's generic impl for a type that is not one of
            // this module's generic types, as `impl<M> Diffed<M> for
            // Label`: the program runs it from source at its own arguments.
            // An impl whose self type names its own parameters, as
            // `impl<T> Meta for Option<T>`, is no such impl, and one for a
            // type the program reaches by no name stays native, as iced's
            // `impl Widget for Void`.
            "impl" => {
                impl_owner(header).is_some_and(|owner| {
                    generic_types.contains(&owner)
                        || item.generic
                            && is_trait_impl(header)
                            && named_owner(header)
                            && !owner_generic(text, header)
                            && !declared_generic.contains(&owner)
                            && reached(Asked::Item(owner))
                }) || callable_blanket(text, header).is_some_and(|name| reached(Asked::Item(name)))
            }
            _ => false,
        };
        if whole {
            generic.kept.push(item.bytes.clone());
            continue;
        }
        // Generic types and every impl of a generic type or with
        // parameters stay native, instantiated per program (D629). Only an
        // inherent impl of a concrete type gives its generic methods. A
        // lifetime is no parameter rustc instantiates, so `impl<'a>
        // Stack<'a>` is of a concrete type too.
        if item.keyword != "impl" || item.generic || item.header.end >= item.end {
            continue;
        }
        let Some(lifetimes) = Lifetimes::of_inherent(text, header) else {
            continue;
        };
        let body = &tokens[item.header.end + 1..item.end];
        // The owner's name: the last word of its path.
        let Some(owner) = header[lifetimes.after..]
            .iter()
            .take_while(|(token, _)| *token != Token::Punct(b'<'))
            .filter_map(|(token, _)| match token {
                Token::Ident(name, _) => Some(*name),
                _ => None,
            })
            .last()
        else {
            continue;
        };
        // A generic method `reached` doesn't ask for stays native, as
        // iced's `Tag::of<T>`, whose body makes a `TypeId`.
        let methods = module_items(text, body)
            .into_iter()
            .filter(|method| {
                method.keyword == "fn"
                    && method.generic
                    && method
                        .name
                        .is_some_and(|name| reached(Asked::Member { owner, name }))
            })
            .collect::<Vec<_>>();
        if methods.is_empty() {
            continue;
        }
        // `impl Style {` is `impl __rawr_inherent__Style for Style {`, and
        // the trait declares each method's signature.
        let earlier = inherent_impls.entry(owner).or_default();
        let trait_name = super::inherent(owner, *earlier);
        *earlier += 1;
        let header_bytes = item.bytes.start..tokens[item.header.end].1 + 1;
        let owner_text = text[header[lifetimes.after].1..tokens[item.header.end].1].trim();
        let parameters = lifetimes.list();
        generic.replaced.push((
            header_bytes.clone(),
            format!("impl{parameters} {trait_name}{parameters} for {owner_text} {{"),
        ));
        generic.kept.push(header_bytes);
        let mut signatures = String::new();
        for method in &methods {
            // A trait's function takes no visibility.
            let visibility = body.iter().find_map(|(token, at)| match token {
                Token::Ident("pub", _) if method.bytes.contains(at) => Some(*at),
                _ => None,
            });
            let signature_end = body[method.header.end].1;
            let signature = match visibility {
                Some(at) => {
                    let end = restricted_end(text, at);
                    generic.replaced.push((at..end, " ".repeat(end - at)));
                    format!(
                        "{}{}",
                        &text[method.bytes.start..at],
                        &text[end..signature_end]
                    )
                }
                None => text[method.bytes.start..signature_end].to_owned(),
            };
            signatures.push_str("    ");
            signatures.push_str(signature.trim());
            signatures.push_str(";\n");
            generic.kept.push(method.bytes.clone());
        }
        generic
            .kept
            .push(tokens[item.end].1..tokens[item.end].1 + 1);
        generic.declared.push_str(&format!(
            "\npub trait {trait_name}{parameters} {{\n{signatures}}}\n"
        ));
    }
    // A module's static that an item kept here names, as iced_widget's
    // `combo_box::State::new` names `VERSION`, is the module's to declare
    // with it: the item's reads of it bind to the crate's one instance
    // (D1198.3). One whose type is a type of the module kept nowhere here,
    // as the tinted fixture's `SHADED: Counter`, stays out with it (#2802).
    let unkept_type = |item: &ModuleItem<'_>| {
        tokens.iter().any(|(token, at)| {
            let Token::Ident(word, _) = token else {
                return false;
            };
            item.bytes.contains(at)
                && items.iter().any(|declared| {
                    matches!(declared.keyword, "struct" | "enum" | "union" | "type")
                        && declared.name == Some(*word)
                        && !generic
                            .kept
                            .iter()
                            .any(|kept| kept.contains(&declared.bytes.start))
                })
        })
    };
    // A kept static or const may name another, so each round keeps what
    // the items kept so far name, and the rounds stop at one that keeps
    // nothing new.
    let mut statics = statics
        .into_iter()
        .filter(|item| !unkept_type(item))
        .collect::<Vec<_>>();
    loop {
        let (named, rest) = statics.into_iter().partition::<Vec<_>, _>(|item| {
            item.name.is_some_and(|name| {
                reached(Asked::Item(name))
                    || tokens.iter().any(|(token, at)| {
                        matches!(token, Token::Ident(word, _) if *word == name)
                            && !item.bytes.contains(at)
                            && generic.kept.iter().any(|kept| kept.contains(at))
                    })
            })
        });
        statics = rest;
        if named.is_empty() {
            break;
        }
        generic
            .kept
            .extend(named.into_iter().map(|item| item.bytes.clone()));
    }
    generic
}

/// The name of the type an impl whose header is `header` is for: the last
/// word of the path after its `for`, or of its own path, before its
/// arguments.
/// Whether a trait impl's header is for a type a path names, as
/// `impl<M> Diffed<M> for Label`, rather than a reference, slice, tuple or
/// primitive, as iced's `impl<..> Widget<..> for &str`: the program runs
/// only the first kind from source, as members of a crate type.
fn named_owner(header: &[(Token<'_>, usize)]) -> bool {
    let mut depth = 0_usize;
    let after = header.iter().enumerate().find_map(|(index, (token, _))| {
        match token {
            Token::Punct(b'<') => depth += 1,
            Token::Punct(b'>') if index > 0 && header[index - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'>') => depth = depth.saturating_sub(1),
            Token::Ident("for", _) if depth == 0 => return header.get(index + 1),
            _ => {}
        }
        None
    });
    matches!(after, Some((Token::Ident(name, _), _))
        if !matches!(*name, "dyn" | "impl" | "fn") && !is_primitive(name))
}

/// Whether a trait impl's self type names one of the impl's own type
/// parameters, as `impl<T> Meta for Option<T>` does, in `text`. A
/// lifetime, as `Text<'a, Theme>`'s, is no type parameter.
fn owner_generic(text: &str, header: &[(Token<'_>, usize)]) -> bool {
    let lifetime = |at: usize| {
        at.checked_sub(1)
            .is_some_and(|before| text.as_bytes()[before] == b'\'')
    };
    let Some((Token::Punct(b'<'), _)) = header.first() else {
        return false;
    };
    let mut depth = 0_usize;
    let mut parameters = Vec::new();
    let mut start = true;
    let mut close = header.len();
    for (index, (token, _)) in header.iter().enumerate() {
        match token {
            Token::Punct(b'<' | b'(' | b'[') => depth += 1,
            Token::Punct(b'>') if index > 0 && header[index - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'>' | b')' | b']') => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    close = index;
                    break;
                }
            }
            Token::Punct(b',') if depth == 1 => start = true,
            Token::Ident(name, _) if depth == 1 && start => {
                if *name != "const" {
                    if !lifetime(header[index].1) {
                        parameters.push(*name);
                    }
                    start = false;
                }
            }
            _ => start = false,
        }
    }
    let mut depth = 0_usize;
    let after = header[close..]
        .iter()
        .enumerate()
        .position(|(offset, (token, _))| {
            let index = close + offset;
            match token {
                Token::Punct(b'<') => depth += 1,
                Token::Punct(b'>') if index > 0 && header[index - 1].0 == Token::Punct(b'-') => {}
                Token::Punct(b'>') => depth = depth.saturating_sub(1),
                Token::Ident("for", _) => return depth == 0,
                _ => {}
            }
            false
        });
    let Some(after) = after else {
        return false;
    };
    header[close + after + 1..]
        .iter()
        .take_while(|(token, _)| !matches!(token, Token::Ident("where", _)))
        .any(|(token, at)| {
            matches!(token, Token::Ident(name, _) if parameters.contains(name) && !lifetime(*at))
        })
}

/// The trait a blanket impl for every callable of a signature implements,
/// as `impl<'a, T, S, W> ViewFn<'a, S> for T where T: Fn(&'a S) -> W`:
/// its Self is one of its own parameters, bounded by `Fn`, `FnMut` or
/// `FnOnce`. A program's function or closure is its own type, so rustc
/// compiles the impl in the program's crate at it, and the program runs
/// it from source once the trait is reached (`Reach::included`).
fn callable_blanket<'t>(text: &str, header: &[(Token<'t>, usize)]) -> Option<&'t str> {
    let (Token::Punct(b'<'), _) = header.first()? else {
        return None;
    };
    // The top-level `for`, past the impl's parameters.
    let mut depth = 0_usize;
    let mut for_at = None;
    for (index, (token, _)) in header.iter().enumerate() {
        match token {
            Token::Punct(b'<' | b'(' | b'[') => depth += 1,
            Token::Punct(b'>') if index > 0 && header[index - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'>' | b')' | b']') => depth = depth.saturating_sub(1),
            Token::Ident("for", _) if depth == 0 => {
                for_at = Some(index);
                break;
            }
            _ => {}
        }
    }
    let for_at = for_at?;
    let Some((Token::Ident(self_name, _), _)) = header.get(for_at + 1) else {
        return None;
    };
    // Self is a bare parameter: `for T` then the header's end or `where`.
    if !matches!(
        header.get(for_at + 2),
        None | Some((Token::Ident("where", _), _))
    ) || !owner_generic(text, header)
    {
        return None;
    }
    let callable = header.windows(3).any(|window| {
        matches!(window, [(Token::Ident(name, _), _), (Token::Punct(b':'), _), (Token::Ident(bound, _), _)]
            if name == self_name && matches!(*bound, "Fn" | "FnMut" | "FnOnce"))
    });
    if !callable {
        return None;
    }
    // The trait's name: the last word of its path before its arguments.
    let mut depth = 0_usize;
    let mut name = None;
    for (index, (token, _)) in header[..for_at].iter().enumerate() {
        match token {
            Token::Punct(b'<') => depth += 1,
            Token::Punct(b'>') if index > 0 && header[index - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'>') => depth = depth.saturating_sub(1),
            Token::Ident(word, _) if depth == 0 => name = Some(*word),
            _ => {}
        }
    }
    name
}

/// Whether `name` is one of Rust's primitive types.
fn is_primitive(name: &str) -> bool {
    matches!(
        name,
        "bool"
            | "char"
            | "str"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "u8"
            | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "f32"
            | "f64"
    )
}

/// Whether an impl's header is a trait's impl: a `for` outside its
/// parameters, as `impl<M> Diffed<M> for Label`.
fn is_trait_impl(header: &[(Token<'_>, usize)]) -> bool {
    let mut depth = 0_usize;
    header.iter().enumerate().any(|(index, (token, _))| {
        match token {
            Token::Punct(b'<') => depth += 1,
            Token::Punct(b'>') if index > 0 && header[index - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'>') => depth = depth.saturating_sub(1),
            Token::Ident("for", _) => return depth == 0,
            _ => {}
        }
        false
    })
}

pub(crate) fn impl_owner<'t>(header: &[(Token<'t>, usize)]) -> Option<&'t str> {
    let mut depth = 0_usize;
    let mut start = 0;
    for (index, (token, _)) in header.iter().enumerate() {
        match token {
            Token::Punct(b'<') => depth += 1,
            Token::Punct(b'>') if index > 0 && header[index - 1].0 == Token::Punct(b'-') => {}
            Token::Punct(b'>') => depth = depth.saturating_sub(1),
            Token::Ident("for", _) if depth == 0 => start = index + 1,
            _ => {}
        }
    }
    // Past an impl's own parameters, `impl<S> Framed<S>`.
    let rest = &header[start..];
    let rest = match rest.first() {
        Some((Token::Punct(b'<'), _)) if start == 0 => {
            let mut depth = 0_usize;
            let close = (0..rest.len()).find(|&index| {
                match rest[index].0 {
                    Token::Punct(b'<') => depth += 1,
                    Token::Punct(b'>') if index > 0 && rest[index - 1].0 == Token::Punct(b'-') => {}
                    Token::Punct(b'>') => depth = depth.saturating_sub(1),
                    _ => {}
                }
                depth == 0
            })?;
            &rest[close + 1..]
        }
        _ => rest,
    };
    rest.iter()
        .take_while(|(token, _)| {
            !matches!(token, Token::Punct(b'<' | b'{') | Token::Ident("where", _))
        })
        .filter_map(|(token, _)| match token {
            Token::Ident(name, _) => Some(*name),
            _ => None,
        })
        .last()
}

/// What a crate's program module keeps of a crate module's text
/// ([`generic_items`]).
#[derive(Default)]
pub(crate) struct Generic {
    /// The byte ranges kept at their places.
    pub(crate) kept: Vec<std::ops::Range<usize>>,
    /// Kept ranges written otherwise: the header of an inherent impl of a
    /// concrete type, and its methods' visibilities.
    pub(crate) replaced: Vec<(std::ops::Range<usize>, String)>,
    /// The traits that hold inherent methods of the crate's concrete
    /// types, declared after the module's text.
    pub(crate) declared: String,
}

/// Where the visibility `pub` or `pub(..)` at `at` of `text` ends.
fn restricted_end(text: &str, at: usize) -> usize {
    let after = at + 3;
    let rest = &text[after..];
    let trimmed = rest.trim_start();
    if trimmed.starts_with('(')
        && let Some(close) = trimmed.find(')')
    {
        return after + (rest.len() - trimmed.len()) + close + 1;
    }
    after
}

/// The lifetimes an inherent impl declares, as `impl<'a> Stack<'a>`
/// declares `'a`, and where its header goes on past them.
pub(super) struct Lifetimes<'t> {
    /// Each lifetime's name, past its `'`.
    pub(super) names: Vec<&'t str>,
    /// The index of the header's first token past the impl's own list.
    pub(super) after: usize,
}

impl<'t> Lifetimes<'t> {
    /// Those of the inherent impl whose header in `text` is `header`:
    /// rustc instantiates no lifetime, so the impl is of a concrete type.
    /// `None` for a trait's impl, or a header that names a type between
    /// angle brackets, a type parameter's or an argument's, as `impl<T>
    /// Wrapper<T>` and `impl Wrapper<u8>` do.
    fn of_inherent(text: &str, header: &[(Token<'t>, usize)]) -> Option<Self> {
        let lifetime = |at: usize| {
            at.checked_sub(1)
                .is_some_and(|before| text.as_bytes()[before] == b'\'')
        };
        let mut depth = 0_usize;
        for (token, at) in header {
            match token {
                Token::Ident("for", _) => return None,
                Token::Punct(b'<') => depth += 1,
                Token::Punct(b'>') => depth = depth.saturating_sub(1),
                Token::Ident(..) if depth > 0 && !lifetime(*at) => return None,
                _ => {}
            }
        }
        let after = match header.first() {
            Some((Token::Punct(b'<'), _)) => {
                header
                    .iter()
                    .position(|(token, _)| *token == Token::Punct(b'>'))?
                    + 1
            }
            _ => 0,
        };
        let mut names = Vec::new();
        for (token, at) in &header[..after] {
            if let Token::Ident(name, _) = token
                && lifetime(*at)
                && !names.contains(name)
            {
                names.push(*name);
            }
        }
        Some(Self { names, after })
    }

    /// The list as a trait's parameters and its arguments both write it,
    /// `<'a, 'b>`, or nothing for none.
    fn list(&self) -> String {
        if self.names.is_empty() {
            return String::new();
        }
        let names = self
            .names
            .iter()
            .map(|name| format!("'{name}"))
            .collect::<Vec<_>>();
        format!("<{}>", names.join(", "))
    }
}

#[cfg(test)]
mod tests {
    /// A method that only returns `impl Trait`, in an impl with only a
    /// lifetime, is concrete, as rustc compiles it once in its crate. An
    /// argument-position `impl Trait` makes one generic, also inside an
    /// `impl Fn(u8) -> u8` it takes.
    #[test]
    fn a_blanket_impl_for_every_callable_is_kept_with_its_trait() {
        let text = "pub trait View<S> { fn view(&self, s: &S) -> i64; }\n\
                    impl<'a, T, S> View<S> for T where T: Fn(&S) -> i64 {\n    \
                    fn view(&self, s: &S) -> i64 { self(s) }\n}\n\
                    impl<T: Clone> Meta for T { fn meta(&self) {} }\n";
        let kept = |reached: &dyn Fn(super::Asked<'_>) -> bool| {
            super::generic_items(text, reached)
                .kept
                .iter()
                .map(|range| text[range.clone()].lines().next().unwrap_or("").to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            kept(&|asked| asked == super::Asked::Item("View")),
            ["impl<'a, T, S> View<S> for T where T: Fn(&S) -> i64 {"]
        );
        assert!(kept(&|asked| asked == super::Asked::Item("Meta")).is_empty());
        assert!(kept(&|_| false).is_empty());
    }

    /// A kept module's `use` of a name its child's program module doesn't
    /// declare is blank, its line kept, as iced_core's root's `pub use
    /// background::Background;` on a save's first opening of the root, and
    /// so is that name of a group; the group's other names, a `use`
    /// through a child the map doesn't hold, and every other `use` stay.
    #[test]
    fn a_use_of_a_name_a_child_doesnt_declare_is_blank() {
        let text = "mod background;\nmod angle;\npub mod border;\n\
                    pub use background::Background;\npub use self::angle::{Degrees, Radians};\n\
                    pub use border::Border;\nuse crate::color::Color;\n";
        let children = [
            ("background".to_owned(), Default::default()),
            (
                "angle".to_owned(),
                ["Radians".to_owned()].into_iter().collect(),
            ),
        ]
        .into_iter()
        .collect();
        let kept = super::without_uses_through_undeclared(text, &children);
        let lines = kept.lines().collect::<Vec<_>>();
        assert_eq!(lines.len(), text.lines().count(), "{kept}");
        assert!(lines[3].trim().is_empty(), "{kept}");
        assert_eq!(
            lines[4].split_whitespace().collect::<Vec<_>>(),
            ["pub", "use", "self::angle::{", "Radians};"]
        );
        // A group whose every name goes goes whole.
        let children = [("angle".to_owned(), Default::default())]
            .into_iter()
            .collect();
        let kept = super::without_uses_through_undeclared(text, &children);
        assert!(
            kept.lines()
                .nth(4)
                .is_some_and(|line| line.trim().is_empty()),
            "{kept}"
        );
        assert_eq!(
            [lines[0], lines[1], lines[2], lines[5], lines[6]],
            [
                "mod background;",
                "mod angle;",
                "pub mod border;",
                "pub use border::Border;",
                "use crate::color::Color;",
            ]
        );
    }

    /// The items a module run from source declares are those that run
    /// from source: generic ones and private types only generic code
    /// holds, never a concrete public one or a type a macro declares.
    #[test]
    fn a_modules_from_source_items_are_its_generic_and_interpreted_ones() {
        let text = "pub struct Size<T>(T);\npub struct Plain(u8);\nstruct Hidden(u8);\n\
                    pub fn wrap<T>(value: T) -> Size<T> { Size(value) }\n\
                    fn hide<T>(_: T) -> Hidden { Hidden(0) }\n\
                    bitflags! { pub struct Modifiers: u32 { const SHIFT = 1; } }\n";
        assert_eq!(
            super::from_source_items(text)
                .into_iter()
                .collect::<Vec<_>>(),
            ["Hidden", "Size", "hide", "wrap"]
        );
    }

    /// The names a module's paths start at outside its `use`s, as
    /// `text_input` of `text_input::Status`, never a path's later segment
    /// or a `use`'s own.
    #[test]
    fn a_modules_path_heads_are_the_first_segments_outside_its_uses() {
        let text = "use crate::text_input;\nuse crate::core::widget;\n\
                    fn status() -> text_input::Status { crate::menu::Status::Active }\n";
        assert_eq!(
            super::path_heads(text).into_iter().collect::<Vec<_>>(),
            ["crate", "text_input"]
        );
    }

    /// The modules a crate module's file declares, file and inline alike.
    #[test]
    fn a_modules_declared_modules_are_its_mod_items() {
        let text =
            "pub mod text;\nmod element;\nmod id { pub struct Id; }\nuse element::Element;\n";
        assert_eq!(super::declared_modules(text), ["text", "element", "id"]);
    }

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
        // The glob rawr appends is never refused as the module's.
        let appended = format!("{text}{}use crate::m::*;\n", super::APPENDED);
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

    /// A piece leaves out a `pub use` of a name an earlier source's glob
    /// re-exports, as iced's `helpers` re-exports `component`, and keeps a
    /// private `use` of the same name, as iced's `container` imports the
    /// module `layout` beside the glob's function `layout` (#2698).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_globbed_reexport_is_blank_and_a_private_use_stays() {
        let text = "use crate::core::layout;\n\
                    pub use crate::component::component;\n";
        let globbed = ["component", "layout"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let kept = super::without_globbed_reexports(text, &globbed);
        assert_eq!(
            kept.lines()
                .map(|line| line.split_whitespace().collect::<String>())
                .collect::<Vec<_>>(),
            ["usecrate::core::layout;", ""]
        );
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

    /// A module's static that a kept item names is kept with it, at its
    /// place; one no kept item names goes, and so does one of a type of the
    /// module it leaves out (D1198.3, #2802).
    #[test]
    fn a_static_a_kept_item_names_is_kept() {
        let text = "static COUNT: AtomicU64 = AtomicU64::new(0);\n\
                    static OTHER: AtomicU64 = AtomicU64::new(0);\n\
                    pub fn tick<T>(value: T) -> u64 { COUNT.fetch_add(1, Relaxed) }\n\
                    struct Counter;\n\
                    static SHADED: Counter = Counter;\n\
                    pub fn shade<T>(value: T) { SHADED; }\n";
        let generic = super::text(
            text,
            (None::<&[&str]>, &[]),
            super::Bindings::Left,
            &[],
            &|asked| matches!(asked, super::Asked::Item("tick" | "shade")),
            &|_| false,
            &Default::default(),
        )
        .0;
        let lines = generic
            .lines()
            .take(6)
            .map(str::trim_end)
            .collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                "static COUNT: AtomicU64 = AtomicU64::new(0);",
                "",
                "pub fn tick<T>(value: T) -> u64 { COUNT.fetch_add(1, Relaxed) }",
                "",
                "",
                "pub fn shade<T>(value: T) { SHADED; }",
            ]
        );
    }

    /// A module's private function a body run from source reaches is kept,
    /// as no binding can call it, as iced_widget's `State::interact` calls
    /// the module's private `rail_moved`; a public one stays its binding's
    /// (D1197.2).
    #[test]
    fn a_reached_private_function_is_kept() {
        let text = "fn moved(at: f32) -> Option<f32> { Some(at) }\n\
                    pub fn shown(at: f32) -> f32 { at }\n\
                    pub fn step<T>(value: T, at: f32) -> Option<f32> { moved(shown(at)) }\n";
        let generic = super::text(
            text,
            (None::<&[&str]>, &[]),
            super::Bindings::Left,
            &[],
            &|asked| matches!(asked, super::Asked::Item("step" | "moved" | "shown")),
            &|_| false,
            &Default::default(),
        )
        .0;
        let lines = generic
            .lines()
            .take(3)
            .map(str::trim_end)
            .collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                "fn moved(at: f32) -> Option<f32> { Some(at) }",
                "",
                "pub fn step<T>(value: T, at: f32) -> Option<f32> { moved(shown(at)) }",
            ]
        );
    }

    /// A module's private const that a kept item names is kept with it, as
    /// is one only a kept const names, as iced_widget's
    /// `State::rail_page_step` reads `RAIL_PAGE_STEP_FRACTION`; one no kept
    /// item names goes, and so does a public one, which its binding gives
    /// (D1197.2, D1198).
    #[test]
    fn a_private_const_a_kept_item_names_is_kept() {
        let text = "const BASE: f32 = 0.5;\n\
                    const FRACTION: f32 = BASE + 0.375;\n\
                    const UNUSED: f32 = 1.0;\n\
                    pub const SHOWN: f32 = 2.0;\n\
                    pub fn step<T>(value: T, viewport: f32) -> f32 { viewport * FRACTION * SHOWN }\n";
        let generic = super::text(
            text,
            (None::<&[&str]>, &[]),
            super::Bindings::Left,
            &[],
            &|asked| matches!(asked, super::Asked::Item("step")),
            &|_| false,
            &Default::default(),
        )
        .0;
        let lines = generic
            .lines()
            .take(5)
            .map(str::trim_end)
            .collect::<Vec<_>>();
        assert_eq!(
            lines,
            [
                "const BASE: f32 = 0.5;",
                "const FRACTION: f32 = BASE + 0.375;",
                "",
                "",
                "pub fn step<T>(value: T, viewport: f32) -> f32 { viewport * FRACTION * SHOWN }",
            ]
        );
    }

    /// A module's generic function, generic type with each of its impls,
    /// generic type alias, and a static and a private function it reaches
    /// stay at their places with its imports; its concrete types, their impls, an alias with only
    /// lifetime parameters and its other concrete items go, one rawr can't
    /// parse included, the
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
            (Some(&["events", "tinted"][..]), &[]),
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
                "static SHADED: Counter = Counter { count: 0 };",
                "fn darken<'a>(tint: &'a Tint) -> &'a Tint { tint }",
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
            (Some(&["events", "tinted"][..]), &[]),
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
            (Some(&["events", "stacked"][..]), &[]),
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
            (Some(&["events", "tinted"][..]), &[]),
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
            (Some(&["events", "tinted"][..]), &[]),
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
            (Some(&["events", "tinted"][..]), &[]),
            super::Bindings::Left,
            &[],
            &|asked| asked != super::Asked::Item("Label"),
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
