//! The places of each struct's fields, written in its module's generated
//! child (D1193.2): for each field, public or private, its offset and its
//! shared projection, generic over the struct's parameters, so layout and
//! privacy stay rustc's (D1130.3, D1163.1).
//!
//! - `__rawr_offset__S__f`, a `const fn() -> usize` that gives
//!   `offset_of!(S, f)`. It names neither the struct's lifetimes, which
//!   are `'_` in it, nor the field's type, so it is erased: a caller names
//!   only the struct's type and const arguments.
//! - `__rawr_place__S__f`, `fn(&S) -> &F`, the field's place, `&this.f`,
//!   whose lifetimes are all late, so a caller names only the type and
//!   const arguments too.
//!
//! Together they are the pair a field token is minted from: the offset
//! places the field in a parent's frame, and the projection proves the
//! field's type. The child never names rawr, so the token itself is minted
//! where rawr is a dependency.
//!
//! A field whose type is written unsized (`[u8]`, `str`, `dyn Trait`) has
//! no offset, which `offset_of!` can't give, and the last field, which a
//! parameter, an alias or another struct's tail may leave unsized, has one
//! only where it is sized. A field of a packed struct
//! has no projection, as rustc refuses `&this.f` there (E0793), and is read
//! by copy from its offset (D1130.3).
//!
//! These are never forwarders a body's demand names (`forwarder_names`):
//! a field is a place, never an API item (D1144.2).

use std::fmt::Write as _;

use super::minted::Minted;
use super::{
    cfgs, declared_fields, deeper, dynamically_sized, named_self, packed, visibility, Generics,
    Private,
};
use crate::crate_source::bound::{raw, top_colon};
use rawr_resolve::project::polyglot::{self, ModuleItem, Token};

/// The places of the fields of each struct among the module items
/// `tokens` holds, a module's text or an inline module's body, each with
/// its struct's and its field's `cfg`s, its paths written from the
/// generated child it is in.
pub(in crate::crate_source) fn places(text: &str, tokens: &[(Token<'_>, usize)]) -> String {
    let items = polyglot::module_items(text, tokens);
    let private = Private::of(text, tokens, &items);
    let mut written = String::new();
    for item in &items {
        if let ("struct", Some(name)) = (item.keyword, item.name)
            && !raw(name)
        {
            structure(&mut written, &private, text, tokens, item, name);
        }
    }
    written
}

/// One field of a struct as its declaration writes it.
struct Declared {
    /// Its `#[cfg(..)]` attributes, each on a line of its own.
    cfgs: String,
    /// Its name as an expression writes it: `bus`, `0` or `r#type`.
    name: String,
    /// Its type as written, without comments.
    ty: String,
}

impl Declared {
    /// The field `range` of `text` declares, the `index`th of a tuple
    /// struct's with `tuple`: `None` when it can't be read.
    fn of(text: &str, range: std::ops::Range<usize>, index: usize, tuple: bool) -> Option<Self> {
        // Its attributes, the first of which the split leaves its `#` out
        // of, so a tuple field's own `[T]` is no attribute. A comment may
        // sit among them, as a doc comment after an attribute.
        let mut attributed = !tuple || text[..range.start].trim_end().ends_with('#');
        // A raw name's `r#` is no token of its own: a field that starts at
        // its name starts after it.
        let raw = text[..range.start].ends_with("r#");
        let mut declared = past_comments(text[range].trim());
        let mut cfgs = String::new();
        while let Some(rest) = declared.strip_prefix('[').filter(|_| attributed) {
            let close = attribute_end(rest)?;
            let inner = rest[..close].trim();
            if inner
                .strip_prefix("cfg")
                .is_some_and(|rest| rest.trim_start().starts_with('('))
            {
                let _ = writeln!(cfgs, "#[{inner}]");
            }
            declared = past_comments(&rest[close + 1..]);
            if let Some(rest) = declared.strip_prefix('#') {
                declared = past_comments(rest);
            } else {
                attributed = !tuple;
            }
        }
        let declared = without_comments(declared);
        if tuple {
            let (_, ty) = visibility(&declared);
            return Some(Self {
                cfgs,
                name: index.to_string(),
                ty: ty.trim().to_owned(),
            });
        }
        let colon = top_colon(&declared)?;
        let head = declared[..colon].trim();
        let name = head.split_whitespace().last()?;
        let name = if raw && head == name {
            format!("r#{name}")
        } else {
            name.to_owned()
        };
        Some(Self {
            cfgs,
            name,
            ty: declared[colon + 1..].trim().to_owned(),
        })
    }

    /// Its name as an item's name spells it: a raw name without its `r#`.
    fn spelled(&self) -> &str {
        self.name.strip_prefix("r#").unwrap_or(&self.name)
    }
}

/// `written` past the comments it starts with, and the space around them.
fn past_comments(written: &str) -> &str {
    let mut rest = written.trim_start();
    loop {
        if let Some(line) = rest.strip_prefix("//") {
            rest = line
                .split_once('\n')
                .map_or("", |(_, after)| after)
                .trim_start();
        } else if let Some(block) = rest.strip_prefix("/*") {
            rest = block
                .split_once("*/")
                .map_or("", |(_, after)| after)
                .trim_start();
        } else {
            return rest;
        }
    }
}

/// `written`, a field's name and type, without its comments: a type
/// holds no string a comment's marks could be in.
fn without_comments(written: &str) -> String {
    let mut kept = String::with_capacity(written.len());
    let mut rest = written;
    while let Some(at) = rest.find('/') {
        let after = &rest[at..];
        if after.starts_with("//") {
            kept.push_str(&rest[..at]);
            rest = after.split_once('\n').map_or("", |(_, after)| after);
            kept.push(' ');
        } else if let Some(block) = after.strip_prefix("/*") {
            kept.push_str(&rest[..at]);
            rest = block.split_once("*/").map_or("", |(_, after)| after);
            kept.push(' ');
        } else {
            kept.push_str(&rest[..=at]);
            rest = &rest[at + 1..];
        }
    }
    kept.push_str(rest);
    kept.trim().to_owned()
}

/// The byte where the attribute whose text after its `[` is `rest` closes,
/// past its nested brackets and strings.
fn attribute_end(rest: &str) -> Option<usize> {
    let mut depth = 0_usize;
    let mut quoted = false;
    let mut escaped = false;
    for (at, character) in rest.char_indices() {
        match character {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            '[' if !quoted => depth += 1,
            ']' if !quoted && depth == 0 => return Some(at),
            ']' if !quoted => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The places of the fields of the struct `item`, named `name`.
fn structure(
    written: &mut String,
    private: &Private<'_>,
    text: &str,
    tokens: &[(Token<'_>, usize)],
    item: &ModuleItem<'_>,
    name: &str,
) {
    let Some(generics) = Generics::of(text, tokens, item) else {
        return;
    };
    let Some((ranges, tuple)) = declared_fields(tokens, item) else {
        return;
    };
    let cfgs = cfgs(text, tokens, item);
    let parameters = &generics.names;
    // The child may declare a private type's wrapper under the type's own
    // name, so a type it writes names the module's by its `super::`.
    let own_type = |written: &str| qualified(private, parameters, written);
    let declared = own_type(&generics.declared());
    let clause = own_type(&generics.clause());
    // rustc infers a struct's `T: 'a` from its fields, as an offset, which
    // takes no value of it, doesn't: there each type parameter outlives
    // each lifetime, so a bound or a field type `&'a T` is well-formed
    // (E0309). A projection has them from its argument, and keeps its
    // lifetimes late.
    let outlived = {
        let written = clause.clone();
        let lifetimes = parameters
            .iter()
            .filter(|parameter| parameter.starts_with('\''))
            .collect::<Vec<_>>();
        let outlives = generics
            .declared
            .iter()
            .zip(parameters)
            .filter(|(declared, name)| !name.starts_with('\'') && !declared.starts_with("const "))
            .flat_map(|(_, name)| {
                lifetimes
                    .iter()
                    .map(move |lifetime| format!("{name}: {lifetime}"))
            })
            .collect::<Vec<_>>();
        match (written.is_empty(), outlives.is_empty()) {
            (_, true) => written,
            (true, false) => format!(" where {}", outlives.join(", ")),
            (false, false) => format!("{written}, {}", outlives.join(", ")),
        }
    };
    let own = generics.of_type(name);
    // The struct with its lifetimes `'_`, which a function over it needn't
    // name: lifetimes don't change a layout.
    let erased = if parameters.is_empty() {
        format!("super::{name}")
    } else {
        let arguments = parameters
            .iter()
            .map(|parameter| {
                if parameter.starts_with('\'') {
                    "'_"
                } else {
                    parameter
                }
            })
            .collect::<Vec<_>>();
        format!("super::{name}<{}>", arguments.join(", "))
    };
    let packed = packed(text, tokens, item);
    // The projection's borrow of the struct, named: its own lifetimes
    // leave elision none to pick.
    let borrowed = match declared.strip_prefix('<') {
        Some(rest) => format!("<'__rawr_this, {rest}"),
        None => "<'__rawr_this>".to_owned(),
    };
    // A field's `Self` is the struct, which a function outside its impl
    // names by its path.
    let typed = |field: &Declared| own_type(&named_self(&deeper(&field.ty), &own));
    // The struct's tail, the last field, which makes it unsized when it is.
    let tail = ranges.last().and_then(|range| {
        Declared::of(text, range.clone(), ranges.len() - 1, tuple).map(|field| typed(&field))
    });
    // The tokens of a packed struct's fields: none, as it has no
    // projection to mint one from. A struct whose tail is written unsized
    // has none either, as no family holds it.
    let minted = (!packed && !tail.as_deref().is_some_and(dynamically_sized)).then(|| Minted {
        name,
        declared: generics
            .declared
            .iter()
            .map(|parameter| own_type(&deeper(parameter)))
            .collect(),
        predicates: generics
            .predicates
            .map(|predicates| own_type(&deeper(predicates))),
        names: generics.names.clone(),
        cfgs: cfgs.clone(),
        own: own.clone(),
        public: super::public(tokens, item),
    });
    // Nor one whose family no bound can be written for (`expressible`).
    let types = ranges
        .iter()
        .enumerate()
        .filter_map(|(index, range)| Declared::of(text, range.clone(), index, tuple))
        .map(|field| typed(&field))
        .collect::<Vec<_>>();
    let minted = minted.filter(|minted| minted.expressible(&types));
    if let Some(minted) = &minted {
        minted.families(written, &own);
    }
    let last = ranges.len().saturating_sub(1);
    for (index, range) in ranges.into_iter().enumerate() {
        let Some(field) = Declared::of(text, range, index, tuple) else {
            return;
        };
        let ty = typed(&field);
        let field_cfgs = format!("{cfgs}{}", field.cfgs);
        let spelled = field.spelled();
        let path = &field.name;
        if !dynamically_sized(&ty) {
            // The last field may be unsized, through a parameter, an alias
            // or another struct's tail: its offset is one only where it is
            // sized. The bound's binder keeps rustc from proving it where
            // the offset is written, so one that is never sized has an
            // offset no call can make.
            let clause = if index == last {
                let clause = &outlived;
                // Its own lifetimes are the binder's, so the bound asks no
                // outlives the function doesn't declare (E0309).
                let lifetimes = parameters
                    .iter()
                    .copied()
                    .filter(|parameter| parameter.starts_with('\''))
                    .collect::<Vec<_>>();
                let bound = format!(
                    "for<'__rawr_sized> {}: ::core::marker::Sized",
                    super::minted::renamed(&ty, &lifetimes, "'__rawr_sized")
                );
                if clause.is_empty() {
                    format!(" where {bound}")
                } else {
                    format!("{clause}, {bound}")
                }
            } else {
                outlived.clone()
            };
            let _ = writeln!(
                written,
                "{field_cfgs}pub const fn {}{declared}() -> usize{clause} {{ ::core::mem::offset_of!({erased}, {path}) }}",
                crate::crate_source::offset(name, spelled),
            );
        }
        if !packed {
            let _ = writeln!(
                written,
                "{field_cfgs}pub fn {}{borrowed}(this: &'__rawr_this {own}) -> &'__rawr_this {ty}{clause} {{ &this.{path} }}",
                crate::crate_source::place(name, spelled),
            );
        }
        // A token names a sized field: an unsized one has no offset.
        if let Some(minted) = minted.as_ref().filter(|_| !dynamically_sized(&ty)) {
            minted.token(
                written,
                &own,
                (path, spelled, &ty),
                &field_cfgs,
                index == last,
            );
        }
    }
}

/// `written`, a type or bound the child writes, with each of the module's
/// concrete private types named by its `super::`: the child may hold a
/// wrapper of the same name (`Private`). A name among `parameters`, or one
/// after a `::`, a `'` or a `.`, is no such type.
fn qualified(private: &Private<'_>, parameters: &[&str], written: &str) -> String {
    let mut qualified = String::with_capacity(written.len());
    let mut rest = written;
    let mut before: Option<char> = None;
    while let Some(character) = rest.chars().next() {
        if character.is_alphabetic() || character == '_' {
            let end = rest
                .find(|character: char| !(character.is_alphanumeric() || character == '_'))
                .unwrap_or(rest.len());
            let word = &rest[..end];
            let after_path = qualified.ends_with("::");
            let lifetime = before == Some('\'');
            let raw = qualified.ends_with("r#");
            if private.types.contains_key(word)
                && !parameters.contains(&word)
                && !after_path
                && !lifetime
                && !raw
                && before != Some('.')
            {
                qualified.push_str("super::");
            }
            qualified.push_str(word);
            before = word.chars().last();
            rest = &rest[end..];
            continue;
        }
        qualified.push(character);
        before = Some(character);
        rest = &rest[character.len_utf8()..];
    }
    qualified
}

#[cfg(test)]
mod tests {
    use rawr_resolve::project::polyglot;

    fn places(text: &str) -> String {
        super::places(text, &polyglot::placed(text))
    }

    /// Every field, public and private, of a concrete, generic,
    /// lifetime-carrying or tuple struct has an offset that names neither
    /// its lifetimes nor its type, and a projection over its parameters
    /// (D1193.2).
    #[test]
    fn each_field_has_an_offset_and_a_projection() {
        let text = "pub struct Shell<'a, M: Clone = u8> where M: Copy {\n\
                    bus: &'a mut Vec<M>,\n\
                    pub count: u32,\n}\n\
                    struct Tag(pub u8, Inner);\n\
                    struct Inner { r#type: u8 }\n";
        let places = places(text);
        for expected in [
            // An offset takes no value of the struct, so its parameters'
            // outlives are its own.
            "pub const fn __rawr_offset__Shell__bus<'a, M: Clone>() -> usize where M: Copy, \
             M: 'a { ::core::mem::offset_of!(super::Shell<'_, M>, bus) }",
            "pub fn __rawr_place__Shell__bus<'__rawr_this, 'a, M: Clone>(this: &'__rawr_this \
             super::Shell<'a, M>) -> &'__rawr_this &'a mut Vec<M> where M: Copy { &this.bus }",
            "pub const fn __rawr_offset__Shell__count<'a, M: Clone>() -> usize where M: Copy, M: 'a",
            "pub fn __rawr_place__Shell__count<'__rawr_this, 'a, M: Clone>",
            "pub const fn __rawr_offset__Tag__0() -> usize { ::core::mem::offset_of!(super::Tag, 0) }",
            // The last field's offset holds only where it is sized.
            "pub const fn __rawr_offset__Tag__1() -> usize where for<'__rawr_sized> super::Inner: \
             ::core::marker::Sized { ::core::mem::offset_of!(super::Tag, 1) }",
            // A private type the child may wrap is named by its `super::`.
            "pub fn __rawr_place__Tag__1<'__rawr_this>(this: &'__rawr_this super::Tag) -> \
             &'__rawr_this super::Inner { &this.1 }",
            "pub const fn __rawr_offset__Inner__type() -> usize where for<'__rawr_sized> u8: \
             ::core::marker::Sized { ::core::mem::offset_of!(super::Inner, r#type) }",
            "{ &this.r#type }",
        ] {
            assert!(places.contains(expected), "{expected}\n{places}");
        }
    }

    /// Each sized field of a struct that isn't packed has a token minted in
    /// the child (D1194.2): a `Field` of a struct that carries no lifetime,
    /// and of one that does a `Member` of its one family, declared beside
    /// it, whose reference and `Box` fields are pointers to their
    /// referents' families (D1193.4).
    #[test]
    fn each_sized_field_has_a_token_minted_in_its_module() {
        let text = "pub struct Shell<'a, M: Clone + 'a> where M: Copy {\n\
                    bus: &'a mut Vec<M>,\n\
                    window: &'a dyn Window,\n\
                    held: Box<Inner<'a>>,\n\
                    seen: Option<&'a u8>,\n\
                    pub count: u32,\n}\n\
                    struct Tag(pub u8, Inner);\n\
                    struct Kept<'a> { bytes: &'a [u8] }\n\
                    pub struct Recv<'a, St: ?Sized> { stream: &'a mut St }\n\
                    pub struct Guard<'a, T: ?Sized> { mutex: &'a Mutex<T> }\n\
                    pub struct Pool<'p> {\n\
                    #[cfg(debug_assertions)]\n    inner: Option<&'p u8>,\n\
                    #[cfg(not(debug_assertions))]\n    inner: PhantomData<&'p u8>,\n}\n\
                    pub struct Union<'a, T, L: Iterator<Item = &'a T>> { left: L, at: &'a T }\n\
                    pub struct Overlay<'a, C: Component<'a>> { state: &'a C::State }\n\
                    pub struct Slice { len: usize, data: [u8] }\n\
                    #[repr(C, packed)]\npub struct Packed { a: u8 }\n";
        let places = places(text);
        for expected in [
            "pub struct __RawrFamily__Shell<M: ?::core::marker::Sized>\
             (::core::marker::PhantomData<fn() -> (*const M,)>);",
            // A family and a token hold only where the struct is sized,
            // which names the struct, never a type only its last field's
            // `cfg` may import.
            "impl<M: Clone + 'static> ::__rawr_field::Family for __RawrFamily__Shell<M> where \
             M: Copy, for<'__rawr_sized> super::Shell<'__rawr_sized, M>: ::core::marker::Sized \
             { type Of<'__rawr_x> = super::Shell<'__rawr_x, M>; }",
            // The field's path is no module the child names through its
            // parent: its family follows in parentheses.
            "pub const fn __rawr_token__Shell__bus<M: Clone + 'static>() -> \
             ::__rawr_field::Member<__RawrFamily__Shell<M>, \
             ::__rawr_field::Mut<::__rawr_field::Fixed<Vec<M>>>> where M: Copy, \
             for<'__rawr_sized> super::Shell<'__rawr_sized, M>: ::core::marker::Sized \
             { ::__rawr_field::member!(__RawrFamily__Shell<M>, bus: \
             (::__rawr_field::Mut<::__rawr_field::Fixed<Vec<M>>>), \"Shell.bus\") }",
            // A reference to an unsized referent, or a field no pointer
            // family gives, takes a family of its own, no more visible
            // than the struct's module, as its type may be private there.
            "pub(super) struct __RawrFamily__Shell__window<M: ?::core::marker::Sized>",
            "type Of<'__rawr_x> = &'__rawr_x dyn Window; }",
            "::__rawr_field::Member<__RawrFamily__Shell<M>, __RawrFamily__Shell__window<M>>",
            "::__rawr_field::Boxed<__RawrFamily__Shell__held<M>>",
            "type Of<'__rawr_x> = Option<&'__rawr_x u8>; }",
            // The last field's token holds where its own type is sized too.
            "pub const fn __rawr_token__Shell__count<M: Clone + 'static>() -> \
             ::__rawr_field::Member<__RawrFamily__Shell<M>, ::__rawr_field::Fixed<u32>> where \
             M: Copy, for<'__rawr_sized> super::Shell<'__rawr_sized, M>: ::core::marker::Sized, \
             for<'__rawr_sized> u32: ::core::marker::Sized",
            "pub const fn __rawr_token__Tag__0() -> ::__rawr_field::Field<super::Tag, u8> \
             where for<'__rawr_sized> super::Tag: ::core::marker::Sized \
             { ::__rawr_field::field!(super::Tag, 0, \"Tag.0\") }",
            "pub const fn __rawr_token__Tag__1() -> ::__rawr_field::Field<super::Tag, Inner>",
            // Each token's keyed form names no type (D1194.3).
            "pub fn __rawr_keyed__Shell__bus<M: Clone + 'static>() -> ::__rawr_field::Keyed \
             where M: Copy, for<'__rawr_sized> super::Shell<'__rawr_sized, M>: \
             ::core::marker::Sized { __rawr_token__Shell__bus::<M>().keyed() }",
            "pub fn __rawr_keyed__Tag__1() -> ::__rawr_field::Keyed where for<'__rawr_sized> \
             super::Tag: ::core::marker::Sized, for<'__rawr_sized> Inner: ::core::marker::Sized \
             { __rawr_token__Tag__1().keyed() }",
            // A private struct's family is no more visible than it (E0446).
            "pub(super) struct __RawrFamily__Kept(",
            // A borrow of a parameter that may be unsized is no pointer of
            // rawr's, whose referent is sized.
            "::__rawr_field::Member<__RawrFamily__Recv<St>, __RawrFamily__Recv__stream<St>>",
            "::__rawr_field::Member<__RawrFamily__Guard<T>, __RawrFamily__Guard__mutex<T>>",
            // A field declared under each of two `cfg`s has a family under
            // each.
            "#[cfg(debug_assertions)]\n#[allow(non_camel_case_types)]\n\
             pub(super) struct __RawrFamily__Pool__inner(",
            "#[cfg(not(debug_assertions))]\n#[allow(non_camel_case_types)]\n\
             pub(super) struct __RawrFamily__Pool__inner(",
        ] {
            assert!(places.contains(expected), "{expected}\n{places}");
        }
        // A struct whose tail is written unsized has no token, nor one
        // whose bound binds an associated type to a borrow, which no
        // `for<'x>` bound may (E0582), nor one whose field projects
        // through a bound at its lifetime (E0212).
        for absent in [
            "__rawr_token__Slice",
            "__rawr_token__Packed",
            "__RawrFamily__Tag",
            "__RawrFamily__Union",
            "__RawrFamily__Overlay",
        ] {
            assert!(!places.contains(absent), "{absent}\n{places}");
        }
    }

    /// An unsized field has a projection and no offset; one of a parameter
    /// that may be unsized has its offset where it is sized; a packed
    /// struct's field has an offset and no projection; a field's `cfg` is
    /// its places' (D1130.3).
    #[test]
    fn unsized_packed_and_configured_fields_keep_what_rustc_allows() {
        let text = "pub struct Slice { len: usize, data: [u8] }\n\
                    pub struct Maybe<T: ?Sized> { n: u32, t: T }\n\
                    #[repr(C, packed)]\npub struct Packed { a: u8, b: u32 }\n\
                    pub struct Configured {\n    #[cfg(feature = \"x\")]\n    #[doc = \"[x]\"]\n    \
                    gated: u8,\n    open: u8,\n}\n\
                    pub struct Aliased { len: usize, tail: Bytes }\n\
                    pub struct Commented {\n    #[doc(hidden)]\n    /// Note: kept.\n    \
                    noted: Vec<u8>, // trailing: note\n    inner: /* kind: */ u16,\n}\n";
        let places = places(text);
        for expected in [
            "pub const fn __rawr_offset__Slice__len()",
            "pub fn __rawr_place__Slice__data<'__rawr_this>(this: &'__rawr_this super::Slice) -> \
             &'__rawr_this [u8] { &this.data }",
            "pub const fn __rawr_offset__Maybe__t<T: ?Sized>() -> usize where \
             for<'__rawr_sized> T: ::core::marker::Sized \
             { ::core::mem::offset_of!(super::Maybe<T>, t) }",
            // A tail unsized through an alias has an offset no call makes.
            "pub const fn __rawr_offset__Aliased__tail() -> usize where \
             for<'__rawr_sized> Bytes: ::core::marker::Sized",
            // A comment among a field's attributes or in its type is none
            // of its name or type.
            "pub fn __rawr_place__Commented__noted<'__rawr_this>(this: &'__rawr_this \
             super::Commented) -> &'__rawr_this Vec<u8> { &this.noted }",
            "pub fn __rawr_place__Commented__inner<'__rawr_this>(this: &'__rawr_this \
             super::Commented) -> &'__rawr_this u16 { &this.inner }",
            "pub fn __rawr_place__Maybe__t<'__rawr_this, T: ?Sized>",
            "pub const fn __rawr_offset__Packed__b()",
            "#[cfg(feature = \"x\")]\npub const fn __rawr_offset__Configured__gated()",
            "#[cfg(feature = \"x\")]\npub fn __rawr_place__Configured__gated",
            "pub fn __rawr_place__Configured__open",
        ] {
            assert!(places.contains(expected), "{expected}\n{places}");
        }
        for absent in ["__rawr_offset__Slice__data", "__rawr_place__Packed"] {
            assert!(!places.contains(absent), "{absent}\n{places}");
        }
    }
}
