//! A marked struct native code holds but never opens crosses as a handle
//! of the program value (D961): rawr's copy of the crate declares it as the
//! handle alone, whose layout no field edit changes, so a save that adds a
//! private field builds nothing native. Native code calls its methods as a
//! native trait object's stand-in calls its impl's (#1264): each receiver is
//! the handle, and the value stays the interpreter's.
//!
//! A struct is held by its handle only when the last check of rawr's copy
//! found native code holding it and never opening it (`Uses::opaque`): no
//! field read, struct literal or pattern, no `size_of`, `align_of` or
//! `transmute` of it; a type with no record keeps its real layout. Its
//! fields may be `pub`, as that record proves native code reads none
//! (D1164). It must be one native code can't open either: it is visible,
//! crosses, and has fields; it is neither generic nor `Copy`, has no
//! `repr`, derives only std's traits, each of which the handle implements
//! by asking the interpreter, and each marked type that holds it is a
//! handle too, as another type's value crosses whole. A bare `&mut` of it
//! crosses as its handle, whose value the call changes in place, and a
//! `&mut` of it inside another type crosses as a copy taken back, whose
//! handles are new ones of the same values. An enum native code holds and
//! never builds or matches is held by its handle on the same terms, unless
//! it is `Copy`.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use super::{item, path_of, slice, type_ref, Generator, Owner, Shape, Source, Std, MODULE};

impl Generator<'_> {
    /// The marked structs and enums among `sources` native code holds by
    /// their handle, by their paths from the crate root: of `opaque`, the types
    /// the last check found native code holding but never opening, those
    /// it can't open, and of those, each no other marked type holds but by
    /// a handle of its own (D1164).
    pub(super) fn handled(
        &self,
        sources: &[Source<'_>],
        opaque: &BTreeSet<String>,
    ) -> BTreeSet<String> {
        let mut handled = BTreeSet::new();
        for source in sources {
            for item in source.items {
                let Some(declared) = Declared::of(item) else {
                    continue;
                };
                let path = path_of(source.modules, declared.name);
                if source.shows(declared.header, declared.name)
                    && opaque.contains(&path)
                    && self.crossing.contains(&path)
                    && closed(source, &declared)
                {
                    handled.insert(path);
                }
            }
        }
        // A marked type another one holds crosses with that one's value,
        // so it is a handle only while that one is: drop each held by a
        // type that isn't, till none is dropped.
        loop {
            let dropped = handled
                .iter()
                .filter(|path| {
                    self.holders(path)
                        .any(|holder| holder != path.as_str() && !handled.contains(holder))
                })
                .cloned()
                .collect::<Vec<_>>();
            if dropped.is_empty() {
                return handled;
            }
            for path in dropped {
                handled.remove(&path);
            }
        }
    }

    /// The marked types whose fields name the marked type at `path`, by
    /// their paths.
    fn holders<'s>(&'s self, path: &'s str) -> impl Iterator<Item = &'s str> {
        self.types.iter().filter_map(move |(owner, mirrored)| {
            let mut paths = Vec::new();
            for field in &mirrored.fields {
                paths_in(field, &mut paths);
            }
            paths
                .into_iter()
                .any(|named| self.marked(mirrored.source, named) == Some(path))
                .then_some(owner.as_str())
        })
    }

    /// The struct or enum `declared` at `path`, held by its handle, as rawr's copy
    /// of the crate declares it, and its shape's text: its derives as
    /// written, which the shape keeps apart, and the rest, which names no
    /// field. Beside the handle, a marker of the fields' types makes it
    /// `Send`, `Sync`, `Unpin` and unwind-safe as they are, as cargo's
    /// build of the struct is (`PhantomData` has no layout); the shape
    /// keeps those types apart too ([`Shape::autos`]).
    pub(super) fn handle(&self, file: &Source<'_>, declared: &Declared<'_>, path: &str) -> Handle {
        let name = declared.name;
        let island = format!("crate::{MODULE}");
        let visibility = declared
            .header
            .visibility
            .as_ref()
            .map_or("", |visibility| slice(file.text, visibility.span));
        let mut derives = String::new();
        for attribute in &declared.header.attributes {
            if derive(attribute) {
                let _ = writeln!(derives, "{}", slice(file.text, attribute.span));
            }
        }
        let fields = declared
            .types
            .iter()
            .map(|ty| slice(file.text, ty.span()).trim())
            .collect::<Vec<_>>();
        let marker = format!("__RawrFields{name}");
        let phantom = "::std::marker::PhantomData";
        let text = format!(
            "/// Generated by Rawr: a `{name}` native code holds by the handle of the\n\
             /// program value, which keeps its fields.\n\
             {visibility} struct {name}({island}::Object, {phantom}<{marker}>);\n\
             impl {island}::Put for {name} {{\n    #[inline]\n    \
             fn put(&self, out: &mut {island}::Out) {{\n        \
             out.kept_lent(self.0.handle());\n    }}\n}}\n\
             impl {island}::Take for {name} {{\n    #[inline]\n    \
             fn take(input: &mut {island}::In<'_>) -> Self {{\n        \
             Self({island}::Object::new(input.handle()), {phantom})\n    }}\n}}\n\
             impl {island}::Mirror for {name} {{\n    #[inline]\n    \
             fn give(self, out: &mut {island}::Out) {{\n        \
             out.kept(self.0.give());\n    }}\n    #[inline]\n    \
             fn lend<'c>(&'c self, call: &mut {island}::Call<'c>) {{\n        \
             call.argument(self);\n    }}\n}}\n"
        );
        let mut items = format!(
            "/// Generated by Rawr: the types of `{name}`'s fields, which make its\n\
             /// handle `Send` and `Sync` as they are.\n\
             #[doc(hidden)]\nstruct {marker}({});\n{text}",
            fields.join(", ")
        );
        let full = format!("crate::{path}");
        let rest = format!(", {phantom}");
        for std in self.derived(declared) {
            items.push_str(&std.implementation(&full, path, &rest));
        }
        self.autos.borrow_mut().insert(
            path.to_owned(),
            fields.iter().map(|field| super::built(field)).collect(),
        );
        Handle {
            items,
            shape: format!("{derives}{text}"),
        }
    }

    /// Whether `ty`, written in `file`, is a type native code holds by its
    /// handle, by its path or as `Self` of `owner`.
    pub(super) fn handled_type(
        &self,
        file: &Source<'_>,
        ty: &type_ref::Type,
        owner: Owner<'_>,
    ) -> bool {
        let type_ref::Type::Path(path) = ty else {
            return false;
        };
        match (&path.segments[..], owner) {
            ([only], Owner::Marked(owner)) if only.name.text == "Self" => {
                self.handles.contains(owner)
            }
            _ => self
                .marked(file, path)
                .is_some_and(|marked| self.handles.contains(marked)),
        }
    }

    /// The std traits `declared` derives, each of which its handle
    /// implements by the program's own derived impl.
    fn derived(&self, declared: &Declared<'_>) -> BTreeSet<Std> {
        declared
            .header
            .attributes
            .iter()
            .filter(|attribute| derive(attribute))
            .flat_map(|attribute| attribute.arguments.iter())
            .filter_map(|derived| Std::named(&derived.segments.last()?.name.text))
            .filter(|std| !self.traits.contains(format!("{std:?}").as_str()))
            .collect()
    }
}

impl Shape {
    /// Why native code must be built again when a struct native code
    /// `reaches` and holds by its handle goes from `self`'s fields to
    /// `newer`'s, in one line: a new field's type may make it no longer
    /// `Send`, `Sync` or `Unpin`, which rustc must say where native code
    /// needs it to be. A type of a field it had, or one of std's plain
    /// types, which are all of them, changes none of those.
    pub(super) fn auto_change(
        &self,
        newer: &Self,
        reaches: impl Fn(&str) -> bool,
    ) -> Option<String> {
        newer.autos.iter().find_map(|(path, fields)| {
            let old = self.autos.get(path)?;
            let new = fields
                .iter()
                .find(|field| !old.contains(*field) && !plain(field))?;
            reaches(path).then(|| {
                format!(
                    "`{path}` now contains a `{new}`, which may change whether it is `Send` or `Sync`"
                )
            })
        })
    }
}

/// Whether the type `written` is made of std's plain types alone, each of
/// which is `Send`, `Sync`, `Unpin` and unwind-safe when what it holds is.
fn plain(written: &str) -> bool {
    written
        .split(|c: char| !(c == '_' || c.is_alphanumeric()))
        .filter(|word| !word.is_empty() && !word.starts_with(|c: char| c.is_ascii_digit()))
        .all(|word| {
            matches!(
                word,
                "bool"
                    | "char"
                    | "str"
                    | "static"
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
                    | "String"
                    | "Option"
                    | "Vec"
                    | "Box"
                    | "VecDeque"
                    | "BTreeMap"
                    | "BTreeSet"
                    | "std"
                    | "core"
                    | "alloc"
                    | "string"
                    | "vec"
                    | "option"
                    | "boxed"
                    | "collections"
            )
        })
}

/// A struct held by its handle, as rawr's copy declares it (`items`) and
/// as its shape has it (`shape`).
pub(super) struct Handle {
    pub(super) items: String,
    pub(super) shape: String,
}

/// A marked struct or enum, as its handle needs it: its name, its header,
/// whether it has fields or variants, whether it has type parameters or
/// lifetimes, and the types its fields or variants' payloads have.
pub(super) struct Declared<'d> {
    pub(super) name: &'d str,
    header: &'d item::Header,
    members: bool,
    generic: bool,
    types: Vec<&'d type_ref::Type>,
}

impl<'d> Declared<'d> {
    /// `item`, when it is a struct or an enum.
    pub(super) fn of(item: &'d item::Parsed) -> Option<Self> {
        Some(match item {
            item::Parsed::Struct(declared) => Self {
                name: &declared.name.text,
                header: &declared.header,
                members: !declared.fields.is_empty(),
                generic: !declared.generics.is_empty() || !declared.lifetimes.params.is_empty(),
                types: declared.fields.iter().map(|field| &field.ty).collect(),
            },
            item::Parsed::Enum(declared) => Self {
                name: &declared.name.text,
                header: &declared.header,
                members: !declared.variants.is_empty(),
                generic: !declared.generics.is_empty() || !declared.lifetimes.params.is_empty(),
                types: declared
                    .variants
                    .iter()
                    .flat_map(|variant| variant.payload.iter())
                    .collect(),
            },
            _ => return None,
        })
    }
}

/// Whether native code can't open `declared`, whose fields the last check
/// found it never reads and whose variants it never builds or matches
/// (D1164): it has fields or variants, no type parameters or lifetimes, no
/// `repr`, no `Copy`, derived or written, and derives only std's other
/// traits, each of which its handle implements by asking the program.
fn closed(file: &Source<'_>, declared: &Declared<'_>) -> bool {
    let name = declared.name;
    let attributes = declared.header.attributes.iter().all(|attribute| {
        let named = |wanted: &str| {
            matches!(attribute.path.segments.as_ref(), [only] if only.name.text == wanted)
        };
        if named("repr") {
            return false;
        }
        // A value native code copies is its bits, which no handle is.
        !derive(attribute)
            || attribute.arguments.iter().all(|derived| {
                derived.segments.last().is_some_and(|last| {
                    Std::named(&last.name.text).is_some_and(|std| std != Std::Display)
                })
            })
    });
    let copied = file.items.iter().any(|item| {
        matches!(item, item::Parsed::Impl(declared)
            if declared.trait_.as_ref().and_then(|path| path.segments.last())
                .is_some_and(|last| last.name.text == "Copy")
                && matches!(&declared.owner, type_ref::Type::Path(owner)
                    if owner.segments.last().is_some_and(|last| last.name.text == name)))
    });
    declared.members && !declared.generic && attributes && !copied
}

/// Whether `attribute` is a `derive`.
fn derive(attribute: &item::Attribute) -> bool {
    matches!(attribute.path.segments.as_ref(), [only] if only.name.text == "derive")
}

/// Each path `ty` names, its arguments' too.
fn paths_in<'t>(ty: &'t type_ref::Type, paths: &mut Vec<&'t type_ref::Path>) {
    match ty {
        type_ref::Type::Unit(_) => {}
        type_ref::Type::Tuple { members, .. } => {
            for member in members {
                paths_in(member, paths);
            }
        }
        type_ref::Type::Reference { target, .. } => paths_in(target, paths),
        type_ref::Type::Path(path) => {
            paths.push(path);
            for segment in &path.segments {
                for argument in &segment.arguments {
                    if let type_ref::Argument::Type(argument) = argument {
                        paths_in(argument, paths);
                    }
                }
            }
        }
    }
}
