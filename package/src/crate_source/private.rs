//! A crate module's concrete private types that only its from-source code
//! holds (D1143.1): each one runs from source with its makers and readers,
//! as the module's generic items do, and crosses into native generic
//! storage as the class. One that native code holds keeps its wrapper at
//! `T`, `&T` and `&mut T` (D1121.4).
//!
//! What decides it is the module's record of what touches each such type
//! ([`Touches`]), read from its text alone, so the decision is a function
//! of the crate's source (D1126): the index and the program module read
//! the same one. A type no item of the module touches but its own impls
//! and its from-source code is interpreted. A static or thread-local, a
//! field of a type native code holds, and a concrete item's signature or
//! body each keep it native. A concrete item counts whether a program
//! reaches it or not, so the record holds back more than D1143.1 does;
//! an interpreted type is a type of its own to rustc, so a native item
//! the record misses meets it as a type error at check, never as a copy.

use std::collections::{BTreeMap, BTreeSet};

use rawr_resolve::project::polyglot::{ModuleItem, Token};

/// What touches one concrete private type of a module, other than its
/// own impls and the module's from-source items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Touch<'t> {
    /// A `static`, or an item-position macro call such as
    /// `thread_local!`, that names it.
    Static(Option<&'t str>),
    /// A field of another concrete type of the module, by that type's
    /// name.
    Field(&'t str),
    /// A concrete function, constant, alias or impl that names it in its
    /// signature or its body, by its name where it has one.
    Item(Option<&'t str>),
}

/// Each concrete private type of a module, by name, with what touches it
/// ([`Touch`]): the typed record D1143.3 decides by.
#[derive(Clone, Debug, Default)]
pub(crate) struct Touches<'t> {
    types: BTreeMap<&'t str, Vec<Touch<'t>>>,
}

/// The concrete private types of a module that run from source with its
/// generic code (D1143.1), by name: those whose every touch is another
/// one's field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Interpreted<'t> {
    names: BTreeSet<&'t str>,
}

impl<'t> Touches<'t> {
    /// The record of the module whose text's tokens are `tokens` and whose
    /// items are `items`. A candidate is a struct or enum no other crate
    /// names, as rustc means private (D1197.2): no visibility, or one
    /// restricted to its crate, and no parameter and no lifetime.
    pub(crate) fn of(tokens: &[(Token<'t>, usize)], items: &[ModuleItem<'t>]) -> Self {
        let mut types = items
            .iter()
            .filter(|item| matches!(item.keyword, "struct" | "enum") && !item.generic)
            .filter(|item| {
                !tokens[item.header.clone()]
                    .iter()
                    .any(|(token, _)| *token == Token::Punct(b'<'))
            })
            .filter(|item| !nameable_outside(tokens, item))
            .filter_map(|item| Some((item.name?, Vec::new())))
            .collect::<BTreeMap<_, _>>();
        // A word that names no type: a variant an enum declares, as
        // iced_widget's `Source::Content` beside its private `Content`,
        // or a member of a type's path, as `Source::Content` written.
        let unnamed = not_types(tokens, items);
        let names = |range: std::ops::Range<usize>| {
            range
                .filter(|index| !unnamed.contains(index))
                .filter_map(|index| match tokens[index].0 {
                    Token::Ident(name, _) => Some(name),
                    _ => None,
                })
                .collect::<BTreeSet<_>>()
        };
        let mut covered = Vec::with_capacity(items.len());
        for item in items {
            let start = tokens.partition_point(|(_, at)| *at < item.bytes.start);
            covered.push(start..item.end + 1);
            let touch = match item.keyword {
                "static" => Touch::Static(item.name),
                "struct" | "enum" | "union" if !item.generic => match item.name {
                    Some(name) => Touch::Field(name),
                    None => continue,
                },
                "fn" | "const" | "type" if !item.generic => Touch::Item(item.name),
                // An impl of a type of its own runs with that type; any
                // other concrete impl is native.
                "impl" if !item.generic => {
                    let owner = impl_owner(&tokens[item.header.clone()]);
                    if owner.is_some_and(|owner| types.contains_key(owner)) {
                        continue;
                    }
                    Touch::Item(owner)
                }
                _ => continue,
            };
            for name in names(start..item.end + 1) {
                if Some(name) == item.name {
                    continue;
                }
                if let Some(touches) = types.get_mut(name) {
                    touches.push(touch.clone());
                }
            }
        }
        // Tokens no item covers: an item-position macro call, as
        // `thread_local!`, which holds what it names in a static.
        let mut at = 0;
        let mut gaps = Vec::new();
        for range in &covered {
            if range.start > at {
                gaps.push(at..range.start);
            }
            at = at.max(range.end);
        }
        gaps.push(at..tokens.len());
        for gap in gaps {
            for name in names(gap) {
                if let Some(touches) = types.get_mut(name) {
                    touches.push(Touch::Static(None));
                }
            }
        }
        Self { types }
    }

    /// What touches the type `name`, when it is a candidate.
    pub(crate) fn of_type(&self, name: &str) -> Option<&[Touch<'t>]> {
        self.types.get(name).map(Vec::as_slice)
    }

    /// The verdict: each candidate whose touches are only fields of
    /// candidates that are interpreted too, which hold it as theirs.
    pub(crate) fn interpreted(&self) -> Interpreted<'t> {
        let mut names = self.types.keys().copied().collect::<BTreeSet<_>>();
        loop {
            let held = names
                .iter()
                .copied()
                .filter(|name| {
                    self.types[name].iter().any(|touch| match touch {
                        Touch::Field(owner) => !names.contains(owner),
                        Touch::Static(_) | Touch::Item(_) => true,
                    })
                })
                .collect::<Vec<_>>();
            if held.is_empty() {
                return Interpreted { names };
            }
            for name in held {
                names.remove(name);
            }
        }
    }
}

impl Interpreted<'_> {
    /// Whether the type `name` runs from source.
    pub(crate) fn contains(&self, name: &str) -> bool {
        self.names.contains(name)
    }
}

/// A from-source item's use of a private type native code holds
/// (D1121.4): the first
/// [`Refusal::each`] finds of an item, which the check refuses with its
/// reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Refusal {
    /// The from-source item that uses it.
    pub(crate) item: String,
    /// The private type.
    pub(crate) ty: String,
    /// What native code holds it by ([`Touch`]).
    pub(crate) holder: String,
    /// Where the use is in the module's text, in bytes.
    pub(crate) at: usize,
}

impl Refusal {
    /// Each item `kept` keeps from source that uses, in the module whose
    /// text's tokens are `tokens` and whose items are `items`, a private
    /// type native code holds, inside a generic argument or at the head of
    /// a path other than a variant's, with its first such use, in the
    /// order of the items: its wrapper crosses at `T`, `&T` and `&mut T`
    /// alone (D1143.1), and its structural surface builds and matches its
    /// variants (D1130.3).
    pub(crate) fn each(
        tokens: &[(Token<'_>, usize)],
        items: &[ModuleItem<'_>],
        kept: &dyn Fn(&str) -> bool,
    ) -> Vec<Self> {
        let mut refused = Vec::new();
        let touches = Touches::of(tokens, items);
        let interpreted = touches.interpreted();
        let held = |name: &str| {
            let touches = touches.of_type(name)?;
            if interpreted.contains(name) {
                return None;
            }
            touches.iter().find_map(|touch| match touch {
                Touch::Field(owner) if interpreted.contains(owner) => None,
                Touch::Field(owner) => Some(format!("the field of `{owner}`")),
                Touch::Static(Some(name)) => Some(format!("the static `{name}`")),
                Touch::Static(None) => Some("a static a macro declares".to_owned()),
                Touch::Item(Some(name)) => Some(format!("`{name}`")),
                Touch::Item(None) => Some("an impl".to_owned()),
            })
        };
        let variants = variants(tokens, items);
        'items: for item in items {
            let Some(name) = item.name else { continue };
            if !matches!(item.keyword, "fn" | "struct" | "enum") || !item.generic || !kept(name) {
                continue;
            }
            let start = tokens.partition_point(|(_, at)| *at < item.bytes.start);
            let mut depth = 0_usize;
            for (index, (token, at)) in tokens[start..=item.end].iter().enumerate() {
                let index = start + index;
                match token {
                    Token::Punct(b'<') => depth += 1,
                    Token::Punct(b'>')
                        if index > 0
                            && !matches!(tokens[index - 1].0, Token::Punct(b'-' | b'=')) =>
                    {
                        depth = depth.saturating_sub(1);
                    }
                    Token::Ident(ty, _) => {
                        let path_head =
                            matches!(tokens.get(index + 1), Some((Token::Punct(b':'), _)))
                                && matches!(tokens.get(index + 2), Some((Token::Punct(b':'), _)));
                        if depth == 0 && !path_head {
                            continue;
                        }
                        // A variant's path, which the enum's structural
                        // surface builds and matches (D1130.3).
                        if depth == 0
                            && let Some((Token::Ident(variant, _), _)) = tokens.get(index + 3)
                            && variants.contains(&(*ty, *variant))
                        {
                            continue;
                        }
                        if let Some(holder) = held(ty) {
                            refused.push(Self {
                                item: name.to_owned(),
                                ty: (*ty).to_owned(),
                                holder,
                                at: *at,
                            });
                            continue 'items;
                        }
                    }
                    _ => {}
                }
            }
        }
        refused
    }
}

/// Each variant of each concrete enum among `items`, with its enum's name.
fn variants<'t>(
    tokens: &[(Token<'t>, usize)],
    items: &[ModuleItem<'t>],
) -> BTreeSet<(&'t str, &'t str)> {
    let mut variants = BTreeSet::new();
    for item in items {
        let Some(name) = item.name else { continue };
        if item.keyword != "enum" || item.generic || item.header.end >= item.end {
            continue;
        }
        // A variant's name is the first word of each entry of the body,
        // past its attributes.
        let mut depth = 0_usize;
        let mut expecting = false;
        for (token, _) in &tokens[item.header.end..=item.end] {
            match token {
                Token::Punct(b'{' | b'(' | b'[' | b'<') => {
                    depth += 1;
                    expecting |= depth == 1;
                }
                Token::Punct(b'}' | b')' | b']' | b'>') => depth = depth.saturating_sub(1),
                Token::Punct(b',') if depth == 1 => expecting = true,
                Token::Ident(variant, _) if depth == 1 && expecting => {
                    variants.insert((name, *variant));
                    expecting = false;
                }
                _ => {}
            }
        }
    }
    variants
}

/// The index in `tokens` of each word among `items` that names no type:
/// each variant name an enum declares, the first word of each entry of
/// its body past its attributes, and each word after a path's segment
/// that starts upper case, a type's member or variant (`Source::Content`).
fn not_types(tokens: &[(Token<'_>, usize)], items: &[ModuleItem<'_>]) -> BTreeSet<usize> {
    let mut unnamed = BTreeSet::new();
    for item in items {
        if item.keyword != "enum" || item.header.end >= item.end {
            continue;
        }
        let mut depth = 0_usize;
        let mut expecting = false;
        for (index, (token, _)) in tokens
            .iter()
            .enumerate()
            .take(item.end + 1)
            .skip(item.header.end)
        {
            match token {
                Token::Punct(b'{' | b'(' | b'[' | b'<') => {
                    depth += 1;
                    expecting |= depth == 1;
                }
                Token::Punct(b'}' | b')' | b']' | b'>') => depth = depth.saturating_sub(1),
                Token::Punct(b',') if depth == 1 => expecting = true,
                Token::Ident(_, _) if depth == 1 && expecting => {
                    unnamed.insert(index);
                    expecting = false;
                }
                _ => {}
            }
        }
    }
    for (index, window) in tokens.windows(4).enumerate() {
        if let [(Token::Ident(owner, _), _), (Token::Punct(b':'), _), (Token::Punct(b':'), _), (Token::Ident(_, _), _)] =
            window
            && owner.starts_with(|first: char| first.is_ascii_uppercase())
        {
            unnamed.insert(index + 3);
        }
    }
    unnamed
}

/// Whether `item` is written `pub` with no restriction, so another crate
/// may name it. `pub(crate)`, `pub(super)`, `pub(self)` and `pub(in ..)`
/// keep it inside its crate, which is what makes a type private to rustc
/// and so a candidate (D1143.1, D1197.2), as iced_widget's `pub(super)
/// enum Axis` of `scrollable`.
fn nameable_outside(tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> bool {
    let start = tokens.partition_point(|(_, at)| *at < item.bytes.start);
    let written = &tokens[start..item.header.start];
    let mut depth = 0_usize;
    for (index, (token, _)) in written.iter().enumerate() {
        match token {
            Token::Punct(b'[') => depth += 1,
            Token::Punct(b']') => depth = depth.saturating_sub(1),
            Token::Ident("pub", _) if depth == 0 => {
                return !matches!(written.get(index + 1), Some((Token::Punct(b'('), _)));
            }
            _ => {}
        }
    }
    false
}

/// The type an impl whose header is `header` is for: the last word of
/// the path after its `for`, else of its own path, before its arguments.
fn impl_owner<'t>(header: &[(Token<'t>, usize)]) -> Option<&'t str> {
    let after = header
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident("for", _)))
        .map_or(header, |at| &header[at + 1..]);
    after
        .iter()
        .take_while(|(token, _)| *token != Token::Punct(b'<'))
        .filter_map(|(token, _)| match token {
            Token::Ident(name, _) => Some(*name),
            _ => None,
        })
        .last()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawr_resolve::project::polyglot;

    fn verdict(text: &str) -> (Vec<String>, Vec<(String, String)>) {
        let tokens = polyglot::placed(text);
        let items = polyglot::module_items(text, &tokens);
        let touches = Touches::of(&tokens, &items);
        let interpreted = touches.interpreted();
        let held = touches
            .types
            .iter()
            .flat_map(|(name, touches)| {
                touches
                    .iter()
                    .map(move |touch| (name.to_string(), format!("{touch:?}")))
            })
            .collect();
        (
            interpreted
                .names
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            held,
        )
    }

    /// iced_winit's `Control`, which only generic code builds and reads,
    /// runs from source; one a static, a native type's field or a
    /// concrete function holds stays native, as do a `pub` one and one
    /// with a lifetime. A `pub(crate)` or `pub(super)` one is private to
    /// rustc, so it is a candidate as a plain private one is (D1197.2), as
    /// iced_widget's `pub(super) enum Axis`.
    #[test]
    fn a_private_type_only_generic_code_touches_is_interpreted() {
        let (interpreted, held) = verdict(
            "#[derive(Debug)]\n\
             enum Control { Exit, Flow(Flow) }\n\
             struct Kept { control: Control }\n\
             impl Control { fn exit() -> Self { Control::Exit } }\n\
             fn run<P>(sender: Sender<Control>) { sender.send(Control::exit()); }\n\
             enum Latch { Up }\n\
             pub struct Latched { latch: Latch }\n\
             enum Stored { One }\n\
             static STORED: Mutex<Option<Stored>> = Mutex::new(None);\n\
             enum Local { One }\n\
             thread_local! { static LOCAL: Local = Local::One; }\n\
             enum Made { One }\n\
             fn make() { let _ = Made::One; }\n\
             pub(crate) enum Shared { One }\n\
             pub(super) enum Axis { X, Y }\n\
             pub(in crate::widget) struct Within(u8);\n\
             pub enum Open { One }\n\
             struct Borrowed<'a> { text: &'a str }\n",
        );
        assert_eq!(interpreted, ["Axis", "Control", "Kept", "Shared", "Within"]);
        assert!(held.contains(&("Latch".into(), "Field(\"Latched\")".into())));
        assert!(held.contains(&("Stored".into(), "Static(Some(\"STORED\"))".into())));
        assert!(held.contains(&("Local".into(), "Static(None)".into())));
        assert!(held.contains(&("Made".into(), "Item(Some(\"make\"))".into())));
    }

    /// A variant that shares a private type's name, declared or written
    /// in a path, is no touch of the type, as iced_widget's public
    /// `Source::Content` beside its private `Content`, which only generic
    /// code holds (#2698).
    #[test]
    fn a_variant_named_as_a_private_type_is_no_touch_of_it() {
        let (interpreted, held) = verdict(
            "struct Content { cursor: u8 }\n\
             struct Interact { content: Option<Content> }\n\
             pub enum Source { Action, Content, Resize(Content) }\n\
             fn source() -> Source { Source::Content }\n\
             fn update<P>(interact: Interact) {}\n",
        );
        assert_eq!(interpreted, ["Interact"]);
        assert_eq!(
            held,
            [
                ("Content".to_owned(), "Field(\"Interact\")".to_owned()),
                ("Content".to_owned(), "Field(\"Source\")".to_owned()),
            ]
        );
        let (interpreted, _) = verdict(
            "struct Content { cursor: u8 }\n\
             struct Interact { content: Option<Content> }\n\
             pub enum Source { Action, Content, Resize }\n\
             fn source() -> Source { Source::Content }\n\
             fn update<P>(interact: Interact) {}\n",
        );
        assert_eq!(interpreted, ["Content", "Interact"]);
    }

    /// A type held by another candidate's field is interpreted with it,
    /// and held by native code with it when that one is.
    #[test]
    fn a_field_of_a_held_private_type_is_held_too() {
        let (interpreted, _) = verdict(
            "enum Inner { One }\n\
             struct Outer { inner: Inner }\n\
             fn native(outer: Outer) {}\n",
        );
        assert!(interpreted.is_empty());
    }

    /// A generic function's channel of a private type a native type's
    /// field holds is refused, naming the field; one of a type only
    /// generic code holds isn't.
    #[test]
    fn a_held_private_type_in_a_generic_argument_is_refused() {
        let text = "enum Latch { Up }\n\
                    pub struct Latched { latch: Latch }\n\
                    enum Steer { Stop }\n\
                    fn send<P>(sender: &mut Sender<Steer>) -> Steer { Steer::Stop }\n\
                    fn latch<P>(latched: Latched) -> i64 {\n\
                        let (sender, receiver) = unbounded::<Latch>();\n\
                        0\n\
                    }\n";
        let tokens = polyglot::placed(text);
        let items = polyglot::module_items(text, &tokens);
        let refusal = Refusal::each(&tokens, &items, &|_| true).remove(0);
        assert_eq!(refusal.item, "latch");
        assert_eq!(refusal.ty, "Latch");
        assert_eq!(refusal.holder, "the field of `Latched`");
        assert_eq!(&text[refusal.at..refusal.at + 7], "Latch>(");
        assert_eq!(Refusal::each(&tokens, &items, &|name| name != "latch"), []);
    }

    /// A generic function's variant of a private enum a native type's
    /// field holds, built and matched, isn't refused, since the enum's
    /// structural surface builds and reads it (D1130.3); another path of
    /// it still is.
    #[test]
    fn a_held_private_enums_variant_path_is_not_refused() {
        let text = "enum Internal { #[default] Idle, Manual(Flag) }
                    pub struct Handle { internal: Internal }
                    fn abortable<T>(flag: Flag) -> Handle {
                        let internal = Internal::Manual(flag);
                        match &internal { Internal::Idle => {}, _ => {} }
                        Handle { internal }
                    }
                    fn made<T>() -> Handle { Handle { internal: Internal::made() } }
";
        let tokens = polyglot::placed(text);
        let items = polyglot::module_items(text, &tokens);
        let refusal = Refusal::each(&tokens, &items, &|_| true).remove(0);
        assert_eq!(refusal.item, "made");
        assert_eq!(&text[refusal.at..refusal.at + 14], "Internal::made");
    }
}
