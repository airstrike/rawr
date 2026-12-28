//! The concrete items of a crate-source module, each named by a function
//! of the program module's own that nothing calls: checking it binds the
//! item, so the runner holds every concrete item of the module whatever
//! the program's generic instances reach of it (`crate_source`). Its
//! statics are bound by a borrow, its named-field structs by a literal,
//! its functions, inherent methods and trait impls' methods by a call.

use std::fmt::Write as _;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};

use rawr_resolve::project::polyglot::{self, ModuleItem, Token};
use rawr_runtime::naming::BINDING;
use rawr_runtime::ImmutableString;

mod projected;

/// What starts the key of a trait object's plan (`reach::fixed::DYN`).
const DYN: &str = "dyn#";

/// What starts the key of an opaque type's plan (D1131.3), before its
/// producer's name (`prepared::producer_of`): each of the plan's sets is
/// one member a recorded call makes on the opaque value.
pub(crate) const OPAQUE: &str = "opaque#";

/// What starts the key of a generic struct's or enum's touched members at
/// one fixed instance (D1157.2), before its name: each of its sets holds
/// the member at [`MEMBER`] (a field's or a variant's name, or none for
/// the struct's literal) and each of the type's parameters with its type.
pub(crate) const TOUCH: &str = "touch#";

/// The entry of a [`TOUCH`] set that names its member.
pub(crate) const MEMBER: &str = ".member";

/// The type a [`TOUCH`] set gives a parameter of the touching body, which
/// a program's value fills where the body runs from source
/// (`reach::fixed::Fixed::Class`): a type of rawr's own that the bindings
/// declare, which the runner holds as its class, as every program type
/// that crosses as it (D1159.3).
pub(crate) const CLASS: &str = "__RawrClassed";

/// The argument of a generic member's set that a closure slot takes
/// (`reach::fixed::Fixed::Callable`, D1131.2): the binding calls the member
/// with a closure of its own there.
pub(crate) const SLOT: &str = "__RawrCalled";

/// What starts the key of a generic struct's or enum's instances whose
/// `TypeId` a body observes (D1191.2), before its name: each set holds
/// each of the type's parameters with its type, and the runner binds the
/// type's export of its id (`forwarded::identity`) there.
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
pub(crate) const IDENTITY: &str = "identity#";

/// The entry of a [`DERIVED`] set at an instance that names the type at
/// the path the build binds it at (`prepared::bound_at`): a type of a
/// private module by its crate root's re-export, as iced_core's
/// `rectangle::Rectangle` is `__rawr_source_iced_core::Rectangle`.
pub(crate) const BOUND: &str = ".bound";

/// What starts the key of the members of a struct or enum, before its
/// name, whose structural binding rawr's check refused (D1120.4): each
/// set holds one member's name. A binding of a member is keyed by the
/// type's name, a `.` and the member's.
pub(crate) const REFUSED: &str = "refused#";

/// What starts the key of a type whose derives its module binds, before
/// its name: a type the direct dependencies make nameable brings its
/// whole set of trait impls, and another only what a record names
/// (D1158.2).
pub(crate) const DERIVED: &str = "derived#";

/// How many binding functions this process wrote, each a body rawr's
/// check lowers, and how many of them bind a structural row (D1157.2).
static WRITTEN: AtomicUsize = AtomicUsize::new(0);
static STRUCTURAL: AtomicUsize = AtomicUsize::new(0);
static TRAIT_MEMBERS: AtomicUsize = AtomicUsize::new(0);
static INSTANCES: AtomicUsize = AtomicUsize::new(0);
static OPAQUE_CALLS: AtomicUsize = AtomicUsize::new(0);

/// How many binding functions this process wrote, by what each binds.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Written {
    pub(crate) all: usize,
    /// Structural rows (D1157.2).
    pub(crate) structural: usize,
    /// Trait impls' members, derives' among them, called as
    /// `<Type as Trait>::member`.
    pub(crate) trait_members: usize,
    /// Calls at types the binding writes, as a generic impl's at an
    /// instance the configuration fixes (D1130.2) or a member's at a
    /// recorded set (D1131.2).
    pub(crate) instances: usize,
    /// Calls an opaque type's plan makes (D1131.3).
    pub(crate) opaque_calls: usize,
}

impl Written {
    /// The bindings of none of the other kinds: concrete items that take no
    /// types, each named by its path alone.
    pub(crate) fn concrete(&self) -> usize {
        self.all - self.structural - self.trait_members - self.instances - self.opaque_calls
    }

    /// What was written since `before`.
    pub(crate) fn since(&self, before: &Self) -> Self {
        Self {
            all: self.all - before.all,
            structural: self.structural - before.structural,
            trait_members: self.trait_members - before.trait_members,
            instances: self.instances - before.instances,
            opaque_calls: self.opaque_calls - before.opaque_calls,
        }
    }
}

/// How many binding functions this process wrote, by kind.
pub(crate) fn written() -> Written {
    Written {
        all: WRITTEN.load(Ordering::Relaxed),
        structural: STRUCTURAL.load(Ordering::Relaxed),
        trait_members: TRAIT_MEMBERS.load(Ordering::Relaxed),
        instances: INSTANCES.load(Ordering::Relaxed),
        opaque_calls: OPAQUE_CALLS.load(Ordering::Relaxed),
    }
}

/// The comment that opens each binding function after its attribute, then
/// the item it binds ([`bound_item`]).
const BINDS: &str = "// __rawr_binds ";

/// The traits whose derives the runner binds, each with how its method is
/// called: what it takes and gives, `{}` standing for the type.
const DERIVES: [(&str, &str, &str); 3] = [
    ("Default", "() -> {}", "<{} as Default>::default()"),
    ("Clone", "(__a0: &{}) -> {}", "<{} as Clone>::clone(__a0)"),
    (
        "PartialEq",
        "(__a0: &{}, __a1: &{}) -> bool",
        "<{} as PartialEq>::eq(__a0, __a1)",
    ),
];

/// What starts the key of a recorded call of a trait's member at a
/// concrete type no source the crate index reads declares, as one a
/// `macro_rules!` writes, before `Ty::member`
/// (`reach::fixed::Traited`): its set holds the trait's path as the
/// build binds it ([`TRAIT`]), the member's declaration, keyed by nothing,
/// then each of the trait's type parameters with its default. The module
/// binds `<Ty as Trait>::member` through the trait, as iced_core's
/// `bitflags!`-written `Modifiers` binds `<Modifiers as Default>::default`.
pub(crate) const TRAITED: &str = "trait#";

/// The key of the trait's path in a [`TRAITED`] set.
pub(crate) const TRAIT: &str = ".trait";

/// What starts the key of a recorded call of a member of a concrete type's
/// own impl at a type no source the crate index reads declares, as one a
/// `macro_rules!` writes, before `Ty::member` (`reach::fixed::Traited`):
/// its set holds the member's declaration, keyed by nothing, as the impl
/// beside the macro writes it. The module binds `Ty::member`, as iced_core's
/// `bitflags!`-written `Modifiers` binds `Modifiers::shift`.
pub(crate) const INHERENT: &str = "inherent#";

/// What starts the key of a member of a concrete trait impl that its
/// trait provides and the impl doesn't write, before its `impl#N::name`:
/// its one set holds the trait's declaration of it, keyed by nothing, then
/// each of the trait's type parameters with its default, empty for none.
/// log's `impl PartialOrd<LevelFilter> for Level` writes only
/// `partial_cmp`, and `lvl <= STATIC_MAX_LEVEL` calls `le`, `fn le(&self,
/// other: &Rhs) -> bool` with `Rhs = Self`.
pub(crate) const PROVIDED: &str = "provided#";

/// What starts the key of a free generic function of the module at the
/// sets of its own arguments a recorded call fixes, before its name, each
/// argument by its position (`reach::fixed::CalledFunction`, D1157.2): the
/// module binds a call of it at each set, as log's `__private_api` binds
/// `log::<(), GlobalLogger>`, which iced_widget's `log::trace!` calls.
pub(crate) const CALLED: &str = "called#";

/// The names of the prelude, which a binding written in another module
/// spells as the defining module does: rustc resolves them alike in both.
const PRELUDE: [&str; 37] = [
    "From",
    "Into",
    "TryFrom",
    "TryInto",
    "Default",
    "Clone",
    "Copy",
    "PartialEq",
    "Eq",
    "PartialOrd",
    "Ord",
    "AsRef",
    "AsMut",
    "Iterator",
    "IntoIterator",
    "DoubleEndedIterator",
    "ExactSizeIterator",
    "Extend",
    "Drop",
    "Fn",
    "FnMut",
    "FnOnce",
    "Send",
    "Sync",
    "Sized",
    "Unpin",
    "ToOwned",
    "ToString",
    "Option",
    "Some",
    "None",
    "Result",
    "Ok",
    "Err",
    "Vec",
    "String",
    "Box",
];

/// The primitive types and the keywords a signature may hold, which every
/// module spells alike.
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
const PRIMITIVES: [&str; 20] = [
    "bool", "char", "str", "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64",
    "i128", "isize", "f32", "f64", "mut", "dyn", "as",
];

/// A concrete type a crate-source module names, by the name it is in
/// scope by there, the traits of [`DERIVES`] its definition derives, and
/// a call of each method of its concrete trait impls in the defining
/// module that the crate-source module can spell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Derived {
    name: String,
    /// The module that defines the type, by its path in the prepared set
    /// (`Prepared::modules`), and its name there: the type a prepared
    /// module binds is the one rustc resolves the import to, never another
    /// of its name.
    defined: Option<(Box<[ImmutableString]>, String)>,
    derives: Vec<&'static str>,
    impls: Vec<Binding>,
    /// Each concrete trait impl of the type that has no binding, by its
    /// header, with the rule that leaves it out.
    excluded: Vec<(String, &'static str)>,
}

/// Why a concrete trait impl of a type a crate-source module names has no
/// binding: it names an item the naming module has no path to, as a
/// private type of another module.
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
pub(crate) const UNNAMED: &str = "it names an item the opening module has no path to";
/// Why an impl has no binding: a method's parameter is of an associated
/// type of `Self`, which a binding's signature can't spell yet.
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
pub(crate) const PROJECTED: &str = "a method's parameter is of an associated type of `Self`";
/// Why an impl has no binding: a method is unsafe, async, extern or
/// generic, so no call of it is written as it is.
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
pub(crate) const UNCALLED: &str = "a method is unsafe, async, extern or generic";

/// The lifetime a binding names its receiver's borrow by when the method
/// elides it and its output borrows from it.
const SELF_LIFETIME: &str = "'__rawr_self";

/// `ty` with each elided lifetime, a `&` with none or `'_`, written as
/// `lifetime`, or `None` when it elides none.
fn named_elided(ty: &str, lifetime: &str) -> Option<String> {
    let mut named = String::with_capacity(ty.len());
    let mut elided = false;
    let mut rest = ty;
    while let Some(character) = rest.chars().next() {
        rest = &rest[character.len_utf8()..];
        if character == '&' && !rest.trim_start().starts_with('\'') {
            named.push('&');
            named.push_str(lifetime);
            named.push(' ');
            elided = true;
        } else if character == '\''
            && rest.starts_with('_')
            && !rest[1..].starts_with(|next: char| next.is_alphanumeric() || next == '_')
        {
            named.push_str(lifetime);
            rest = &rest[1..];
            elided = true;
        } else {
            named.push(character);
        }
    }
    elided.then_some(named)
}

/// A binding function's signature and body, its name left to the module
/// it is written in.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Binding {
    /// Its lifetime parameters, with their `<..>`, or nothing.
    lifetimes: String,
    parameters: Vec<String>,
    /// Its output type, or nothing for `()`.
    output: String,
    /// The call's value is dropped, its type unspelled.
    discarded: bool,
    /// The path of the item it calls.
    path: String,
    arguments: Vec<String>,
    /// How a method takes its receiver, its first argument: `&`, `&mut `
    /// or nothing for `self`. `None` for a function with none.
    receiver: Option<&'static str>,
}

/// What the concrete type `defined` that `text` defines gives a
/// crate-source module that names it (`located::imported`): its derives
/// of [`DERIVES`], and its concrete trait impls in `text`, which the crate
/// compiles once whatever the program instantiates, as iced's `impl
/// From<u16> for Padding` and `impl From<Pixels> for Padding`. `spell`
/// gives the path by which the naming module writes a name the defining
/// module's text starts a path with, `defined` included, or `None` when it
/// has none. An impl that has a name with no such path, or a method no
/// call can be written of, is left out with its rule (`excluded`). A
/// generic impl is left to the program's uses. `None` when `text` defines
/// no such type, it is generic, or it gives neither.
#[cfg(test)]
pub(crate) fn derived(
    text: &str,
    defined: &str,
    spell: &dyn Fn(&str) -> Option<String>,
) -> Option<Derived> {
    written_derived(text, defined)?.spelled(defined, spell)
}

/// [`derived`] in the defining module's own words, before any naming
/// module spells them: a function of the defining text and the type's
/// name alone, so each naming module's [`WrittenDerived::spelled`] reads
/// it once (`located::imported`). `None` as [`derived`] gives it, but for
/// a name with no spelling.
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
pub(crate) fn written_derived(text: &str, defined: &str) -> Option<WrittenDerived> {
    let tokens = polyglot::placed(text);
    let items = polyglot::module_items(text, &tokens);
    let item = items
        .iter()
        .find(|item| matches!(item.keyword, "struct" | "enum") && item.name == Some(defined))?;
    // A type its crate restricts, as harfrust's `pub(crate) struct
    // LookupCache`, no other crate names (D1120.3): nothing of it is bound.
    if !public(&tokens, item) {
        return None;
    }
    let header = &tokens[item.header.clone()];
    let parameters = header
        .first()
        .is_some_and(|(token, _)| *token == Token::Punct(b'<'));
    // A type whose every parameter has a default is named alone at those
    // defaults, as iced's `Rectangle` is `Rectangle<f32>`: its derives are
    // that instance's, which the crate compiles once the module names it.
    if parameters {
        return defaulted(text, header).then(|| WrittenDerived {
            derives: derived_traits(&tokens, item),
            impls: Vec::new(),
        });
    }
    let derives = derives_of(&tokens, item).unwrap_or_default();
    let bound = Bound::new(text, &tokens, &items);
    let mut impls = Vec::new();
    for item in items
        .iter()
        .filter(|item| item.keyword == "impl" && !item.generic)
    {
        if let Some(bindings) = bound.trait_impl_bindings(&tokens, item, defined) {
            let start = tokens[item.header.start].1;
            let header = text[start..tokens[item.header.end].1].trim().to_owned();
            impls.push((header, bindings));
        }
    }
    (!derives.is_empty() || !impls.is_empty()).then_some(WrittenDerived { derives, impls })
}

/// What [`written_derived`] reads of a type: its derives, and each
/// concrete trait impl by its header, with its bindings in the defining
/// module's words or the rule that leaves it out.
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
#[derive(Debug)]
pub(crate) struct WrittenDerived {
    derives: Vec<&'static str>,
    impls: Vec<(String, Result<Vec<Binding>, &'static str>)>,
}

#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
impl WrittenDerived {
    /// The type `defined` as a naming module whose `spell` gives each
    /// name's path names it ([`derived`]): an impl with a name it has no
    /// path to is left out (`UNNAMED`).
    pub(crate) fn spelled(
        &self,
        defined: &str,
        spell: &dyn Fn(&str) -> Option<String>,
    ) -> Option<Derived> {
        let name = spell(defined)?;
        let mut impls = Vec::new();
        let mut excluded = Vec::new();
        for (header, bindings) in &self.impls {
            // `Self` in an impl whose self type is the type as written, as
            // glam's `impl Add<&Self> for DMat3`, is the type.
            let own = before_where(header)
                .rsplit_once(" for ")
                .is_some_and(|(_, ty)| ty.trim() == defined);
            let spell_own = |word: &str| match word {
                "Self" if own => Some(name.clone()),
                _ => spell(word),
            };
            let spelled = match bindings {
                Ok(bindings) => bindings
                    .iter()
                    .map(|binding| binding.spelled(&spell_own))
                    .collect::<Option<Vec<_>>>()
                    .ok_or(UNNAMED),
                Err(rule) => Err(*rule),
            };
            match spelled {
                Ok(mut bindings) => impls.append(&mut bindings),
                Err(rule) => excluded.push((header.clone(), rule)),
            }
        }
        Some(Derived {
            name,
            defined: None,
            derives: self.derives.clone(),
            impls,
            excluded,
        })
    }
}

#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
impl Binding {
    /// The binding with each name of its types and its path spelled as
    /// `spell` gives it ([`respelled`]); `None` when one has no spelling.
    fn spelled(&self, spell: &dyn Fn(&str) -> Option<String>) -> Option<Self> {
        let spelled = |written: &str| respelled(written, spell);
        let parameters = self
            .parameters
            .iter()
            .map(|parameter| {
                let (argument, ty) = parameter.split_once(": ")?;
                Some(format!("{argument}: {}", spelled(ty)?))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            lifetimes: self.lifetimes.clone(),
            parameters,
            output: spelled(&self.output)?,
            discarded: self.discarded,
            path: spelled(&self.path)?,
            arguments: self.arguments.clone(),
            receiver: self.receiver,
        })
    }
}

impl Derived {
    /// The type's name.
    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    /// The type defined as `name` in the module at `module`, by its path in
    /// the prepared set.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn defined_at(mut self, module: Box<[ImmutableString]>, name: &str) -> Self {
        self.defined = Some((module, name.to_owned()));
        self
    }

    /// The module that defines the type, by its path in the prepared set,
    /// and its name there.
    pub(crate) fn defined(&self) -> Option<(&[ImmutableString], &str)> {
        self.defined
            .as_ref()
            .map(|(module, name)| (&**module, name.as_str()))
    }

    /// Each concrete trait impl of the type with no binding, by its header,
    /// with the rule that leaves it out.
    pub(crate) fn excluded(&self) -> &[(String, &'static str)] {
        &self.excluded
    }
}

/// `written`, text of the defining module, with each name that starts a
/// path spelled as `spell` gives it; a primitive's, a keyword's, the
/// prelude's and a lifetime's are kept as they are. `None` when a name
/// has no spelling.
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
fn respelled(written: &str, spell: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let bytes = written.as_bytes();
    let mut spelled = String::with_capacity(written.len());
    let mut at = 0;
    while at < bytes.len() {
        if !(bytes[at].is_ascii_alphabetic() || bytes[at] == b'_') {
            let character = written[at..].chars().next()?;
            spelled.push(character);
            at += character.len_utf8();
            continue;
        }
        let start = at;
        while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
            at += 1;
        }
        let word = &written[start..at];
        let lifetime = start > 0 && bytes[start - 1] == b'\'';
        let inner = written[..start].ends_with("::");
        if lifetime || inner || PRIMITIVES.contains(&word) || PRELUDE.contains(&word) {
            spelled.push_str(word);
        } else {
            spelled.push_str(&spell(word)?);
        }
    }
    Some(spelled)
}

/// An impl's header `written` up to its `where` clause, which may start
/// on a line of its own, as iced's `impl<Renderer> Content<Renderer>\nwhere
/// ..` does.
fn before_where(written: &str) -> &str {
    let bytes = written.as_bytes();
    let found = written.match_indices("where").find(|(at, _)| {
        let end = at + "where".len();
        *at > 0
            && bytes[at - 1].is_ascii_whitespace()
            && bytes.get(end).is_none_or(u8::is_ascii_whitespace)
    });
    found.map_or(written, |(at, _)| &written[..at]).trim()
}

/// The type `name` at `arguments`, each of its `parameters` with the type
/// it takes, in the parameters' order: `Size<f32>`. `None` when an
/// argument is missing or left over.
fn instance_of(
    name: &str,
    parameters: &[String],
    arguments: &[(String, String)],
) -> Option<String> {
    if parameters.len() != arguments.len() {
        return None;
    }
    if parameters.is_empty() {
        return Some(name.to_owned());
    }
    let types = parameters
        .iter()
        .map(|parameter| {
            arguments
                .iter()
                .find(|(own, _)| own == parameter)
                .map(|(_, ty)| ty.as_str())
        })
        .collect::<Option<Vec<_>>>()?;
    Some(format!("{name}<{}>", types.join(", ")))
}

/// The type path `ty` as an expression writes it, its arguments by a
/// turbofish: `Size<f32>` is a comparison there, `Size::<f32>` a path.
/// Anything but a path at its arguments is as it is.
fn turbofished(ty: &str) -> String {
    match ty.split_once('<') {
        Some((path, arguments))
            if !path.is_empty()
                && !path.ends_with("::")
                && path
                    .chars()
                    .all(|character| character.is_alphanumeric() || "_:".contains(character)) =>
        {
            format!("{path}::<{arguments}")
        }
        _ => ty.to_owned(),
    }
}

/// Whether `written` projects an associated item of a parameter of
/// `arguments`, as `A::Paragraph`.
fn projects(written: &str, arguments: &[(String, String)]) -> bool {
    arguments.iter().any(|(parameter, _)| {
        written
            .match_indices(&format!("{parameter}::"))
            .any(|(at, _)| {
                !written[..at].chars().next_back().is_some_and(|before| {
                    before.is_alphanumeric() || before == '_' || before == ':'
                })
            })
    })
}

/// `binding`, a generic method's, at the set of its own arguments `set`
/// (D1131.2), each by its position: its explicit type and const
/// parameters first, then each argument-position `impl Trait`, as rustc
/// orders them. Its lifetimes stay its own, and its call names the
/// explicit ones. `None` when the set doesn't fit its parameters, or an
/// `impl Trait` is anywhere but a whole parameter's type or what one
/// borrows.
fn at_own(binding: &Binding, set: &[(String, String)]) -> Option<Binding> {
    let types = set.iter().map(|(_, ty)| ty.as_str()).collect::<Vec<_>>();
    let list = binding
        .lifetimes
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .unwrap_or_default();
    let mut lifetimes = Vec::new();
    let mut explicit = Vec::new();
    for entry in entries(list) {
        if entry.starts_with('\'') {
            lifetimes.push(entry);
            continue;
        }
        let entry = entry.strip_prefix("const ").unwrap_or(entry);
        let name = entry.split([':', '=']).next()?.trim();
        explicit.push(name.to_owned());
    }
    let (named, rest) = (types.get(..explicit.len())?, &types[explicit.len()..]);
    let named = explicit
        .iter()
        .cloned()
        .zip(named.iter().map(|ty| (*ty).to_owned()))
        .collect::<Vec<_>>();
    let mut opaque = rest.iter();
    let mut parameters = Vec::new();
    let mut arguments = binding.arguments.clone();
    for (position, parameter) in binding.parameters.iter().enumerate() {
        let (argument, ty) = parameter.split_once(": ")?;
        // An `impl Trait` behind a borrow, as `editor: &impl Editor`, is
        // its set's type behind the same borrow.
        let bare = borrowed(ty);
        let ty = match bare.strip_prefix("impl ") {
            // A closure slot: a closure that captures, as every one the
            // class of closures holds does (`Slot::closure`), and never
            // returns, as nothing runs it. The member's bound gives its
            // types.
            Some(bound) if bare == ty && opaque.as_slice().first() == Some(&SLOT) => {
                opaque.next();
                let (path, rest) = bound.split_once('(')?;
                if !matches!(path.rsplit("::").next()?, "Fn" | "FnMut" | "FnOnce") {
                    return None;
                }
                let inputs = entries(&rest[..closed(rest)?]).len();
                *arguments.get_mut(position)? = format!(
                    "|{}| loop {{ let _held = {argument}; }}",
                    vec!["_"; inputs].join(", ")
                );
                parameters.push(format!("{argument}: u8"));
                continue;
            }
            Some(_) => format!("{}{}", &ty[..ty.len() - bare.len()], opaque.next()?),
            None if ty.contains("impl ") => return None,
            None => substituted(ty, &named),
        };
        parameters.push(format!("{argument}: {ty}"));
    }
    if opaque.next().is_some() || binding.output.contains("impl ") {
        return None;
    }
    let path = if explicit.is_empty() {
        binding.path.clone()
    } else {
        let types = named.iter().map(|(_, ty)| ty.as_str()).collect::<Vec<_>>();
        format!("{}::<{}>", binding.path, types.join(", "))
    };
    Some(Binding {
        lifetimes: if lifetimes.is_empty() {
            String::new()
        } else {
            format!("<{}>", lifetimes.join(", "))
        },
        parameters,
        output: substituted(&binding.output, &named),
        path,
        arguments,
        ..binding.clone()
    })
}

/// What the type `ty` borrows, through each borrow it starts with, or `ty`
/// itself.
fn borrowed(ty: &str) -> &str {
    let mut bare = ty;
    while let Some(rest) = bare.strip_prefix('&') {
        let rest = match rest.strip_prefix('\'') {
            Some(lifetime) => lifetime.split_once(' ').map_or(rest, |(_, rest)| rest),
            None => rest,
        };
        bare = rest.strip_prefix("mut ").unwrap_or(rest);
    }
    bare
}

/// Where the parenthesis that was open before `text` closes in it.
fn closed(text: &str) -> Option<usize> {
    let mut depth = 0_usize;
    text.bytes().position(|byte| match byte {
        b'(' => {
            depth += 1;
            false
        }
        b')' if depth == 0 => true,
        b')' => {
            depth -= 1;
            false
        }
        _ => false,
    })
}

/// The entries of a generic list's text, apart at its top-level commas.
fn entries(list: &str) -> Vec<&str> {
    let mut found = Vec::new();
    let mut depth = 0_usize;
    let mut start = 0;
    let bytes = list.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'<' | b'(' | b'[' => depth += 1,
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'>' | b')' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                found.push(list[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    let last = list[start..].trim();
    if !last.is_empty() {
        found.push(last);
    }
    found
}

/// `written` with each identifier that names a parameter of `arguments`
/// written as that parameter's type: a path's later segment, a lifetime
/// and a field are no parameter.
fn substituted(written: &str, arguments: &[(String, String)]) -> String {
    let bytes = written.as_bytes();
    let mut out = String::with_capacity(written.len());
    let mut at = 0;
    while at < bytes.len() {
        if !(bytes[at].is_ascii_alphabetic() || bytes[at] == b'_') {
            let character = written[at..].chars().next().unwrap_or(' ');
            out.push(character);
            at += character.len_utf8();
            continue;
        }
        let start = at;
        while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
            at += 1;
        }
        let word = &written[start..at];
        let before = &written[..start];
        let inner = before.ends_with("::") || before.ends_with('\'') || before.ends_with('.');
        match arguments.iter().find(|(parameter, _)| parameter == word) {
            Some((_, ty)) if !inner => out.push_str(ty),
            _ => out.push_str(word),
        }
    }
    out
}

/// Whether every parameter of the generic list `header` starts with is a
/// type parameter with a default, as `<T = f32>`: no lifetime, and no
/// parameter left to the program.
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
fn defaulted(text: &str, header: &[(Token<'_>, usize)]) -> bool {
    let Some(close) = closing(header, 0, b'<', b'>') else {
        return false;
    };
    let parameters = split(header, 1, close);
    !parameters.is_empty()
        && parameters.iter().all(|parameter| {
            let written = text[parameter.clone()].trim();
            !written.starts_with('\'') && written.contains('=')
        })
}

/// The traits of [`DERIVES`] the concrete struct or enum `item` derives.
fn derives_of(tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> Option<Vec<&'static str>> {
    let lifetimes = tokens[item.header.clone()]
        .first()
        .is_some_and(|(token, _)| *token == Token::Punct(b'<'));
    if item.generic || lifetimes {
        return None;
    }
    let derives = derived_traits(tokens, item);
    (!derives.is_empty()).then_some(derives)
}

/// The traits of [`DERIVES`] the attributes of `item` derive, whatever its
/// parameters.
fn derived_traits(tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> Vec<&'static str> {
    let attributes = tokens
        .iter()
        .filter(|(_, at)| item.bytes.contains(at))
        .take_while(|(token, _)| !matches!(token, Token::Ident("struct" | "enum", _)))
        .map(|(token, _)| *token)
        .collect::<Vec<_>>();
    let mut derives = Vec::new();
    let mut inside = false;
    for (index, token) in attributes.iter().enumerate() {
        match token {
            Token::Ident("derive", _) => inside = true,
            Token::Punct(b']') => inside = false,
            // The path's last segment names the trait: `std::default::Default`.
            Token::Ident(name, _)
                if inside && attributes.get(index + 1) != Some(&Token::Punct(b':')) =>
            {
                if let Some((derive, ..)) = DERIVES.iter().find(|(derive, ..)| derive == name) {
                    derives.push(*derive);
                }
            }
            _ => {}
        }
    }
    derives
}

/// Whether `written` names a raw pointer type (`*const T`, `*mut T`),
/// which a program can't write, so a function whose signature has one
/// binds nothing (D1120.4).
fn raw_pointer(written: &str) -> bool {
    polyglot::placed(written).windows(2).any(|pair| {
        matches!(
            (pair[0].0, pair[1].0),
            (Token::Punct(b'*'), Token::Ident("const" | "mut", _))
        )
    })
}

/// Whether `written` names a lifetime other than one of `own`, as
/// `&'static str` or `Cow<'b, str>` where `own` is `['a]`: a binding
/// declares only its type's own lifetimes. A trait object's `+ 'static`
/// bound names none, as the `Arc<dyn Fn() + Send + Sync + 'static>` of a
/// waker's field: it says what the object holds, which any type rawr
/// passes there meets.
fn foreign_lifetime(written: &str, own: &[&str]) -> bool {
    written.match_indices('\'').any(|(at, _)| {
        let rest = &written[at + 1..];
        let end = rest
            .find(|character: char| !(character.is_alphanumeric() || character == '_'))
            .unwrap_or(rest.len());
        let lifetime = &written[at..=at + end];
        let bound = written[..at].trim_end().ends_with('+');
        !(own.contains(&lifetime) || bound && lifetime == "'static")
    })
}

/// Whether rawr's check refuses `binding`'s output, a `&mut` it holds as
/// no `&mut` parameter's borrow, as iced_graphics' `(&mut Layer,
/// Transformation)` (`resolve::unsupported_mutable_output`).
fn refuses_output(binding: &Binding) -> bool {
    use rawr_runtime::item::type_ref::Type;
    if binding.output.is_empty() {
        return false;
    }
    let Some(output) = rawr_runtime::parser::item::type_of_text(&binding.output) else {
        return false;
    };
    let output = rawr_resolve::type_ref::shape(&output);
    let receiver = binding.parameters.iter().any(|parameter| {
        let ty = parameter
            .split_once(": ")
            .map_or(parameter.as_str(), |(_, ty)| ty);
        matches!(
            rawr_runtime::parser::item::type_of_text(ty),
            Some(Type::Reference { mutable: true, .. })
        )
    });
    rawr_resolve::unsupported_mutable_output(&output, receiver).is_some()
}

/// Whether the parameter `written`, `name: Type`, borrows for `'static`.
/// A `&'static str` doesn't: the adapter pins Rawr's string for as long
/// as the runner lives (#1146), as iced_core's `Font::new(name)` takes.
fn lends_for_static(written: &str) -> bool {
    let ty = written.split_once(": ").map_or(written, |(_, ty)| ty);
    let ty = ty.split_whitespace().collect::<String>();
    ty != "&'staticstr" && ty.contains("&'static")
}

/// The functions that bind those of `text`'s concrete items `wanted` names,
/// one per item, and the derives of its concrete types `wanted` names and
/// of those it names from elsewhere, `imported`. `wanted` names an item by
/// its name, and an impl's member as `impl#N::name`, `N` the impl's place
/// among the module's impls (`prepared`): a generic body of the crate
/// names each one, never the module as a whole (D1120.5).
/// Each generic impl of a prepared module at the instances the
/// configuration fixes, by its `impl#N`: each instance's parameters with
/// the types they take (D1130.2).
pub(crate) type Instances =
    std::collections::BTreeMap<String, std::collections::BTreeSet<Vec<(String, String)>>>;

#[cfg(test)]
pub(crate) fn functions(
    text: &str,
    imported: &[Derived],
    wanted: &dyn Fn(&str) -> bool,
    instances: &Instances,
) -> String {
    functions_left_out(text, imported, wanted, instances).0
}

/// [`functions`], with each binding they leave out (`LeftOut`).
pub(crate) fn functions_left_out(
    text: &str,
    imported: &[Derived],
    wanted: &dyn Fn(&str) -> bool,
    instances: &Instances,
) -> (String, LeftOut) {
    let tokens = polyglot::placed(text);
    let items = polyglot::module_items(text, &tokens);
    let mut bound = Bound::new(text, &tokens, &items);
    for (key, sets) in instances {
        if let Some(producer) = key.strip_prefix(OPAQUE) {
            bound.consumed.insert(
                producer.to_owned(),
                sets.iter()
                    .filter_map(|set| set.first().map(|(member, _)| member.clone()))
                    .collect(),
            );
        }
    }
    // The module's private types, which no other crate names (D1120.3):
    // nothing of theirs is bound, nor anything whose signature names one.
    let private = items
        .iter()
        .filter(|item| {
            matches!(item.keyword, "struct" | "enum" | "union" | "type" | "trait")
                && !public(&tokens, item)
        })
        .filter_map(|item| item.name)
        .collect::<Vec<_>>();
    let unnamed = |written: &str| {
        polyglot::placed(written)
            .iter()
            .any(|(token, _)| matches!(token, Token::Ident(name, _) if private.contains(name)))
    };
    let mut impls = 0_usize;
    for item in &items {
        if item.keyword == "impl" {
            impls += 1;
        }
        // A crate trait's object at each instance a prepared signature
        // fixes is called through its plan (D1121.6, D1130.2).
        if item.keyword == "trait"
            && let Some(name) = item.name
            && let Some(fixed) = instances.get(&format!("{DYN}{name}"))
        {
            let member = |method: &str| wanted(&format!("{DYN}{name}::{method}"));
            for arguments in fixed {
                bound.key = format!("{DYN}{name}");
                bound.dyn_methods(&tokens, item, name, arguments, &unnamed, &member);
            }
        }
        // A struct's or enum's structural rows (D1157.2): each public
        // field and variant of a concrete one the module binds, and each
        // touched member of a generic one at each fixed instance.
        if let (Some(name), "struct" | "enum") = (item.name, item.keyword)
            && public(&tokens, item)
        {
            let refused = instances
                .get(&format!("{REFUSED}{name}"))
                .map(|sets| {
                    sets.iter()
                        .filter_map(|set| set.first().map(|(member, _)| member.as_str()))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if !item.generic && wanted(name) {
                bound.structure(&tokens, item, (name, &unnamed), &[], None, &refused);
            }
            for set in instances
                .get(&format!("{TOUCH}{name}"))
                .into_iter()
                .flatten()
            {
                let Some(((MEMBER, member), arguments)) = set
                    .split_first()
                    .map(|((key, member), arguments)| ((key.as_str(), member), arguments))
                else {
                    continue;
                };
                // The path the build binds the type at, where the set
                // names one (`prepared::bound_at`).
                let path = arguments
                    .iter()
                    .find(|(key, _)| key == BOUND)
                    .map_or(name, |(_, path)| path.as_str());
                let arguments = arguments
                    .iter()
                    .filter(|(key, _)| key != BOUND)
                    .cloned()
                    .collect::<Vec<_>>();
                bound.structure(
                    &tokens,
                    item,
                    (path, &unnamed),
                    &arguments,
                    Some(member),
                    &refused,
                );
            }
        }
        // A generic seed type's derives at each instance the
        // configuration fixes (D1158.2): `Rectangle<f32>`'s `Default`.
        if let (Some(name), "struct" | "enum", true) = (item.name, item.keyword, item.generic)
            && public(&tokens, item)
            && let Some(sets) = instances.get(&format!("{DERIVED}{name}"))
        {
            let derives = derived_traits(&tokens, item);
            for set in sets.iter().filter(|set| !set.is_empty()) {
                // The type by the path the build binds it at, where the
                // set names one: the module's own name of a private
                // module's type reads through its registry, which holds
                // none of a generic type's derived members.
                let bound_path = set
                    .iter()
                    .find(|(key, _)| key == BOUND)
                    .map_or(name, |(_, path)| path.as_str());
                let arguments = set
                    .iter()
                    .filter(|(key, _)| key != BOUND)
                    .cloned()
                    .collect::<Vec<_>>();
                if let Some(ty) = Shape::of(text, &tokens, item)
                    .filter(|shape| {
                        !shape
                            .parameters
                            .iter()
                            .any(|parameter| parameter.starts_with('\''))
                    })
                    .and_then(|shape| instance_of(bound_path, &shape.parameters, &arguments))
                {
                    name.clone_into(&mut bound.key);
                    bound.derives(&Derived {
                        name: ty,
                        defined: None,
                        derives: derives.clone(),
                        impls: Vec::new(),
                        excluded: Vec::new(),
                    });
                }
            }
        }
        if item.generic {
            // A free generic function at each set of its own arguments a
            // recorded call fixes (D1157.2).
            if let (Some(name), "fn") = (item.name, item.keyword) {
                let key = format!("{CALLED}{name}");
                if wanted(&key)
                    && let Some(sets) = instances.get(&key)
                {
                    bound.key = key;
                    bound.called_function(&tokens, item, sets, &unnamed);
                }
            }
            // A generic impl at each instance the configuration fixes
            // binds as a concrete one does there (D1130.2).
            let at = impls.saturating_sub(1);
            if item.keyword == "impl"
                && let Some(fixed) = instances.get(&format!("impl#{at}"))
            {
                let member = |name: &str| wanted(&format!("impl#{at}::{name}"));
                for arguments in fixed {
                    bound.key = format!("impl#{at}");
                    bound.instance_methods(&tokens, item, arguments, &unnamed, &member, instances);
                }
            }
            continue;
        }
        let public = public(&tokens, item);
        let named = item.name.is_some_and(wanted);
        item.name.unwrap_or_default().clone_into(&mut bound.key);
        match item.keyword {
            "fn" if named => bound.function(&tokens, item, None, &unnamed),
            "static" if public && named => bound.static_item(&tokens, item, &unnamed),
            "const" if public && named => bound.constant(&tokens, item, None, &unnamed),
            "struct" | "enum" if public && named => {
                bound.declaration(item);
                if item.keyword == "struct" {
                    bound.literal(&tokens, item, &unnamed);
                }
            }
            "impl" => {
                let at = impls - 1;
                let member = |name: &str| wanted(&format!("impl#{at}::{name}"));
                bound.methods(&tokens, item, &unnamed, &member, &format!("impl#{at}::"));
                // Each member its trait provides that a record names
                // ([`PROVIDED`]), with the trait's declaration of it.
                let prefix = format!("{PROVIDED}impl#{at}::");
                let declared = instances
                    .iter()
                    .filter_map(|(key, sets)| {
                        let name = key.strip_prefix(&prefix)?;
                        Some((name.to_owned(), sets.first()?.clone()))
                    })
                    .filter(|(name, _)| member(name))
                    .collect::<Vec<_>>();
                bound.key = format!("impl#{at}::");
                bound.provided(&tokens, item, &unnamed, &declared);
                // Its generic members at each set of their own arguments a
                // recorded call fixes, as a generic impl's at its instance
                // (D1131.2, D1157.2): `Limits::width` at `Length`.
                if instances.contains_key(&format!("impl#{at}")) {
                    let recorded = |name: &str| {
                        member(name) && instances.contains_key(&format!("impl#{at}::{name}"))
                    };
                    bound.key = format!("impl#{at}");
                    bound.instance_methods(&tokens, item, &[], &unnamed, &recorded, instances);
                }
            }
            _ => {}
        }
        if let (Some(name), "struct" | "enum", true, true) =
            (item.name, item.keyword, public, named)
            && instances.contains_key(&format!("{DERIVED}{name}"))
            && let Some(derives) = derives_of(&tokens, item)
        {
            // The module's own trait impls are bound as its items.
            bound.derives(&Derived {
                name: name.to_owned(),
                defined: None,
                derives,
                impls: Vec::new(),
                excluded: Vec::new(),
            });
        }
    }
    // Each recorded call of a trait's member at a type no item of the
    // module's text declares, through the trait from the record alone.
    for (key, sets) in instances {
        let Some((name, member)) = key
            .strip_prefix(TRAITED)
            .and_then(|rest| rest.split_once("::"))
        else {
            continue;
        };
        if !wanted(key) {
            continue;
        }
        for set in sets {
            bound.traited(name, member, set);
        }
    }
    // Each recorded call of a member of a type's own impl at a type no item
    // of the module's text declares, by the type from the record alone.
    for (key, sets) in instances {
        let Some((name, member)) = key
            .strip_prefix(INHERENT)
            .and_then(|rest| rest.split_once("::"))
        else {
            continue;
        };
        if !wanted(key) {
            continue;
        }
        for set in sets {
            if let [(_, declaration)] = &set[..] {
                let arguments = [("Self".to_owned(), name.to_owned())];
                bound.recorded(name, name, member, declaration, &arguments);
            }
        }
    }
    for derived in imported {
        derived.name.clone_into(&mut bound.key);
        bound.derives(derived);
    }
    let (mut kept, mut left_out) = readable(&bound.written);
    left_out.splice(0..0, bound.left_out.take());
    if bound.classed {
        let _ = writeln!(kept, "\n#[allow(dead_code)]\nstruct {CLASS};");
    }
    (kept, left_out)
}

/// Each of `prepared`'s impl members of `text` (`impl#N::name`, as
/// [`functions`] names them) as the path through its type that rustc
/// resolves it by: `Ty::name` for `impl Ty { fn name }` and for `impl
/// Trait for Ty { fn name }`, so a demand reads that name of the type
/// (D1127.2), as a miss of it demands, and a prepared type's derived
/// members as `Ty::default`. A member of an impl whose type is no path, as
/// `&[u8]`, gives none.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn impl_members<'a>(text: &str, prepared: impl Iterator<Item = &'a str>) -> Vec<String> {
    let tokens = polyglot::placed(text);
    let items = polyglot::module_items(text, &tokens);
    let impls = items
        .iter()
        .filter(|item| item.keyword == "impl")
        .collect::<Vec<_>>();
    let owners = impls
        .iter()
        .map(|item| owner_path(&tokens[item.header.clone()]))
        .collect::<Vec<_>>();
    // An inherent method that isn't `pub` has no path another crate can
    // read, as iced_core's private `fn new` in `impl Receipt`: it runs
    // from its crate's source (D1197.2).
    let private = |at: usize, name: &str| {
        let item = impls[at];
        if tokens[item.header.clone()]
            .iter()
            .any(|(token, _)| matches!(token, Token::Ident("for", _)))
        {
            return false;
        }
        let body = &tokens[item.header.end + 1..item.end];
        polyglot::module_items(text, body)
            .iter()
            .any(|method| method.name == Some(name) && !public(body, method))
    };
    // A trait impl's member through its trait too, where the module names
    // the trait by a path of its own crate: a type of another crate, as
    // font_types' `GlyphId` of read_fonts' `impl Domain for GlyphId`,
    // brings no impl of this crate's trait when demanded, and the trait
    // brings its impls' headers (D1127.2).
    let traits = impls
        .iter()
        .map(|item| {
            let path = trait_path(&tokens[item.header.clone()])?;
            let first = path.split("::").next()?;
            let own = matches!(first, "crate" | "super" | "self")
                || items
                    .iter()
                    .any(|item| item.keyword == "trait" && item.name == Some(first));
            own.then_some(path)
        })
        .collect::<Vec<_>>();
    let prepared = prepared.collect::<Vec<_>>();
    // A recorded trait or inherent call at a type no item declares,
    // `Ty::member`.
    let traited = prepared
        .iter()
        .filter_map(|name| {
            name.strip_prefix(TRAITED)
                .or_else(|| name.strip_prefix(INHERENT))
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut members = prepared
        .iter()
        .flat_map(|member| {
            let Some((at, name)) = member
                .strip_prefix("impl#")
                .and_then(|rest| rest.split_once("::"))
                .and_then(|(at, name)| Some((at.parse::<usize>().ok()?, name)))
            else {
                return Vec::new();
            };
            let owner = owners
                .get(at)
                .and_then(Option::as_deref)
                .filter(|_| !private(at, name))
                .map(|owner| format!("{owner}::{name}"));
            let through = traits
                .get(at)
                .and_then(Option::as_deref)
                .map(|path| format!("{path}::{name}"));
            // `from` of a std `From<X>` impl for a primitive is `X`'s
            // `into`, as rustc's `Into` comes from `From`: iced_core's
            // `impl From<Pixels> for f32` gives `Pixels::into`, which a
            // from-source `f32::from(pixels)` reads.
            let converted = (name == "from")
                .then(|| converted_from(&tokens[impls[at].header.clone()]))
                .flatten()
                .map(|source| format!("{source}::into"));
            owner.into_iter().chain(through).chain(converted).collect()
        })
        .collect::<Vec<_>>();
    // A prepared type's derived members, which its bindings call through
    // their traits (`DERIVES`), as `<Ty as Default>::default()`.
    for item in &items {
        let (Some(name), "struct" | "enum") = (item.name, item.keyword) else {
            continue;
        };
        if !prepared.contains(&name) || !public(&tokens, item) {
            continue;
        }
        for derive in derives_of(&tokens, item).unwrap_or_default() {
            let method = DERIVES
                .iter()
                .find(|(written, ..)| *written == derive)
                .and_then(|(_, _, call)| call.split_once(">::"))
                .and_then(|(_, call)| call.split_once('('));
            if let Some((method, _)) = method {
                members.push(format!("{name}::{method}"));
            }
        }
    }
    members.extend(traited);
    members
}

/// The type `X` of the impl whose header is `header`, where the impl is
/// std's `From<X>` for a primitive and `X` is a path with no arguments:
/// `Pixels` of `impl From<Pixels> for f32`. The orphan rule puts such an
/// impl in `X`'s crate.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn converted_from(header: &[(Token<'_>, usize)]) -> Option<String> {
    if header
        .first()
        .is_some_and(|(token, _)| *token == Token::Punct(b'<'))
    {
        return None;
    }
    let owner = owner_path(header)?;
    if !PRIMITIVES.contains(&owner.as_str()) {
        return None;
    }
    let trait_path = trait_path(header)?;
    if !matches!(
        trait_path.as_str(),
        "From" | "core::convert::From" | "std::convert::From"
    ) {
        return None;
    }
    let open = header
        .iter()
        .position(|(token, _)| *token == Token::Punct(b'<'))?;
    let mut source = String::new();
    for (token, _) in &header[open + 1..] {
        match token {
            Token::Ident(name, _) => source.push_str(name),
            Token::Punct(b':') => source.push(':'),
            Token::Punct(b'>') => break,
            _ => return None,
        }
    }
    let first = source.split("::").next()?;
    (!source.is_empty() && !source.ends_with(':') && !PRIMITIVES.contains(&first)).then_some(source)
}

/// The path of the trait the impl whose header is `header` implements
/// (`a::Trait` of `impl<T> a::Trait<T> for Ty`), or `None` for an
/// inherent impl.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn trait_path(header: &[(Token<'_>, usize)]) -> Option<String> {
    let mut rest = header;
    // The impl's own parameters.
    if rest
        .first()
        .is_some_and(|(token, _)| *token == Token::Punct(b'<'))
    {
        let mut depth = 0_usize;
        let close = rest.iter().position(|(token, _)| {
            match token {
                Token::Punct(b'<') => depth += 1,
                Token::Punct(b'>') => depth = depth.saturating_sub(1),
                _ => {}
            }
            depth == 0
        })?;
        rest = &rest[close + 1..];
    }
    let end = rest
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident("for", _)))?;
    let mut path = String::new();
    for (token, _) in &rest[..end] {
        match token {
            Token::Punct(b'!') => return None,
            Token::Ident(name, _) => path.push_str(name),
            Token::Punct(b':') => path.push(':'),
            _ => break,
        }
    }
    (!path.is_empty() && !path.ends_with(':')).then_some(path)
}

/// The type path the impl whose header is `header` is for (`a::Ty` of
/// `impl<'a> Trait for a::Ty<'a>`), or `None` for a type that is no path,
/// as `dyn Any` or `&[u8]`.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn owner_path(header: &[(Token<'_>, usize)]) -> Option<String> {
    let mut rest = header;
    // The impl's own parameters.
    if rest
        .first()
        .is_some_and(|(token, _)| *token == Token::Punct(b'<'))
    {
        let mut depth = 0_usize;
        let mut arrow = false;
        let close = rest.iter().position(|(token, _)| {
            match token {
                Token::Punct(b'<') => depth += 1,
                // The `>` of `->` closes nothing.
                Token::Punct(b'>') if !arrow => depth = depth.saturating_sub(1),
                _ => {}
            }
            arrow = *token == Token::Punct(b'-');
            depth == 0
        })?;
        rest = &rest[close + 1..];
    }
    let end = rest
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident("where", _)))
        .unwrap_or(rest.len());
    let rest = &rest[..end];
    // A trait impl's type comes after its `for`.
    let rest = rest
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident("for", _)))
        .map_or(rest, |at| &rest[at + 1..]);
    let mut path = String::new();
    for (token, _) in rest {
        match token {
            Token::Ident("dyn" | "impl", _) => return None,
            Token::Ident(name, _) => path.push_str(name),
            Token::Punct(b':') => path.push(':'),
            _ => break,
        }
    }
    (!path.is_empty() && !path.ends_with(':')).then_some(path)
}

/// The item the binding function that holds byte `at` of `text`, a
/// prepared module's program text, binds (`functions`). `None` when `at`
/// is in no binding.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn bound_item(text: &str, at: usize) -> Option<&str> {
    let start = text.get(..at)?.rfind(BINDS)? + BINDS.len();
    let line = &text[start..];
    let key = &line[..line.find('\n')?];
    // A binding ends where the next one's attribute starts.
    let end = text[start..]
        .find("\n#[allow(dead_code)]\n")
        .map_or(text.len(), |end| start + end);
    (at < end).then_some(key)
}

/// The items of the binding functions of `text`, a prepared module's
/// program text, that write the identifier `name` (`functions`).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn items_writing<'t>(text: &'t str, name: &str) -> Vec<&'t str> {
    let mut items = Vec::new();
    for (at, _) in text.match_indices(BINDS) {
        let start = at + BINDS.len();
        let Some(key) = text[start..]
            .find('\n')
            .map(|end| &text[start..start + end])
        else {
            continue;
        };
        let end = text[start..]
            .find("\n#[allow(dead_code)]\n")
            .map_or(text.len(), |end| start + end);
        let body = &text[start + key.len()..end];
        let writes = polyglot::placed(body)
            .iter()
            .any(|(token, _)| matches!(token, Token::Ident(written, _) if *written == name));
        if writes && !items.contains(&key) {
            items.push(key);
        }
    }
    items
}

/// Each binding of `written` rawr's parser reads, one function apiece: a
/// binding whose signature names a type the parser can't read binds
/// nothing, and the module's other bindings stay (D1120.4).
fn readable(written: &str) -> (String, LeftOut) {
    const START: &str = "\n#[allow(dead_code)]\n";
    let engine = rawr_runtime::Engine::new_raw();
    let mut kept = String::with_capacity(written.len());
    let mut left_out = LeftOut::new();
    let mut rest = written;
    while !rest.is_empty() {
        let end = rest[1..].find(START).map_or(rest.len(), |at| at + 1);
        let (binding, after) = rest.split_at(end);
        match engine.parse_unit(binding) {
            Ok(_) => kept.push_str(binding),
            Err(error) => {
                if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
                    eprintln!("rawr: a binding is left out: {error}: {}", binding.trim());
                }
                let key = binding
                    .find(BINDS)
                    .and_then(|at| binding[at + BINDS.len()..].lines().next())
                    .unwrap_or_default();
                left_out.push((key.trim().to_owned(), error.to_string()));
            }
        }
        rest = after;
    }
    (kept, left_out)
}

/// `declared` without its comments, line and block, doc comments among
/// them, each a space: a declaration's fields hold no string a comment's
/// marks could be part of.
fn uncommented(declared: &str) -> String {
    let mut kept = String::with_capacity(declared.len());
    let mut rest = declared;
    loop {
        let line = rest.find("//");
        let block = rest.find("/*");
        match (line, block) {
            (Some(at), block) if block.is_none_or(|block| at < block) => {
                kept.push_str(&rest[..at]);
                kept.push(' ');
                rest = rest[at..].find('\n').map_or("", |end| &rest[at + end..]);
            }
            (_, Some(at)) => {
                kept.push_str(&rest[..at]);
                kept.push(' ');
                rest = rest[at + 2..]
                    .find("*/")
                    .map_or("", |end| &rest[at + 2 + end + 2..]);
            }
            _ => {
                kept.push_str(rest);
                return kept;
            }
        }
    }
}

/// The index of `item`'s first token in `tokens`.
pub(super) fn first(tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> usize {
    tokens.partition_point(|(_, at)| *at < item.bytes.start)
}

/// The index of the `]` that closes the attribute whose `#` is at `index`.
pub(super) fn attribute_close(tokens: &[(Token<'_>, usize)], index: usize) -> Option<usize> {
    let mut depth = 0_usize;
    for (at, (token, _)) in tokens.iter().enumerate().skip(index + 1) {
        match token {
            Token::Punct(b'[') => depth += 1,
            Token::Punct(b']') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            Token::Punct(b'!') if depth == 0 => {}
            _ if depth == 0 => return None,
            _ => {}
        }
    }
    None
}

/// Whether `item` is declared `pub`, which other crates may name where
/// its module is public: `pub(crate)`, `pub(super)` and `pub(in ..)` are
/// not.
pub(crate) fn public(tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> bool {
    let mut index = first(tokens, item);
    while let Some((Token::Punct(b'#'), _)) = tokens.get(index) {
        let Some(close) = attribute_close(tokens, index) else {
            return false;
        };
        index = close + 1;
    }
    matches!(tokens.get(index), Some((Token::Ident("pub", _), _)))
        && !matches!(tokens.get(index + 1), Some((Token::Punct(b'('), _)))
}

/// Whether the concrete function `item` gives an `impl Trait`, a type
/// no program names: rustc compiles it once in its crate, and a program
/// calls the members of what it gives through its plan (D1131.3).
fn returns_opaque(tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> bool {
    !item.generic
        && tokens[item.header.clone()]
            .iter()
            .any(|(token, _)| matches!(token, Token::Ident("impl", _)))
}

/// `name` as an identifier is written: raw when it is a keyword, as
/// zerocopy's `mod r#ref;` and naga's `fn r#loop`.
pub(super) fn spelled(name: &str) -> String {
    const KEYWORDS: [&str; 48] = [
        "abstract", "as", "async", "await", "become", "box", "break", "const", "continue", "do",
        "dyn", "else", "enum", "extern", "false", "final", "fn", "for", "gen", "if", "impl", "in",
        "let", "loop", "macro", "match", "mod", "move", "mut", "override", "priv", "pub", "ref",
        "return", "static", "struct", "trait", "true", "try", "type", "typeof", "unsafe",
        "unsized", "use", "virtual", "where", "while", "yield",
    ];
    if KEYWORDS.contains(&name) {
        format!("r#{name}")
    } else {
        name.to_owned()
    }
}

/// The binding of the provided member `name` of the trait impl
/// `qualified` for `ty`, at its trait's `declaration` with `arguments` for
/// `Self` and the trait's parameters: `fn le(&self, other: &Rhs) -> bool`
/// of `<Level as PartialOrd<LevelFilter>>` takes `&Level` and
/// `&LevelFilter`. `None` for a declaration that names a lifetime or a
/// projection through `Self`, or isn't a function's.
fn provided_binding(
    declaration: &str,
    qualified: &str,
    name: &str,
    ty: &str,
    arguments: &[(String, String)],
) -> Option<Binding> {
    if declaration.contains('\'') || declaration.contains("Self::") {
        return None;
    }
    let declaration = declaration.split(" where ").next()?;
    let open = declaration.find('(')?;
    let mut depth = 0_usize;
    let mut close = None;
    for (at, byte) in declaration.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' | b'<' => depth += 1,
            b'>' if at > 0 && declaration.as_bytes()[at - 1] == b'-' => {}
            b')' | b']' | b'>' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    close = Some(at);
                    break;
                }
            }
            _ => {}
        }
    }
    let close = close?;
    let mut parameters = Vec::new();
    let mut called = Vec::new();
    let mut receiver = None;
    for (at, parameter) in entries(&declaration[open + 1..close])
        .into_iter()
        .enumerate()
    {
        let local = format!("__a{at}");
        let written = match parameter.split_whitespace().collect::<Vec<_>>()[..] {
            ["self"] | ["mut", "self"] => {
                receiver = Some("");
                ty.to_owned()
            }
            ["&self"] | ["&", "self"] => {
                receiver = Some("&");
                format!("&{ty}")
            }
            ["&mut", "self"] | ["&", "mut", "self"] => {
                receiver = Some("&mut ");
                format!("&mut {ty}")
            }
            _ => {
                let (_, written) = parameter.split_once(':')?;
                substituted(written.trim(), arguments)
            }
        };
        parameters.push(format!("{local}: {written}"));
        called.push(local);
    }
    let output = declaration[close + 1..]
        .trim()
        .strip_prefix("->")
        .map_or_else(String::new, |output| substituted(output.trim(), arguments));
    Some(Binding {
        lifetimes: String::new(),
        parameters,
        output,
        discarded: false,
        path: format!("{qualified}::{name}"),
        arguments: called,
        receiver,
    })
}

/// How an impl's method is called: through its owner, or its trait.
struct Owner {
    /// The type the impl is for, as written.
    ty: String,
    /// `<Ty as Trait>`, for a trait impl.
    qualified: Option<String>,
    /// The associated types the impl gives: each name, its lifetime
    /// parameters and its value, as `type Class<'a> = StyleFn<'a, Self>;`.
    associated: Vec<Associated>,
}

impl Owner {
    /// Whether the impl is of `Drop`.
    fn drops(&self) -> bool {
        self.qualified.as_deref().is_some_and(|qualified| {
            qualified
                .strip_suffix('>')
                .and_then(|qualified| qualified.rsplit(" as ").next())
                .is_some_and(|path| path.rsplit("::").next() == Some("Drop"))
        })
    }
}

/// An associated type a concrete impl gives (`Owner::associated`).
struct Associated {
    name: String,
    parameters: Vec<String>,
    value: String,
}

/// The binding functions written so far.
struct Bound<'t> {
    text: &'t str,
    written: String,
    count: usize,
    /// The prepared item the bindings being written bind: its name, or
    /// `impl#N::member` for an impl's member.
    key: String,
    /// The projections the module's concrete trait impls normalize.
    projections: projected::Projections,
    /// By its producer's key, the members the crates' recorded calls make
    /// on the opaque type a concrete function gives (D1131.3), which a
    /// binding calls on the producer's value.
    consumed: std::collections::BTreeMap<String, Vec<String>>,
    /// The lifetime parameters of the impl whose methods are being bound,
    /// when it declares only lifetimes (`impl<'a> Layout<'a>`): each
    /// binding declares them before its own. Such an impl binds only its
    /// opaque plans' calls.
    impl_lifetimes: Option<String>,
    /// Each binding left out, by its item's key, with why (`LeftOut`).
    left_out: std::cell::RefCell<LeftOut>,
    /// Whether a binding names [`CLASS`], which the bindings then declare.
    classed: bool,
}

/// Each binding a module's bindings leave out, by the key of the item it
/// binds, with why: the configuration's refusals keep them, so a later
/// miss of the item can say why (#2698).
pub(crate) type LeftOut = Vec<(String, String)>;

impl<'t> Bound<'t> {
    /// The bindings of `text`, whose tokens are `tokens` and whose module
    /// items are `items`, with none written yet.
    fn new(text: &'t str, tokens: &[(Token<'_>, usize)], items: &[ModuleItem<'_>]) -> Self {
        let mut bound = Self {
            text,
            written: String::new(),
            count: 0,
            key: String::new(),
            projections: projected::Projections::default(),
            consumed: std::collections::BTreeMap::new(),
            impl_lifetimes: None,
            left_out: std::cell::RefCell::default(),
            classed: false,
        };
        bound.projections = projected::Projections::of(&bound, tokens, items);
        bound
    }
}

impl Bound<'_> {
    /// `text` of `range`, with `Self` written as the owner.
    fn spelled(&self, range: Range<usize>, owner: Option<&Owner>) -> String {
        let written = self.normalized(range, owner);
        let Some(owner) = owner else {
            return written;
        };
        let associated = owner.qualified.as_deref().unwrap_or(&owner.ty);
        written
            .replace("Self::", &format!("{associated}::"))
            .replace("Self", &owner.ty)
    }

    /// `text` of `range` with each `Self::Name<..>` the impl gives a value
    /// of written as that value at its arguments, as rustc normalizes a
    /// projection on a concrete impl: `&Self::Class<'_>` of an impl whose
    /// `type Class<'a> = StyleFn<'a, Self>` is `&StyleFn<'_, Self>`. A
    /// `Self::` the impl gives no value of is left as it is.
    fn normalized(&self, range: Range<usize>, owner: Option<&Owner>) -> String {
        // A comment is no part of what it is written beside, as exr's
        // `-> Result<(usize, usize)> // return frequency max min range`.
        let mut written = uncommented(&self.text[range]);
        let Some(owner) = owner else {
            return written;
        };
        for associated in &owner.associated {
            let projection = format!("Self::{}", associated.name);
            let mut at = 0;
            while let Some(found) = written[at..].find(&projection) {
                let start = at + found;
                let mut end = start + projection.len();
                if written[end..]
                    .chars()
                    .next()
                    .is_some_and(|next| next.is_alphanumeric() || next == '_')
                {
                    at = end;
                    continue;
                }
                let mut arguments = Vec::new();
                if written[end..].starts_with('<') {
                    let Some(close) = matching_angle(&written[end..]) else {
                        break;
                    };
                    arguments = written[end + 1..end + close]
                        .split(',')
                        .map(|argument| argument.trim().to_owned())
                        .collect();
                    end += close + 1;
                }
                let mut value = associated.value.clone();
                for (parameter, argument) in associated.parameters.iter().zip(&arguments) {
                    value = value.replace(parameter.as_str(), argument);
                }
                written.replace_range(start..end, &value);
                at = start + value.len();
            }
        }
        self.projections.normalize(&mut written);
        written
    }

    /// A call of each derived method of `derived`.
    fn derives(&mut self, derived: &Derived) {
        for derive in &derived.derives {
            let Some((_, signature, call)) = DERIVES.iter().find(|(name, ..)| name == derive)
            else {
                continue;
            };
            TRAIT_MEMBERS.fetch_add(1, Ordering::Relaxed);
            let binding = self.next_name();
            let signature = signature.replace("{}", &derived.name);
            let call = call.replace("{}", &derived.name);
            let opening = self.opening();
            let _ = writeln!(
                self.written,
                "{opening}fn {binding}{signature} {{\n    {call}\n}}"
            );
        }
        for binding in &derived.impls {
            self.write(binding);
        }
    }

    /// A use of the type `item`'s declaration, which a generic body that
    /// holds a value of it needs (D1120.5). Its lifetimes are elided.
    fn declaration(&mut self, item: &ModuleItem<'_>) {
        let Some(name) = item.name else {
            return;
        };
        let binding = self.next_name();
        let opening = self.opening();
        let _ = writeln!(
            self.written,
            "{opening}fn {binding}(value: &{name}) {{\n    let _: &{name} = value;\n}}"
        );
    }

    /// The attribute and the line that open a binding function: the
    /// line names the item it binds ([`BINDS`]), which a check's failure
    /// inside the binding refuses (D1120.4).
    fn opening(&self) -> String {
        format!("\n#[allow(dead_code)]\n{BINDS}{}\n", self.key)
    }

    fn next_name(&mut self) -> String {
        self.count += 1;
        WRITTEN.fetch_add(1, Ordering::Relaxed);
        format!("{BINDING}{}", self.count)
    }

    /// The next binding's name, for a structural row (D1157.2).
    fn structural_name(&mut self) -> String {
        STRUCTURAL.fetch_add(1, Ordering::Relaxed);
        self.next_name()
    }

    /// A call of the function `item`, a method of `owner` when given.
    /// One whose signature `unnamed` finds a name in is left out: its
    /// type is the module's private one, and so is a method that isn't
    /// `pub`: no other crate can call it, and it runs from its crate's
    /// source (D1197.2).
    fn function(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        owner: Option<&Owner>,
        unnamed: &dyn Fn(&str) -> bool,
    ) {
        if returns_opaque(tokens, item) {
            self.consumers(tokens, item, owner, unnamed);
            return;
        }
        let Some(binding) = self.binding(tokens, item, owner) else {
            return;
        };
        let signature = format!("{} {}", binding.parameters.join(", "), binding.output);
        if unnamed(&signature) {
            return;
        }
        // The runner lends a program's value for one call, so no input it
        // gives can be borrowed for `'static`, as `From<&'static [u8]>`'s.
        if binding
            .parameters
            .iter()
            .any(|parameter| lends_for_static(parameter))
        {
            return;
        }
        if owner.is_some_and(|owner| owner.qualified.is_none()) && !public(tokens, item) {
            return;
        }
        self.write(&binding);
    }

    /// A call of the free generic function `item` at each set of its own
    /// arguments of `sets`, as rustc instantiates it there (D1157.2). A
    /// tuple it borrows may hold `'static` borrows, as log's `&(&str,
    /// &'static str, &'static Location)`: the adapter copies those into
    /// the call and the crate borrows the copy for good (#1560). One that
    /// takes a `'static` borrow itself binds nothing, as [`Self::function`].
    fn called_function(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        sets: &std::collections::BTreeSet<Vec<(String, String)>>,
        unnamed: &dyn Fn(&str) -> bool,
    ) {
        if !public(tokens, item) || returns_opaque(tokens, item) {
            return;
        }
        let Some(binding) = self.binding(tokens, item, None) else {
            return;
        };
        for binding in sets.iter().filter_map(|set| at_own(&binding, set)) {
            let signature = format!("{} {}", binding.parameters.join(", "), binding.output);
            if unnamed(&signature)
                || binding.parameters.iter().any(|parameter| {
                    parameter
                        .split_once(": ")
                        .map_or(parameter.as_str(), |(_, ty)| ty)
                        .trim_start()
                        .starts_with("&'static")
                })
            {
                continue;
            }
            self.write(&binding);
        }
    }

    /// A call of the method `item` of a trait impl for `owner`, a type at
    /// the impl's lifetimes, at those lifetimes, as rustc instantiates it:
    /// unicode_segmentation's `impl<'a> Iterator for Graphemes<'a>` binds
    /// `next` as `fn<'a>(&mut Graphemes<'a>) -> Option<&'a str>`. A value
    /// rawr holds is held at `'static` (D558.2), so the binding is called
    /// at `'static` there. One whose output borrows its receiver or names
    /// another lifetime but `'static`, or whose other inputs name one, binds
    /// nothing: its adapter would hold a borrow of a value lent for one
    /// call, as log's `Record<'a>::metadata` gives `&Metadata<'a>` (E0597).
    fn lifetime_member(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        owner: &Owner,
        unnamed: &dyn Fn(&str) -> bool,
    ) {
        if returns_opaque(tokens, item) {
            self.consumers(tokens, item, Some(owner), unnamed);
            return;
        }
        let Some(binding) = self.binding(tokens, item, Some(owner)) else {
            return;
        };
        let declared = self.impl_lifetimes.clone().unwrap_or_default();
        let own = declared
            .split(',')
            .map(str::trim)
            .chain(["'static"])
            .collect::<Vec<_>>();
        let inputs = match binding.receiver {
            Some(_) => binding.parameters.get(1..).unwrap_or_default(),
            None => &binding.parameters[..],
        };
        if binding.output.contains(SELF_LIFETIME)
            || foreign_lifetime(&binding.output, &own)
            || inputs.iter().any(|input| input.contains('\''))
        {
            return;
        }
        let signature = format!("{} {}", binding.parameters.join(", "), binding.output);
        if unnamed(&signature) {
            return;
        }
        self.write(&binding);
    }

    /// A call of each member a recorded call makes on the opaque type
    /// the concrete function `item` gives (D1131.3), on the value it
    /// gives. Its plan's members are keyed by the item's key.
    fn consumers(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        owner: Option<&Owner>,
        unnamed: &dyn Fn(&str) -> bool,
    ) {
        let Some(members) = self.consumed.get(&self.key).cloned() else {
            return;
        };
        if !returns_opaque(tokens, item) {
            return;
        }
        let Some(binding) = self.binding(tokens, item, owner) else {
            return;
        };
        if unnamed(&binding.parameters.join(", "))
            || binding
                .parameters
                .iter()
                .any(|parameter| lends_for_static(parameter))
        {
            return;
        }
        for member in members {
            self.write_consumer(&binding, &member);
        }
    }

    /// The binding function that calls `member` on the value `binding`'s
    /// call gives, an opaque type's, and drops what it gives: its plan's
    /// call, which no program can write the opaque type's name for. The
    /// call is a statement of its own, never a `let`: what it gives may
    /// borrow a slice the producer keeps lent, as iced's `Layout::iter_mut
    /// (..).next()` gives a `&mut Tree`, which rawr holds only for the
    /// statement's frame (#2698).
    fn write_consumer(&mut self, binding: &Binding, member: &str) {
        if raw_pointer(&binding.parameters.join(", ")) {
            return;
        }
        OPAQUE_CALLS.fetch_add(1, Ordering::Relaxed);
        let name = self.next_name();
        let opening = self.opening();
        let _ = writeln!(
            self.written,
            "{opening}fn {name}{}({}) {{\n    {}({}).{}();\n}}",
            binding.lifetimes,
            binding.parameters.join(", "),
            binding.path,
            binding.arguments.join(", "),
            spelled(member),
        );
    }

    /// The binding function of `binding`, named next.
    fn write(&mut self, binding: &Binding) {
        // A raw pointer is no type a program writes, so a binding whose
        // signature has one binds nothing, whatever it binds (D1120.4).
        if raw_pointer(&format!(
            "{} {}",
            binding.parameters.join(", "),
            binding.output
        )) {
            return;
        }
        // Nor does one whose output holds a `&mut` rawr's check can't take:
        // the check refused it, and the program prepared again (D1156.4).
        if refuses_output(binding) {
            return;
        }
        if binding.path.starts_with('<') {
            TRAIT_MEMBERS.fetch_add(1, Ordering::Relaxed);
        } else if binding.path.contains('<') {
            INSTANCES.fetch_add(1, Ordering::Relaxed);
        }
        let name = self.next_name();
        let output = if binding.output.is_empty() {
            String::new()
        } else {
            format!(" -> {}", binding.output)
        };
        let discard = if binding.discarded { "let _ = " } else { "" };
        let end = if binding.discarded { ";" } else { "" };
        let opening = self.opening();
        let _ = writeln!(
            self.written,
            "{opening}fn {name}{}({}){output} {{\n    {discard}{}({}){end}\n}}",
            binding.lifetimes,
            binding.parameters.join(", "),
            binding.path,
            binding.arguments.join(", "),
        );
    }

    /// The binding of the function `item`, a method of `owner` when given:
    /// `None` for one that isn't called as written.
    fn binding(
        &self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        owner: Option<&Owner>,
    ) -> Option<Binding> {
        let name = item.name?;
        let header = &tokens[item.header.clone()];
        // Only a safe, synchronous function is called as written.
        let qualified = tokens.iter().any(|(token, at)| {
            item.bytes.contains(at)
                && *at < header.first().map_or(0, |(_, at)| *at)
                && matches!(token, Token::Ident("unsafe" | "async" | "extern", _))
        });
        if qualified || header.is_empty() {
            return None;
        }
        // The lifetimes it has, and its parameters' list.
        let (lifetimes, open) = match header.first() {
            Some((Token::Punct(b'<'), start)) => {
                let close = closing(header, 0, b'<', b'>')?;
                (self.text[*start..header[close].1 + 1].to_owned(), close + 1)
            }
            _ => (String::new(), 0),
        };
        if header.get(open).map(|(token, _)| *token) != Some(Token::Punct(b'(')) {
            return None;
        }
        let close = closing(header, open, b'(', b')')?;
        let output_start = header[close].1 + 1;
        let output_end = header
            .iter()
            .skip(close + 1)
            .find(|(token, _)| matches!(token, Token::Ident("where", _)))
            .map_or_else(|| tokens[item.header.end].1, |(_, at)| *at);
        let output = self.spelled(output_start..output_end, owner);
        let output = output.trim().trim_start_matches("->").trim();
        // An output that names one of `Self`'s associated types, as a
        // catalog's `default<'a>() -> Self::Class<'a>`, is spelled through
        // a projection rawr can't name in a signature yet: the call is
        // made and its value dropped, which binds the item all the same.
        let raw = self.normalized(output_start..output_end, owner);
        let discarded = raw.contains("Self::");
        let output = if discarded { "" } else { output };
        let mut parameters = Vec::new();
        let mut arguments = Vec::new();
        let mut taken = None;
        // Whether the receiver is borrowed at an elided lifetime, which an
        // elided lifetime of the output is, as rustc reads a method.
        let mut self_elided = false;
        for parameter in split(header, open + 1, close) {
            let mut parameter = parameter;
            let mut written = self.text[parameter.clone()].trim();
            // A parameter's `#[cfg(..)]`s are read at the target, as rustc
            // reads them: of async-io's `#[cfg(unix)] fd: BorrowedFd<'_>` and
            // `#[cfg(windows)] fd: BorrowedSocket<'_>`, the one that holds is
            // the binding's, and the other is no parameter. One a crate's
            // copy can't settle, as a feature's, leaves the function out.
            // The split leaves a part's first `#` out, so its attributes
            // start at the `[` after it, where a slice pattern starts at
            // one too.
            if self.text[..parameter.start].trim_end().ends_with('#') {
                let attributed = format!("#{written}");
                let Some((held, rest)) = polyglot::parameter_cfg(&attributed) else {
                    let reason = format!(
                        "`{name}`'s parameter `#{written}` has an attribute a crate's copy \
                         can't settle"
                    );
                    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
                        eprintln!("rawr: a binding is left out: {reason}");
                    }
                    self.left_out.borrow_mut().push((self.key.clone(), reason));
                    return None;
                };
                if !held {
                    continue;
                }
                let base = &self.text[parameter.clone()];
                let lead = base.len() - base.trim_start().len();
                parameter = parameter.start + lead + written.len() - rest.len()..parameter.end;
                written = self.text[parameter.clone()].trim();
            }
            let receiver = written
                .trim_start_matches('&')
                .trim_start_matches("mut ")
                .trim();
            let receiver = receiver.strip_prefix('\'').map_or(receiver, |rest| {
                rest.split_once(' ').map_or("", |(_, self_)| self_.trim())
            });
            let argument = format!("__a{}", arguments.len());
            if receiver == "self" || receiver == "mut self" {
                let owner = owner?;
                // `&'a mut self` keeps its lifetime, which the method's
                // other inputs and its output may share.
                let (borrow, lifetime) = match written.strip_prefix('&') {
                    Some(rest) => {
                        let rest = rest.trim_start();
                        let (lifetime, rest) = match rest.strip_prefix('\'') {
                            Some(named) => {
                                let (name, rest) = named.split_once(' ').unwrap_or((named, ""));
                                (format!("'{name} "), rest.trim_start())
                            }
                            None => (String::new(), rest),
                        };
                        let borrow = if rest.starts_with("mut") {
                            "&mut "
                        } else {
                            "&"
                        };
                        (borrow, lifetime)
                    }
                    None => ("", String::new()),
                };
                self_elided = !borrow.is_empty() && lifetime.is_empty();
                let ty = match borrow {
                    "" => owner.ty.clone(),
                    _ => format!("&{lifetime}{}{}", &borrow[1..], owner.ty),
                };
                parameters.push(format!("{argument}: {ty}"));
                taken = Some(borrow);
            } else {
                let colon = top_colon(&self.text[parameter.clone()])?;
                // A parameter of one of `Self`'s associated types has no
                // spelling a binding's signature can hold yet.
                if self.normalized(parameter.clone(), owner).contains("Self::") {
                    return None;
                }
                let ty = self.spelled(parameter.start + colon + 1..parameter.end, owner);
                parameters.push(format!("{argument}: {}", ty.trim()));
            }
            arguments.push(argument);
        }
        let path = match owner {
            Some(Owner {
                qualified: Some(qualified),
                ..
            }) => format!("{qualified}::{}", spelled(name)),
            // A type at its lifetimes is called by its path alone.
            Some(owner) if self.impl_lifetimes.is_some() => {
                let path = owner
                    .ty
                    .split_once('<')
                    .map_or(&owner.ty[..], |(path, _)| path);
                format!("{}::{}", path.trim(), spelled(name))
            }
            Some(owner) => format!("{}::{}", turbofished(&owner.ty), spelled(name)),
            None => spelled(name),
        };
        // The impl's lifetimes come before the method's own.
        let lifetimes = match (&self.impl_lifetimes, lifetimes.strip_prefix('<')) {
            (Some(declared), Some(rest)) => format!("<{declared}, {rest}"),
            (Some(declared), None) => format!("<{declared}>"),
            (None, _) => lifetimes,
        };
        // A free function's elided output lifetime has no receiver to take,
        // so the receiver's is named and the output's are it.
        let mut output = output.to_owned();
        let mut lifetimes = lifetimes;
        if self_elided && let Some(named) = named_elided(&output, SELF_LIFETIME) {
            output = named;
            parameters[0] = parameters[0].replacen('&', &format!("&{SELF_LIFETIME} "), 1);
            lifetimes = match lifetimes.strip_prefix('<') {
                Some(rest) => format!("<{SELF_LIFETIME}, {rest}"),
                None => format!("<{SELF_LIFETIME}>"),
            };
        }
        Some(Binding {
            lifetimes,
            parameters,
            output,
            discarded,
            path,
            arguments,
            receiver: taken,
        })
    }

    /// A borrow of the static `item`.
    fn static_item(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        unnamed: &dyn Fn(&str) -> bool,
    ) {
        let Some(name) = item.name.filter(|name| *name != "mut") else {
            return;
        };
        let header = &tokens[item.header.clone()];
        let Some((_, colon)) = header
            .first()
            .filter(|(token, _)| *token == Token::Punct(b':'))
        else {
            return;
        };
        let Some((_, equals)) = header
            .iter()
            .find(|(token, _)| *token == Token::Punct(b'='))
        else {
            return;
        };
        let ty = self.text[colon + 1..*equals].trim().to_owned();
        if unnamed(&ty) {
            return;
        }
        let binding = self.next_name();
        let opening = self.opening();
        let _ = writeln!(
            self.written,
            "{opening}fn {binding}() -> &'static {ty} {{\n    &{name}\n}}"
        );
    }

    /// A read of the const `item`, a module's or, with `owner`, an
    /// inherent impl's, by value: `Size::ZERO`. Rust copies a const's
    /// value at each read, so its binding gives it as a function would.
    fn constant(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        owner: Option<&Owner>,
        unnamed: &dyn Fn(&str) -> bool,
    ) {
        let Some(name) = item.name.filter(|name| *name != "_") else {
            return;
        };
        let header = &tokens[item.header.clone()];
        let Some((_, colon)) = header
            .first()
            .filter(|(token, _)| *token == Token::Punct(b':'))
        else {
            return;
        };
        let Some((_, equals)) = header
            .iter()
            .find(|(token, _)| *token == Token::Punct(b'='))
        else {
            return;
        };
        let ty = self.spelled(colon + 1..*equals, owner).trim().to_owned();
        if unnamed(&ty) {
            return;
        }
        let path = match owner {
            Some(owner) => format!("{}::{}", turbofished(&owner.ty), spelled(name)),
            None => spelled(name),
        };
        let binding = self.next_name();
        let opening = self.opening();
        let _ = writeln!(
            self.written,
            "{opening}fn {binding}() -> {ty} {{\n    {path}\n}}"
        );
    }

    /// The rows of the private `field` of the struct `name` at
    /// `arguments` that reach it as one place at the offset rustc recorded
    /// (D1193.1, D1193.3, D1197.3): its read and its borrows, and its
    /// store where the binding can name its type, so the floor holds them
    /// at the instance where a body run from source reads, lends or sets
    /// it, as heaps's `MinHeap::decrease_key` sets `self.data[i]`. A
    /// lifetime parameter is any lifetime.
    fn places(
        &mut self,
        (name, path): (&str, &str),
        shape: &Shape,
        field: &Field,
        arguments: &[(String, String)],
        unnamed: &dyn Fn(&str) -> bool,
    ) {
        // A marker holds no value a body reads.
        let marker = field.ty.split('<').next().unwrap_or_default();
        if marker.rsplit("::").next() == Some("PhantomData") {
            return;
        }
        // A place at the runner's class, as iced_core's `Shell<'_,
        // __RawrClassed>::bus`, is the row a save finds at the program's
        // message, which the runner holds as its class: its root binds the
        // struct there, and rustc's layout of it is recorded (D1193.3).
        self.classed |= arguments.iter().any(|(_, ty)| ty == CLASS);
        let lifetimes = shape
            .parameters
            .iter()
            .filter(|parameter| parameter.starts_with('\''))
            .map(|lifetime| (lifetime.clone(), "'_".to_owned()));
        let arguments = lifetimes
            .chain(arguments.iter().cloned())
            .collect::<Vec<_>>();
        let Some(ty) = instance_of(path, &shape.parameters, &arguments) else {
            return;
        };
        for borrow in ["&", "&mut "] {
            self.key = format!("{name}.{}", field.name);
            let binding = self.structural_name();
            let opening = self.opening();
            let _ = writeln!(
                self.written,
                "{opening}fn {binding}(__a0: {borrow}{ty}) {{\n    let _field = {borrow}__a0.{};\n}}",
                field.name,
            );
        }
        let value = substituted(&field.ty, &arguments);
        if unnamed(&value) || raw_pointer(&value) || value.contains('\'') {
            return;
        }
        self.key = format!("{name}.{}", field.name);
        let binding = self.structural_name();
        let opening = self.opening();
        let _ = writeln!(
            self.written,
            "{opening}fn {binding}(__a0: &mut {ty}, __a1: {value}) {{\n    __a0.{} = __a1;\n}}",
            field.name,
        );
    }

    /// One binding per selector of the struct or enum `item` (D1157.2),
    /// at `arguments`, its parameters' types, when it is generic: a
    /// shared borrow of each public field of a struct, and a value of
    /// each variant of an enum, whose plan's rows the generator writes
    /// with each structural operation of the selector, its matchers and
    /// lenders too. With `only`, the one member it names, or a struct's
    /// literal when that is empty. A member in `refused` is bound no more,
    /// nor one whose type `unnamed` finds a name in, nor anything of a
    /// type with a lifetime, nor what only the type's crate may write, the
    /// literal of a `#[non_exhaustive]` struct or the value of a
    /// `#[non_exhaustive]` variant. The type is written at `path`, where
    /// the build binds it.
    fn structure(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        (path, unnamed): (&str, &dyn Fn(&str) -> bool),
        arguments: &[(String, String)],
        only: Option<&str>,
        refused: &[&str],
    ) {
        let Some(name) = item.name else {
            return;
        };
        let Some(shape) = Shape::of(self.text, tokens, item) else {
            return;
        };
        // A touched field binds its place, public or private, as one path
        // (D1193.1): its borrows and its store. The runner reaches a
        // private one at the offset rustc recorded (D1197.3).
        if let (Form::Struct(fields), Some(only)) = (&shape.form, only)
            && let Some(field) = fields.iter().find(|field| {
                field.name == only
                    && (!field.public
                        || item.generic && !arguments.iter().any(|(_, ty)| ty == CLASS))
            })
        {
            if !refused.contains(&only) {
                self.places((name, path), &shape, field, arguments, unnamed);
            }
            return;
        }
        // A concrete struct's touched public member binds with its every
        // public member, where the module binds the struct. A literal a
        // body of its crate writes binds here when the struct has a
        // private field or is a tuple struct, as iced_core's `Tag(TypeId)`,
        // or has a lifetime parameter, as its `input::Layout<'a>`, which
        // `literal` leaves out (D1197.2–3).
        let left_to_literal = shape
            .parameters
            .iter()
            .any(|parameter| parameter.starts_with('\''))
            || matches!(
                &shape.form,
                Form::Struct(fields) if fields.iter().any(|field| !field.public || field.name == "0")
            );
        if only.is_some() && !item.generic && !(only == Some("") && left_to_literal) {
            return;
        }
        // An enum's variant at the class, as iced_widget's
        // `Action<__RawrClassed>::None` that its private `perform` matches
        // at the program's `Message`, binds as any instance's: the walk
        // gives the class only a parameter no bound of the touching impl
        // constrains, which the type's own bounds would (D1157.2, D1159.3).
        // A struct's public field there is no binding yet: the generator
        // reads it as a copy where its type is `Copy` at a `Copy` argument,
        // which the class isn't, as euclid's `Rect<T, U>::origin`.
        let classed = arguments.iter().any(|(_, ty)| ty == CLASS);
        if classed && matches!(shape.form, Form::Struct(_)) {
            return;
        }
        self.classed |= classed;
        // A `#[non_exhaustive]` enum's variants are any crate's to build,
        // and to match with a wildcard arm, as iced_core's
        // `clipboard::Kind::Standard` that its from-source `Input::update`
        // builds; a `#[non_exhaustive]` struct's fields are any crate's to
        // borrow. Its literal is its crate's alone, and the runner is
        // another crate.
        let marked = tokens
            .get(item.header.start)
            .is_some_and(|&(_, at)| self.text[item.bytes.start..at].contains("non_exhaustive"));
        if marked && matches!(shape.form, Form::Struct(_)) && only == Some("") {
            return;
        }
        // A lifetime parameter of the type is the binding's own, as rustc
        // builds the type at any lifetime: iced_core's `Layout<'a>`, whose
        // `placeholder: &'a str` a literal fills, binds as
        // `fn<'a>(.., &'a str, ..) -> Layout<'a>`.
        let lifetimes = shape
            .parameters
            .iter()
            .filter(|parameter| parameter.starts_with('\''))
            .map(String::as_str)
            .collect::<Vec<_>>();
        // A struct's field borrows bind there too, as iced_core's
        // `editor::Line<'a>`, whose `text` its from-source `Input::update`
        // reads, each at the type's own lifetimes. An enum's variants of
        // such a type, as wgpu's `BlasGeometries<'a>`, fail rustc yet.
        if !lifetimes.is_empty() && only != Some("") && matches!(shape.form, Form::Enum(_)) {
            return;
        }
        let generics = if lifetimes.is_empty() {
            String::new()
        } else {
            format!("<{}>", lifetimes.join(", "))
        };
        let types = shape
            .parameters
            .iter()
            .filter(|parameter| !parameter.starts_with('\''))
            .cloned()
            .collect::<Vec<_>>();
        let arguments = lifetimes
            .iter()
            .map(|&lifetime| (lifetime.to_owned(), lifetime.to_owned()))
            .chain(arguments.iter().cloned())
            .collect::<Vec<_>>();
        let instance = |written: &str| substituted(written, &arguments);
        // The type at its instance, and its path as an expression writes
        // it (`turbofished`), whose lifetimes rustc infers.
        let (Some(ty), Some(expression)) = (
            instance_of(path, &shape.parameters, &arguments),
            instance_of(path, &types, &arguments[lifetimes.len()..]),
        ) else {
            return;
        };
        let path = turbofished(&expression);
        // A function pointer's field reads as a member of the type in
        // Rawr, as `shade: fn(f32) -> f32` does, which no demand holds.
        let usable = |written: &str| {
            !unnamed(written)
                && !raw_pointer(written)
                && !foreign_lifetime(written, &lifetimes)
                && !polyglot::placed(written)
                    .iter()
                    .any(|(token, _)| matches!(token, Token::Ident("fn" | "extern", _)))
        };
        match shape.form {
            Form::Struct(fields) => {
                // A struct's literal a body of its crate writes, at its
                // instance, private fields and all, which its crate may
                // write (D1197.2): a concrete one's with every field public
                // and named is `literal`'s.
                // One the check refused, keyed by the type and an empty
                // member, binds no more, as any refused member (#2904).
                if only == Some("") {
                    if !refused.contains(&"") && fields.iter().all(|field| usable(&field.ty)) {
                        let parameters = fields
                            .iter()
                            .enumerate()
                            .map(|(at, field)| format!("__a{at}: {}", instance(&field.ty)))
                            .collect::<Vec<_>>();
                        let value = if fields.first().is_some_and(|field| field.name == "0") {
                            let values = (0..fields.len())
                                .map(|at| format!("__a{at}"))
                                .collect::<Vec<_>>();
                            format!("{path}({})", values.join(", "))
                        } else {
                            let values = fields
                                .iter()
                                .enumerate()
                                .map(|(at, field)| format!("{}: __a{at}", field.name))
                                .collect::<Vec<_>>();
                            format!("{path} {{ {} }}", values.join(", "))
                        };
                        self.key = format!("{name}.");
                        let binding = self.structural_name();
                        let opening = self.opening();
                        let _ = writeln!(
                            self.written,
                            "{opening}fn {binding}{generics}({}) -> {ty} {{\n    {value}\n}}",
                            parameters.join(", "),
                        );
                    }
                    return;
                }
                for field in fields {
                    if !field.public
                        || !usable(&field.ty)
                        || only.is_some_and(|only| only != field.name)
                        || refused.contains(&field.name.as_str())
                    {
                        continue;
                    }
                    self.key = format!("{name}.{}", field.name);
                    let binding = self.structural_name();
                    let opening = self.opening();
                    let _ = writeln!(
                        self.written,
                        "{opening}fn {binding}{generics}(__a0: &{ty}) {{\n    let _field = &__a0.{};\n}}",
                        field.name,
                    );
                }
            }
            Form::Enum(variants) => {
                for variant in variants {
                    if only.is_some_and(|only| !only.is_empty() && only != variant.name)
                        || variant.non_exhaustive
                        || refused.contains(&variant.name.as_str())
                        || !variant.fields.iter().all(|field| usable(&field.ty))
                    {
                        continue;
                    }
                    let parameters = variant
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(at, field)| format!("__a{at}: {}", instance(&field.ty)))
                        .collect::<Vec<_>>();
                    let value = match variant.record {
                        _ if variant.fields.is_empty() => String::new(),
                        true => format!(
                            " {{ {} }}",
                            variant
                                .fields
                                .iter()
                                .enumerate()
                                .map(|(at, field)| format!("{}: __a{at}", field.name))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                        false => format!(
                            "({})",
                            (0..variant.fields.len())
                                .map(|at| format!("__a{at}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ),
                    };
                    self.key = format!("{name}.{}", variant.name);
                    let binding = self.structural_name();
                    let opening = self.opening();
                    let _ = writeln!(
                        self.written,
                        "{opening}fn {binding}({}) -> {ty} {{\n    {name}::{}{value}\n}}",
                        parameters.join(", "),
                        variant.name,
                    );
                }
            }
        }
    }

    /// A literal of the named-field struct `item`.
    /// A struct with a field that isn't `pub` has no literal other crates
    /// may write, nor one whose field's type `unnamed` finds a name in.
    fn literal(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        unnamed: &dyn Fn(&str) -> bool,
    ) {
        let Some(name) = item.name else {
            return;
        };
        if !tokens[item.header.clone()].is_empty() {
            return;
        }
        // A unit struct's literal is its name, as log's `GlobalLogger` that
        // its `log!` rules build.
        if tokens.get(item.header.end).map(|(token, _)| *token) == Some(Token::Punct(b';')) {
            let binding = self.next_name();
            let opening = self.opening();
            let _ = writeln!(
                self.written,
                "{opening}fn {binding}() -> {name} {{\n    {name}\n}}"
            );
            return;
        }
        if item.header.end >= item.end {
            return;
        }
        let body = &tokens[item.header.end..=item.end];
        if body.first().map(|(token, _)| *token) != Some(Token::Punct(b'{')) {
            return;
        }
        let mut parameters = Vec::new();
        let mut fields = Vec::new();
        for field in split(body, 1, body.len() - 1) {
            let written = &self.text[field.clone()];
            let Some(colon) = top_colon(written) else {
                return;
            };
            let head = written[..colon].trim();
            let Some(field_name) = head.split_whitespace().last() else {
                return;
            };
            let public = head
                .rsplit(']')
                .next()
                .unwrap_or(head)
                .trim_start()
                .strip_prefix("pub")
                .is_some_and(|rest| rest.starts_with(char::is_whitespace));
            if !public || unnamed(&written[colon + 1..]) || raw_pointer(&written[colon + 1..]) {
                return;
            }
            let argument = format!("__a{}", fields.len());
            parameters.push(format!("{argument}: {}", written[colon + 1..].trim()));
            fields.push(format!("{field_name}: {argument}"));
        }
        let binding = self.next_name();
        let opening = self.opening();
        let _ = writeln!(
            self.written,
            "{opening}fn {binding}({}) -> {name} {{\n    {name} {{ {} }}\n}}",
            parameters.join(", "),
            fields.join(", "),
        );
    }

    /// A call of each function of the concrete impl `item`, each bound as
    /// `key` then its name (`impl#N::name`).
    fn methods(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        unnamed: &dyn Fn(&str) -> bool,
        wanted: &dyn Fn(&str) -> bool,
        key: &str,
    ) {
        let Some((owner, lifetimes)) = self
            .impl_owner(tokens, item)
            .map(|owner| (owner, None))
            .or_else(|| self.lifetime_owner(tokens, item))
        else {
            return;
        };
        // rustc calls a `Drop` impl's `drop` only as drop glue, never by
        // name (E0040), so there is no call to bind.
        if unnamed(&owner.ty) || owner.drops() {
            return;
        }
        self.impl_lifetimes = lifetimes;
        let body = &tokens[item.header.end + 1..item.end];
        for method in polyglot::module_items(self.text, body) {
            // An inherent impl's public const, which a body run from
            // source reads by value, as iced_core's `Tree::new` reads
            // `Size::ZERO`. A trait impl's is its trait's to select.
            if method.keyword == "const"
                && owner.qualified.is_none()
                && public(body, &method)
                && let Some(name) = method.name.filter(|name| wanted(name))
            {
                self.key = format!("{key}{name}");
                self.constant(body, &method, Some(&owner), unnamed);
                continue;
            }
            if method.keyword == "fn"
                && let Some(name) = method.name.filter(|name| wanted(name))
            {
                self.key = format!("{key}{name}");
                // A trait impl of a type at its lifetimes binds each method
                // at the type's own lifetimes, as rustc instantiates it
                // (`lifetime_member`). An inherent one binds only its
                // opaque plans: an adapter of its methods' borrows at the
                // type's lifetime doesn't build yet (log's
                // `Record<'a>::metadata`).
                if self.impl_lifetimes.is_some() {
                    if owner.qualified.is_some() && !method.generic {
                        self.lifetime_member(body, &method, &owner, unnamed);
                    } else {
                        self.consumers(body, &method, Some(&owner), unnamed);
                    }
                } else if !method.generic {
                    self.function(body, &method, Some(&owner), unnamed);
                }
            }
        }
        self.impl_lifetimes = None;
    }

    /// The binding of each of `declared`, a member of `item`, a concrete
    /// trait impl, that its trait provides, with the trait's declaration of
    /// it and the trait's parameters ([`PROVIDED`]): the call through the
    /// trait, at the declaration with the impl's types for `Self` and the
    /// trait's parameters, as rustc instantiates it. log's `impl
    /// PartialOrd<LevelFilter> for Level` binds `<Level as
    /// PartialOrd<LevelFilter>>::le`. A member the impl writes binds as its
    /// own, and a declaration that names a lifetime or projects through
    /// `Self` binds nothing.
    fn provided(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        unnamed: &dyn Fn(&str) -> bool,
        declared: &[(String, Vec<(String, String)>)],
    ) {
        if declared.is_empty() {
            return;
        }
        let Some(owner) = self.impl_owner(tokens, item) else {
            return;
        };
        let Some(qualified) = owner.qualified.clone() else {
            return;
        };
        if unnamed(&owner.ty) || owner.drops() {
            return;
        }
        // The trait's arguments as the impl writes them.
        let Some(trait_written) = qualified
            .strip_suffix('>')
            .and_then(|qualified| qualified.split_once(" as "))
            .map(|(_, written)| written.to_owned())
        else {
            return;
        };
        let written = trait_written
            .split_once('<')
            .and_then(|(_, rest)| rest.strip_suffix('>'))
            .map(|list| entries(list).into_iter().map(str::to_owned).collect())
            .unwrap_or_else(Vec::new);
        let body = &tokens[item.header.end + 1..item.end];
        let methods = polyglot::module_items(self.text, body);
        let key = self.key.clone();
        for (name, set) in declared {
            if methods
                .iter()
                .any(|method| method.name == Some(name.as_str()))
            {
                continue;
            }
            let Some(((_, declaration), parameters)) = set.split_first() else {
                continue;
            };
            // `Self` is the impl's type, and each trait parameter the
            // impl's argument at its place, else its default.
            let mut arguments = vec![("Self".to_owned(), owner.ty.clone())];
            for (at, (parameter, default)) in parameters.iter().enumerate() {
                let value = match written.get(at) {
                    Some(value) => value.clone(),
                    None if default == "Self" => owner.ty.clone(),
                    None => break,
                };
                arguments.push((parameter.clone(), value));
            }
            if arguments.len() != parameters.len() + 1 {
                continue;
            }
            let Some(binding) =
                provided_binding(declaration, &qualified, name, &owner.ty, &arguments)
            else {
                continue;
            };
            if unnamed(&binding.parameters.join(", "))
                || binding
                    .parameters
                    .iter()
                    .any(|parameter| lends_for_static(parameter))
            {
                continue;
            }
            self.key = format!("{key}{name}");
            self.write(&binding);
        }
    }

    /// The binding of `<name as Trait>::member` a [`TRAITED`] `set` holds:
    /// `Self` is the type, and each trait parameter its default `Self`.
    fn traited(&mut self, name: &str, member: &str, set: &[(String, String)]) {
        let Some(((TRAIT, trait_), rest)) = set
            .split_first()
            .map(|((key, value), rest)| ((key.as_str(), value), rest))
        else {
            return;
        };
        let Some(((_, declaration), parameters)) = rest.split_first() else {
            return;
        };
        let mut arguments = vec![("Self".to_owned(), name.to_owned())];
        for (parameter, default) in parameters {
            if default != "Self" {
                return;
            }
            arguments.push((parameter.clone(), name.to_owned()));
        }
        // A std trait of the prelude by its name, as every module names it
        // and the derives' bindings write it (`DERIVES`).
        let trait_ = match trait_.rsplit_once("::") {
            Some((krate, last))
                if PRELUDE.contains(&last)
                    && ["core::", "alloc::", "std::"]
                        .iter()
                        .any(|root| krate.starts_with(root)) =>
            {
                last
            }
            _ => trait_.as_str(),
        };
        let qualified = format!("<{name} as {trait_}>");
        self.recorded(name, &qualified, member, declaration, &arguments);
    }

    /// The binding of `qualified::member`, a recorded call at the type
    /// `name` its `declaration` declares with `arguments` filling its
    /// parameters, `Self` among them ([`TRAITED`], [`INHERENT`]).
    fn recorded(
        &mut self,
        name: &str,
        qualified: &str,
        member: &str,
        declaration: &str,
        arguments: &[(String, String)],
    ) {
        let Some(binding) = provided_binding(declaration, qualified, member, name, arguments)
        else {
            return;
        };
        if binding
            .parameters
            .iter()
            .any(|parameter| lends_for_static(parameter))
        {
            return;
        }
        name.clone_into(&mut self.key);
        self.write(&binding);
    }

    /// The owner of `item`, an impl that declares only lifetime parameters
    /// and writes its type at only those, with its lifetimes as written
    /// (`'a`): an inherent one (`impl<'a> Layout<'a>`) or a trait's (`impl<'a>
    /// Iterator for Graphemes<'a>`).
    fn lifetime_owner(
        &self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
    ) -> Option<(Owner, Option<String>)> {
        let header = &tokens[item.header.clone()];
        if header.first().map(|(token, _)| *token) != Some(Token::Punct(b'<'))
            || item.header.end >= item.end
        {
            return None;
        }
        let close = closing(header, 0, b'<', b'>')?;
        let declared = self.text[header[0].1 + 1..header[close].1].trim();
        let written =
            before_where(self.text[header[close].1 + 1..tokens[item.header.end].1].trim());
        let (trait_name, written) = match written.split_once(" for ") {
            Some((trait_name, ty)) => (Some(trait_name.trim()), ty.trim()),
            None => (None, written),
        };
        let arguments = written
            .split_once('<')
            .and_then(|(_, rest)| rest.strip_suffix('>'))
            .unwrap_or("");
        let lifetimes = |list: &str| {
            list.split(',')
                .map(str::trim)
                .filter(|entry| !entry.is_empty())
                .all(|entry| entry.starts_with('\'') && !entry.contains(':'))
        };
        if declared.is_empty() || !lifetimes(declared) || !lifetimes(arguments) {
            return None;
        }
        let owner = Owner {
            ty: written.to_owned(),
            qualified: trait_name.map(|trait_name| format!("<{written} as {trait_name}>")),
            associated: self.associated(&tokens[item.header.end + 1..item.end]),
        };
        Some((owner, Some(declared.to_owned())))
    }

    /// A call through the object of the trait `item`, named `name`, at
    /// the instance where each of its parameters takes its type of
    /// `arguments`, of each method `wanted` names: `Self` is `dyn
    /// Trait<..>`, as rustc's vtable call is.
    fn dyn_methods(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        name: &str,
        arguments: &[(String, String)],
        unnamed: &dyn Fn(&str) -> bool,
        wanted: &dyn Fn(&str) -> bool,
    ) {
        let key = format!("{}::", self.key);
        let named = if arguments.is_empty() {
            name.to_owned()
        } else {
            let types = arguments
                .iter()
                .map(|(_, ty)| ty.as_str())
                .collect::<Vec<_>>();
            format!("{name}<{}>", types.join(", "))
        };
        let owner = Owner {
            ty: format!("dyn {named}"),
            qualified: Some(format!("<dyn {named} as {named}>")),
            associated: Vec::new(),
        };
        let body = &tokens[item.header.end + 1..item.end];
        for method in polyglot::module_items(self.text, body) {
            let Some(method_name) = method.name.filter(|method| wanted(method)) else {
                continue;
            };
            if method.keyword != "fn" || method.generic || returns_opaque(body, &method) {
                continue;
            }
            self.key = format!("{key}{method_name}");
            let Some(mut binding) = self.binding(body, &method, Some(&owner)) else {
                continue;
            };
            // A projection on a parameter, as `&A::Paragraph`, has no
            // spelling at the instance rustc reads as one type (E0223).
            if binding
                .parameters
                .iter()
                .chain(std::iter::once(&binding.output))
                .any(|written| projects(written, arguments))
            {
                continue;
            }
            for parameter in &mut binding.parameters {
                *parameter = substituted(parameter, arguments);
            }
            binding.output = substituted(&binding.output, arguments);
            let signature = format!("{} {}", binding.parameters.join(", "), binding.output);
            if unnamed(&signature) {
                continue;
            }
            self.write(&binding);
        }
    }

    /// A call of each method `wanted` names of `item`, a generic impl, at
    /// the instance where each of its parameters takes its type of
    /// `arguments`: its header and its methods' signatures with each
    /// parameter written as its type, as rustc instantiates them. A method
    /// with parameters of its own has one call at each set of its own
    /// arguments the module's `instances` give it by its `impl#N::name`
    /// (D1131.2), and none without. One an inherent impl keeps private
    /// has none.
    fn instance_methods(
        &mut self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        arguments: &[(String, String)],
        unnamed: &dyn Fn(&str) -> bool,
        wanted: &dyn Fn(&str) -> bool,
        instances: &Instances,
    ) {
        let key = format!("{}::", self.key);
        let header = &tokens[item.header.clone()];
        let after = match header.first() {
            Some((Token::Punct(b'<'), _)) => match closing(header, 0, b'<', b'>') {
                Some(close) => close + 1,
                None => return,
            },
            _ => 0,
        };
        let (Some((_, start)), Some((_, end))) = (header.get(after), tokens.get(item.header.end))
        else {
            return;
        };
        let written = self.text[*start..*end].trim();
        let written = before_where(written);
        let written = substituted(written, arguments);
        let body = &tokens[item.header.end + 1..item.end];
        let associated = self.associated(body);
        let owner = match written.split_once(" for ") {
            Some((trait_name, ty)) => Owner {
                ty: ty.trim().to_owned(),
                qualified: Some(format!("<{} as {}>", ty.trim(), trait_name.trim())),
                associated,
            },
            None => Owner {
                ty: written.clone(),
                qualified: None,
                associated,
            },
        };
        if unnamed(&owner.ty) || owner.drops() {
            return;
        }
        for method in polyglot::module_items(self.text, body) {
            let Some(name) = method.name.filter(|name| wanted(name)) else {
                continue;
            };
            if method.keyword != "fn"
                || owner.qualified.is_none() && !public(body, &method)
                || returns_opaque(body, &method)
            {
                continue;
            }
            let sets = match (method.generic, instances.get(&format!("{key}{name}"))) {
                (false, _) => None,
                (true, Some(sets)) => Some(sets),
                (true, None) => continue,
            };
            self.key = format!("{key}{name}");
            let Some(mut binding) = self.binding(body, &method, Some(&owner)) else {
                continue;
            };
            // A projection on a parameter, as `&A::Paragraph`, has no
            // spelling at the instance rustc reads as one type (E0223).
            if binding
                .parameters
                .iter()
                .chain(std::iter::once(&binding.output))
                .any(|written| projects(written, arguments))
            {
                continue;
            }
            for parameter in &mut binding.parameters {
                *parameter = substituted(parameter, arguments);
            }
            binding.output = substituted(&binding.output, arguments);
            let bindings = match sets {
                None => vec![binding],
                Some(sets) => {
                    self.classed |= sets.iter().flatten().any(|(_, ty)| ty == CLASS);
                    sets.iter()
                        .filter_map(|set| at_own(&binding, set))
                        .collect()
                }
            };
            for binding in bindings {
                let signature = format!("{} {}", binding.parameters.join(", "), binding.output);
                if unnamed(&signature)
                    || binding
                        .parameters
                        .iter()
                        .any(|parameter| lends_for_static(parameter))
                {
                    continue;
                }
                self.write(&binding);
            }
        }
    }

    /// The bindings of the methods of `item`, a concrete trait impl for the
    /// type `defined` of this text, in this text's words, which a naming
    /// module spells (`Binding::spelled`). `None` for an impl of another
    /// type or of no trait; the rule that leaves it out where no call of a
    /// method can be written.
    #[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
    fn trait_impl_bindings(
        &self,
        tokens: &[(Token<'_>, usize)],
        item: &ModuleItem<'_>,
        defined: &str,
    ) -> Option<Result<Vec<Binding>, &'static str>> {
        let owner = self.impl_owner(tokens, item)?;
        if owner.qualified.is_none() || owner.ty != defined {
            return None;
        }
        let body = &tokens[item.header.end + 1..item.end];
        let mut bindings = Vec::new();
        for method in polyglot::module_items(self.text, body) {
            if method.keyword != "fn" {
                continue;
            }
            let projected = split_parameters(body, &method).iter().any(|parameter| {
                self.normalized(parameter.clone(), Some(&owner))
                    .contains("Self::")
            });
            if projected {
                return Some(Err(PROJECTED));
            }
            let binding = if method.generic || returns_opaque(body, &method) {
                None
            } else {
                self.binding(body, &method, Some(&owner))
            };
            let Some(binding) = binding else {
                return Some(Err(UNCALLED));
            };
            bindings.push(binding);
        }
        Some(Ok(bindings))
    }

    /// The type the concrete impl `item` is for, and its trait: `None` for
    /// an impl with parameters, a trait's impl for a generic type's
    /// instance, which is left to the program's uses, and an impl for a
    /// type at lifetimes (`lifetime_owner`). An inherent impl of a generic
    /// type at concrete arguments is a concrete impl, as iced_core's `impl
    /// Rectangle<f32>`, whose members its prepared set names as any seed
    /// type's (D1123.1, D1158.2): they bind through a turbofish,
    /// `Rectangle::<f32>::intersection`.
    fn impl_owner(&self, tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> Option<Owner> {
        let header = &tokens[item.header.clone()];
        let for_at = header
            .iter()
            .position(|(token, _)| matches!(token, Token::Ident("for", _)));
        let owner_tokens = for_at.map_or(header, |at| &header[at + 1..]);
        let parameters = header
            .first()
            .is_some_and(|(token, _)| *token == Token::Punct(b'<'));
        let instance = owner_tokens
            .iter()
            .any(|(token, _)| *token == Token::Punct(b'<'));
        let lifetimes = owner_tokens
            .iter()
            .any(|(_, at)| self.text.as_bytes().get(*at) == Some(&b'\''));
        if parameters || instance && (for_at.is_some() || lifetimes) || item.header.end >= item.end
        {
            return None;
        }
        let start = header.first().map_or(0, |(_, at)| *at);
        let written = self.text[start..tokens[item.header.end].1].trim();
        let written = before_where(written);
        let associated = self.associated(&tokens[item.header.end + 1..item.end]);
        Some(match written.split_once(" for ") {
            Some((trait_name, ty)) => Owner {
                ty: ty.trim().to_owned(),
                qualified: Some(format!("<{} as {}>", ty.trim(), trait_name.trim())),
                associated,
            },
            None => Owner {
                ty: written.to_owned(),
                qualified: None,
                associated,
            },
        })
    }

    /// The associated types an impl's `body` gives, each with only
    /// lifetime parameters: a type parameter's is left unnormalized.
    fn associated(&self, body: &[(Token<'_>, usize)]) -> Vec<Associated> {
        polyglot::module_items(self.text, body)
            .into_iter()
            .filter(|item| item.keyword == "type" && !item.generic)
            .filter_map(|item| {
                let name = item.name?.to_owned();
                let start = body.get(item.header.start).map(|(_, at)| *at)?;
                let end = body.get(item.end).map(|(_, at)| *at)?;
                let written = self.text[start..end].trim();
                let (head, value) = written.split_once('=')?;
                let parameters = head
                    .trim()
                    .strip_prefix('<')
                    .and_then(|head| head.strip_suffix('>'))
                    .map(|list| {
                        list.split(',')
                            .map(|parameter| parameter.trim().to_owned())
                            .collect()
                    })
                    .unwrap_or_default();
                Some(Associated {
                    name,
                    parameters,
                    value: value.trim().trim_end_matches(';').trim().to_owned(),
                })
            })
            .collect()
    }
}

/// Where the `>` that closes the `<` `written` starts with is, past any
/// `->`.
fn matching_angle(written: &str) -> Option<usize> {
    let bytes = written.as_bytes();
    let mut depth = 0_usize;
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'<' => depth += 1,
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The byte ranges of the parameters of the function `item`, whose tokens
/// are among `tokens`: none where its header isn't a function's.
#[cfg(any(test, all(feature = "rust-import", not(target_arch = "wasm32"))))]
fn split_parameters(tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> Vec<Range<usize>> {
    let header = &tokens[item.header.clone()];
    let open = match header.first() {
        Some((Token::Punct(b'<'), _)) => match closing(header, 0, b'<', b'>') {
            Some(close) => close + 1,
            None => return Vec::new(),
        },
        _ => 0,
    };
    if header.get(open).map(|(token, _)| *token) != Some(Token::Punct(b'(')) {
        return Vec::new();
    }
    match closing(header, open, b'(', b')') {
        Some(close) => split(header, open + 1, close),
        None => Vec::new(),
    }
}

/// The index of the token that closes the `open` at `at` in `tokens`.
fn closing(tokens: &[(Token<'_>, usize)], at: usize, open: u8, close: u8) -> Option<usize> {
    let mut depth = 0_usize;
    for (index, (token, _)) in tokens.iter().enumerate().skip(at) {
        match *token {
            Token::Punct(byte) if byte == open => depth += 1,
            Token::Punct(byte) if byte == close => {
                if close == b'>' && index > 0 && tokens[index - 1].0 == Token::Punct(b'-') {
                    continue;
                }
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

/// The byte ranges of the comma-separated parts of `tokens[from..to]`.
fn split(tokens: &[(Token<'_>, usize)], from: usize, to: usize) -> Vec<Range<usize>> {
    let mut parts = Vec::new();
    let mut depth = 0_usize;
    // A type's generic arguments, opened after a name or a `::`: a shift
    // in an array's length (`[i32; 1 << HUFF_LOOKAHEAD]`) opens none.
    let mut angle = 0_usize;
    let mut start = None;
    for index in from..to {
        let (token, at) = tokens[index];
        if token == Token::Punct(b'#') && depth == 0 && start.is_none() {
            continue;
        }
        let before = index.checked_sub(1).map(|before| tokens[before].0);
        match token {
            Token::Punct(b'(' | b'[' | b'{') => depth += 1,
            Token::Punct(b'<')
                if matches!(before, Some(Token::Punct(b':')))
                    || matches!(before, Some(Token::Ident(name, _))
                        if name.starts_with(|first: char| first.is_alphabetic() || first == '_')) =>
            {
                angle += 1;
            }
            Token::Punct(b'>') if before == Some(Token::Punct(b'-')) => {}
            Token::Punct(b'>') if angle > 0 => angle -= 1,
            Token::Punct(b')' | b']' | b'}') => depth = depth.saturating_sub(1),
            Token::Punct(b',') if depth == 0 && angle == 0 => {
                if let Some(start) = start.take() {
                    parts.push(start..at);
                }
                continue;
            }
            _ => {}
        }
        start.get_or_insert(at);
    }
    if let Some(start) = start {
        parts.push(start..tokens[to].1);
    }
    parts
}

/// A struct's or enum's declared shape, as its text writes it: its own
/// parameters, lifetimes too, by their names, and its fields or variants.
struct Shape {
    parameters: Vec<String>,
    form: Form,
}

enum Form {
    Struct(Vec<Field>),
    Enum(Vec<Variant>),
}

/// A field as its declaration writes it: its name, or its place in a
/// tuple, whether it is `pub` to every crate, and its type.
struct Field {
    name: String,
    public: bool,
    ty: String,
}

/// A variant: its name, its fields, whether they are named, and whether
/// it is `#[non_exhaustive]`, which only its crate may build.
struct Variant {
    name: String,
    fields: Vec<Field>,
    record: bool,
    non_exhaustive: bool,
}

impl Shape {
    /// The shape of the struct or enum `item` of `text`.
    fn of(text: &str, tokens: &[(Token<'_>, usize)], item: &ModuleItem<'_>) -> Option<Self> {
        let header = &tokens[item.header.clone()];
        let mut parameters = Vec::new();
        let mut after = item.header.start;
        if let Some((Token::Punct(b'<'), _)) = header.first() {
            let close = closing(header, 0, b'<', b'>')?;
            for part in split(header, 1, close) {
                // A lifetime's quote is no token of its own: the parameter
                // starts at it.
                let start = text[..part.start]
                    .trim_end()
                    .strip_suffix('\'')
                    .map_or(part.start, str::len);
                let written = text[start..part.end].trim();
                let written = written.strip_prefix("const ").unwrap_or(written);
                let end = written
                    .find(|character: char| {
                        character == ':' || character == '=' || character.is_whitespace()
                    })
                    .unwrap_or(written.len());
                parameters.push(written[..end].to_owned());
            }
            after = item.header.start + close + 1;
        }
        let fields = |from: usize, to: usize, record: bool| {
            split(tokens, from, to)
                .into_iter()
                .enumerate()
                .map(|(at, range)| Field::of(&text[range], at, record))
                .collect::<Option<Vec<_>>>()
        };
        let form = match item.keyword {
            "struct" => match tokens.get(after) {
                // A tuple struct's fields are in its header.
                Some((Token::Punct(b'('), _)) => {
                    let close = after + closing(&tokens[after..], 0, b'(', b')')?;
                    Form::Struct(fields(after + 1, close, false)?)
                }
                _ if tokens.get(item.header.end).map(|(token, _)| *token)
                    == Some(Token::Punct(b'{')) =>
                {
                    Form::Struct(fields(item.header.end + 1, item.end, true)?)
                }
                _ => Form::Struct(Vec::new()),
            },
            _ => {
                if tokens.get(item.header.end).map(|(token, _)| *token) != Some(Token::Punct(b'{'))
                {
                    return None;
                }
                let mut variants = Vec::new();
                for range in split(tokens, item.header.end + 1, item.end) {
                    variants.push(Variant::of(text, range)?);
                }
                Form::Enum(variants)
            }
        };
        Some(Self { parameters, form })
    }
}

impl Field {
    /// The field `written`, the `at`th of its struct or variant, named
    /// when `record`.
    fn of(written: &str, at: usize, record: bool) -> Option<Self> {
        let written = without_attributes(written);
        let (head, ty) = if record {
            let colon = top_colon(written)?;
            (written[..colon].trim(), written[colon + 1..].trim())
        } else {
            let public = written
                .strip_prefix("pub")
                .filter(|rest| rest.starts_with(char::is_whitespace));
            // A restricted field, as `pub(crate) u32`, is private to other
            // crates and its type follows its visibility's parentheses.
            let restricted = written
                .strip_prefix("pub(")
                .and_then(|rest| rest.split_once(')'))
                .map(|(_, ty)| ty.trim());
            match (public, restricted) {
                (Some(rest), _) => ("pub", rest.trim()),
                (None, Some(ty)) => ("pub(..)", ty),
                (None, None) => ("", written.trim()),
            }
        };
        let name = if record {
            head.split_whitespace().last()?.to_owned()
        } else {
            at.to_string()
        };
        let public = head == "pub"
            || head
                .strip_prefix("pub")
                .is_some_and(|rest| rest.starts_with(char::is_whitespace));
        (!ty.is_empty() || !public).then(|| Self {
            name,
            public,
            ty: ty.to_owned(),
        })
    }
}

impl Variant {
    /// The variant `range` of `text` writes.
    fn of(text: &str, range: Range<usize>) -> Option<Self> {
        let whole = &text[range.clone()];
        let written = without_attributes(whole);
        let non_exhaustive = whole[..whole.len() - written.len()].contains("non_exhaustive");
        let end = written
            .find(|character: char| !(character.is_alphanumeric() || character == '_'))
            .unwrap_or(written.len());
        let name = written[..end].to_owned();
        if name.is_empty() {
            return None;
        }
        let rest = written[end..].trim_start();
        let (fields, record) = match rest.chars().next() {
            Some(open @ ('(' | '{')) => {
                let close = if open == '(' { ')' } else { '}' };
                // The fields and the closing bracket, which ends the last.
                let inner = rest[1..].trim_end();
                inner.strip_suffix(close)?;
                let inner_tokens = polyglot::placed(inner);
                let fields = if inner_tokens.len() < 2 {
                    Vec::new()
                } else {
                    split(&inner_tokens, 0, inner_tokens.len() - 1)
                        .into_iter()
                        .enumerate()
                        .map(|(at, part)| {
                            let field = Field::of(&inner[part], at, open == '{')?;
                            // A variant's fields are as public as it is.
                            Some(Field {
                                public: true,
                                ..field
                            })
                        })
                        .collect::<Option<Vec<_>>>()?
                };
                (fields, open == '{')
            }
            _ => (Vec::new(), false),
        };
        Some(Self {
            name,
            fields,
            record,
            non_exhaustive,
        })
    }
}

/// `written` past its leading `#[..]` attributes.
fn without_attributes(written: &str) -> &str {
    let mut rest = written.trim_start();
    loop {
        // `split` leaves an attribute's `#` off its part, so a bracket
        // alone opens one too, but an array type's, as zeno's
        // `CustomSubpixel([f32; 3])`, holds a `;` an attribute's doesn't.
        let marked = rest.starts_with('#');
        let after = rest.strip_prefix('#').map_or(rest, str::trim_start);
        let Some(inner) = after.strip_prefix('[') else {
            return rest;
        };
        let mut depth = 1_usize;
        let mut end = None;
        let mut array = false;
        for (at, character) in inner.char_indices() {
            match character {
                '[' => depth += 1,
                ';' if depth == 1 => array = true,
                ']' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(at);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(end) = end.filter(|_| marked || !array) else {
            return rest;
        };
        rest = inner[end + 1..].trim_start();
    }
}

/// Where the `:` that ends a parameter's pattern or a field's name is in
/// `written`, past any `::`.
fn top_colon(written: &str) -> Option<usize> {
    let bytes = written.as_bytes();
    let mut depth = 0_usize;
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'(' | b'[' | b'{' | b'<' => depth += 1,
            b')' | b']' | b'}' | b'>' => depth = depth.saturating_sub(1),
            b':' if depth == 0
                && bytes.get(at + 1) != Some(&b':')
                && (at == 0 || bytes[at - 1] != b':') =>
            {
                return Some(at);
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    /// A trait object's `+ 'static` bound is no foreign lifetime, as the
    /// `Arc<dyn Fn() + Send + Sync + 'static>` of iced_core's `Waker`
    /// keeps; a `'static` borrow is one.
    #[test]
    fn a_trait_objects_static_bound_is_no_foreign_lifetime() {
        assert!(!super::foreign_lifetime(
            "Arc<dyn Fn() + Send + Sync + 'static>",
            &[]
        ));
        assert!(super::foreign_lifetime("&'static str", &[]));
        assert!(super::foreign_lifetime("Cow<'b, str>", &["'a"]));
    }

    /// A free generic function binds at each set of its own arguments a
    /// recorded call fixes (D1157.2), as log's `__private_api::log` at
    /// `[(), GlobalLogger]`, its tuple of `'static` borrows kept; one no
    /// record fixes binds nothing.
    #[test]
    fn a_free_generic_function_binds_at_each_recorded_set() {
        let text = "pub struct GlobalLogger;\n\
                    pub fn log<'a, K: KVs<'a>, L: Log>(logger: L, level: Level, \
                    loc: &(&str, &'static str), kvs: K) where L: Log {}\n\
                    pub fn unrecorded<T>(value: T) {}\n";
        let mut instances = super::Instances::new();
        instances
            .entry(format!("{}log", super::CALLED))
            .or_default()
            .insert(vec![
                ("0".to_owned(), "()".to_owned()),
                ("1".to_owned(), "GlobalLogger".to_owned()),
            ]);
        let bound = super::functions(text, &[], &|_| true, &instances);
        let expected = "<'a>(__a0: GlobalLogger, __a1: Level, __a2: &(&str, &'static str), \
                        __a3: ()) {\n    log::<(), GlobalLogger>(__a0, __a1, __a2, __a3)";
        assert!(bound.contains(expected), "{expected}\n{bound}");
        assert!(!bound.contains("unrecorded"), "{bound}");
    }

    /// A function that takes a `&'static str` binds, as iced_core's
    /// `Font::new(name)`, which a from-source `ICON_FONT` calls; one that
    /// takes another `'static` borrow binds nothing.
    #[test]
    fn a_function_taking_a_static_str_binds() {
        let text = "pub struct Font;\n\
                    impl Font {\n\
                        pub const fn new(name: &'static str) -> Font { Font }\n\
                        pub fn bytes(bytes: &'static [u8]) -> Font { Font }\n\
                    }\n";
        let bound = super::functions(text, &[], &|_| true, &super::Instances::new());
        assert!(
            bound.contains("(__a0: &'static str) -> Font {\n    Font::new(__a0)"),
            "{bound}"
        );
        assert!(!bound.contains("Font::bytes"), "{bound}");
    }

    /// A concrete impl's generic member binds at each set of its own
    /// arguments a recorded call fixes (D1157.2), beside its concrete
    /// members, which bind once.
    #[test]
    fn a_concrete_impls_generic_member_binds_at_each_recorded_set() {
        let text = "pub struct Limits;\n\
                    impl Limits {\n\
                        pub fn width(self, width: impl Into<Length>) -> Self { self }\n\
                        pub fn loose(&self) -> Self { Limits }\n\
                    }\n";
        let mut instances = super::Instances::new();
        instances
            .entry("impl#0".to_owned())
            .or_default()
            .insert(Vec::new());
        instances
            .entry("impl#0::width".to_owned())
            .or_default()
            .insert(vec![("0".to_owned(), "crate::Length".to_owned())]);
        let written = super::functions(text, &[], &|_| true, &instances);
        assert!(
            written.contains("__a1: crate::Length) -> Limits {\n    Limits::width(__a0, __a1)"),
            "{written}"
        );
        assert_eq!(written.matches("Limits::loose(").count(), 1, "{written}");
    }

    /// A method generic over a message, a borrowed `impl Trait` and a
    /// callable binds at the class, at the borrowed type and with a closure
    /// of its own at the callable's slot (D1131.2), as iced_core's
    /// `editor::State::update`.
    #[test]
    fn a_method_taking_a_callable_binds_at_a_closure_slot() {
        let text = "pub struct State;\n\
                    impl State {\n\
                        pub fn update<Message>(&mut self, editor: &impl Editor, \
                            binding: impl Fn(u8, (u8, u8)) -> Option<Message>) \
                            -> Option<Message> { None }\n\
                    }\n";
        let mut instances = super::Instances::new();
        instances
            .entry("impl#0".to_owned())
            .or_default()
            .insert(Vec::new());
        let set = [super::CLASS, "crate::Plain", super::SLOT]
            .iter()
            .enumerate()
            .map(|(position, ty)| (position.to_string(), (*ty).to_owned()))
            .collect();
        instances
            .entry("impl#0::update".to_owned())
            .or_default()
            .insert(set);
        let written = super::functions(text, &[], &|_| true, &instances);
        assert!(
            written.contains(
                "(__a0: &mut State, __a1: &crate::Plain, __a2: u8) -> Option<__RawrClassed> {\n    \
                 State::update::<__RawrClassed>(__a0, __a1, |_, _| loop { let _held = __a2; })\n}"
            ),
            "{written}"
        );
    }

    /// An inherent impl's public const and a module's public const bind
    /// by a read of their value, as a body run from source reads
    /// iced_core's `Size::ZERO`; a private one, a trait impl's and an
    /// unnamed one bind nothing (#2698).
    #[test]
    fn a_public_const_binds_by_a_read_of_its_value() {
        let text = "pub struct Size { pub width: f32 }\n\
                    impl Size {\n\
                        pub const ZERO: Size = Size { width: 0.0 };\n\
                        const HIDDEN: Self = Size { width: 1.0 };\n\
                    }\n\
                    impl Default for Size {\n\
                        const NONE: u8 = 0;\n\
                        fn default() -> Self { Size::ZERO }\n\
                    }\n\
                    pub const UNIT: f32 = 1.0;\n\
                    pub const _: () = ();\n";
        let written = super::functions(text, &[], &|_| true, &super::Instances::new());
        assert!(
            written.contains("() -> Size {\n    Size::ZERO\n}"),
            "{written}"
        );
        assert!(written.contains("() -> f32 {\n    UNIT\n}"), "{written}");
        for unbound in ["HIDDEN", "NONE", "-> ()"] {
            assert!(!written.contains(unbound), "{unbound}: {written}");
        }
    }

    /// An inherent impl of a generic type at concrete arguments binds its
    /// members by a turbofish, as iced_core's `impl Rectangle<f32>` binds
    /// `intersection` and `INFINITE`; a trait's impl for the instance and
    /// an impl with parameters bind none (#2698).
    #[test]
    fn an_inherent_impl_at_concrete_arguments_binds_its_members() {
        let text = "pub struct Rectangle<T = f32> { pub x: T }\n\
                    impl Rectangle<f32> {\n\
                        pub const INFINITE: Self = Rectangle { x: 0.0 };\n\
                        pub fn intersection(&self, other: &Rectangle<f32>) -> Option<Rectangle<f32>> { None }\n\
                    }\n\
                    impl From<Rectangle<u32>> for Rectangle<f32> {\n\
                        fn from(rectangle: Rectangle<u32>) -> Self { Rectangle { x: 0.0 } }\n\
                    }\n";
        let written = super::functions(text, &[], &|_| true, &super::Instances::new());
        assert!(
            written.contains("Rectangle::<f32>::intersection(__a0, __a1)"),
            "{written}"
        );
        assert!(
            written.contains("-> Rectangle<f32> {\n    Rectangle::<f32>::INFINITE\n}"),
            "{written}"
        );
        assert!(!written.contains("::from("), "{written}");
    }

    /// A concrete struct or enum the module binds binds one structural
    /// row per public field and per variant (D1157.2), a touched member of
    /// a generic one binds at its fixed instance, its literal by a
    /// turbofish, and a refused member binds no more.
    #[test]
    fn a_bound_type_binds_a_row_per_public_field_and_variant() {
        let text = "pub struct Tree {\n    pub size: Size,\n    /// Its children.\n    pub children: Vec<Tree>,\n    state: u8,\n    pub shade: fn(f32) -> f32,\n}\n\
                    pub struct Pair(pub u8, u8);\n\
                    pub enum Shape { Dot, #[default] Line(u32, Size), Area { w: u32 } }\n\
                    pub struct Size<T = f32> { pub width: T, pub height: T }\n";
        let mut instances = super::Instances::new();
        instances
            .entry(format!("{}Size", super::TOUCH))
            .or_default()
            .insert(vec![
                (super::MEMBER.to_owned(), "width".to_owned()),
                ("T".to_owned(), "f32".to_owned()),
            ]);
        instances
            .entry(format!("{}Size", super::TOUCH))
            .or_default()
            .insert(vec![
                (super::MEMBER.to_owned(), String::new()),
                ("T".to_owned(), "u32".to_owned()),
            ]);
        instances
            .entry(format!("{}Shape", super::REFUSED))
            .or_default()
            .insert(vec![("Area".to_owned(), String::new())]);
        let written = super::functions(text, &[], &|_| true, &instances);
        for bound in [
            "fn __rawr_bind_1(__a0: &Tree) {\n    let _field = &__a0.size;\n}",
            "let _field = &__a0.children;",
            "(__a0: &Pair) {\n    let _field = &__a0.0;\n}",
            "() -> Shape {\n    Shape::Dot\n}",
            "(__a0: u32, __a1: Size) -> Shape {\n    Shape::Line(__a0, __a1)\n}",
            "(__a0: &Size<f32>) {\n    let _field = &__a0.width;\n}",
            "(__a0: u32, __a1: u32) -> Size<u32> {\n    Size::<u32> { width: __a0, height: __a1 }\n}",
            "// __rawr_binds Tree.children\n",
        ] {
            assert!(written.contains(bound), "{bound}\n{written}");
        }
        for unbound in [
            "__a0.state",
            "__a0.shade",
            "__a0.1",
            "Shape::Area",
            "__a0.height",
        ] {
            assert!(!written.contains(unbound), "{unbound}\n{written}");
        }
    }

    /// A struct's literal a body of its crate writes, which the check
    /// refused as the type's `.` row, binds no more, as polars_arrow's
    /// `Record` that every round refused again (#2904).
    #[test]
    fn a_refused_literal_binds_no_more() {
        let text = "pub struct Record {\n    columns: u8,\n    fields: u16,\n}\n";
        let mut instances = super::Instances::new();
        instances
            .entry(format!("{}Record", super::TOUCH))
            .or_default()
            .insert(vec![(super::MEMBER.to_owned(), String::new())]);
        let literal = "Record { columns: __a0, fields: __a1 }";
        let written = super::functions(text, &[], &|_| true, &instances);
        assert!(written.contains(literal), "{written}");
        instances
            .entry(format!("{}Record", super::REFUSED))
            .or_default()
            .insert(vec![(String::new(), String::new())]);
        let written = super::functions(text, &[], &|_| true, &instances);
        assert!(!written.contains(literal), "{written}");
    }

    /// A module binds its own type's derives only for a type the direct
    /// dependencies make nameable, which the set marks (D1158.2).
    #[test]
    fn a_types_own_derives_bind_only_for_a_seed() {
        let text = "#[derive(Clone)]\npub struct Seed;\n#[derive(Clone)]\npub struct Tail;\n";
        let mut instances = super::Instances::new();
        instances
            .entry(format!("{}Seed", super::DERIVED))
            .or_default()
            .insert(Vec::new());
        let written = super::functions(text, &[], &|_| true, &instances);
        assert!(
            written.contains("<Seed as Clone>::clone(__a0)"),
            "{written}"
        );
        assert!(!written.contains("<Tail as Clone>"), "{written}");
    }

    /// A generic seed type of a private module, re-exported at its crate's
    /// root, binds its derives at the path the build binds it at, as
    /// iced_core's `rectangle::Rectangle` is `Rectangle` at the root: its
    /// module's own name reads through the module's registry, which holds
    /// none of a generic type's derived members (D1156.1, D1158.2).
    #[test]
    fn a_private_modules_generic_seed_binds_its_default_at_its_public_path() {
        let text = "#[derive(Debug, Clone, Default)]\n\
                    pub struct Rectangle<T = f32> { pub x: T }\n";
        let mut instances = super::Instances::new();
        instances
            .entry(format!("{}Rectangle", super::DERIVED))
            .or_default()
            .insert(vec![
                ("T".to_owned(), "f32".to_owned()),
                (
                    super::BOUND.to_owned(),
                    "__rawr_source_shapes::Rectangle".to_owned(),
                ),
            ]);
        let written = super::functions(text, &[], &|_| true, &instances);
        assert!(
            written.contains(
                "() -> __rawr_source_shapes::Rectangle<f32> {\n    \
                 <__rawr_source_shapes::Rectangle<f32> as Default>::default()\n}"
            ),
            "{written}"
        );
        assert!(!written.contains("<Rectangle<f32> as"), "{written}");
    }

    /// A generic seed type's derives bind at each instance the
    /// configuration fixes, as `Option::unwrap_or_default` calls iced's
    /// `Rectangle<f32>`'s derived `Default` (D1158.2).
    #[test]
    fn a_generic_seeds_derives_bind_at_each_fixed_instance() {
        let text = "#[derive(Debug, Clone, Default)]\n\
                    pub struct Rectangle<T = f32> { pub x: T }\n";
        let mut instances = super::Instances::new();
        let derived = instances
            .entry(format!("{}Rectangle", super::DERIVED))
            .or_default();
        derived.insert(Vec::new());
        derived.insert(vec![("T".to_owned(), "f32".to_owned())]);
        let written = super::functions(text, &[], &|_| true, &instances);
        for bound in [
            "() -> Rectangle<f32> {\n    <Rectangle<f32> as Default>::default()\n}",
            "<Rectangle<f32> as Clone>::clone(__a0)",
        ] {
            assert!(written.contains(bound), "{bound}\n{written}");
        }
        assert!(!written.contains("<Rectangle as "), "{written}");
    }

    /// A tuple variant whose field's type starts with `[` binds with that
    /// type, as zeno's `Format::CustomSubpixel([f32; 3])`, which read as an
    /// attribute and bound with no type (#2698).
    #[test]
    fn a_tuple_variants_array_field_keeps_its_type() {
        let text = "pub enum Format { Alpha, CustomSubpixel([f32; 3]) }\n";
        let written = super::functions(text, &[], &|_| true, &Default::default());
        assert!(
            written.contains("(__a0: [f32; 3]) -> Format {\n    Format::CustomSubpixel(__a0)\n}"),
            "{written}"
        );
    }

    /// A concrete function or struct literal whose signature has a raw
    /// pointer binds nothing, since a program can't write the type, nor
    /// does one whose signature rawr's parser can't read, and its
    /// neighbour still binds.
    /// A generic impl's generic method at a fixed instance binds once at
    /// each set of its own arguments a recorded call fixes (D1131.2), its
    /// `impl Trait` and explicit parameters written as their types.
    #[test]
    fn a_generic_member_binds_at_each_set_of_its_own_arguments() {
        let text = "pub struct Renderer<A>(A);\n\
                    impl<A: Draw> Paint for Renderer<A> {\n\
                        fn fill(&mut self, quad: Quad, background: impl Into<Background>) {}\n\
                        fn tinted<'a, T: Into<Color>>(&'a self, tint: T) -> &'a A { &self.0 }\n\
                        fn untouched(&self, value: impl Into<u8>) {}\n\
                    }\n";
        let mut instances = super::Instances::new();
        instances
            .entry("impl#0".to_owned())
            .or_default()
            .insert(vec![("A".to_owned(), "crate::Wgpu".to_owned())]);
        for (member, types) in [
            ("impl#0::fill", ["crate::Color"].as_slice()),
            ("impl#0::fill", ["crate::Background"].as_slice()),
            ("impl#0::tinted", ["crate::Color"].as_slice()),
        ] {
            instances.entry(member.to_owned()).or_default().insert(
                types
                    .iter()
                    .enumerate()
                    .map(|(at, ty)| (at.to_string(), (*ty).to_owned()))
                    .collect(),
            );
        }
        let bound = super::functions(text, &[], &|_| true, &instances);

        for expected in [
            "(__a0: &mut Renderer<crate::Wgpu>, __a1: Quad, __a2: crate::Color) {\n    \
             <Renderer<crate::Wgpu> as Paint>::fill(__a0, __a1, __a2)",
            "__a2: crate::Background) {",
            "<'a>(__a0: &'a Renderer<crate::Wgpu>, __a1: crate::Color) -> &'a crate::Wgpu {\n    \
             <Renderer<crate::Wgpu> as Paint>::tinted::<crate::Color>(__a0, __a1)",
        ] {
            assert!(bound.contains(expected), "{expected}\n{bound}");
        }
        assert!(!bound.contains("untouched"), "{bound}");
    }

    #[test]
    fn an_opaque_types_planned_member_is_called_on_its_producers_value() {
        let text = "pub struct Layout<'a>(&'a [u8]);\n\
                    impl<'a> Layout<'a> {\n\
                        pub fn iter(self, children: &'a [u8]) -> impl Iterator<Item = &'a u8> { children.iter() }\n\
                    }\n\
                    pub fn evens() -> impl Iterator<Item = u8> { (0..4).map(|n| n * 2) }\n";
        let mut instances = super::Instances::new();
        for (producer, member) in [
            ("impl#0::iter", "next"),
            ("impl#0::iter", "count"),
            ("evens", "next"),
        ] {
            instances
                .entry(format!("{}{producer}", super::OPAQUE))
                .or_default()
                .insert(vec![(member.to_owned(), String::new())]);
        }
        let bound = super::functions(text, &[], &|_| true, &instances);
        for expected in [
            "<'a>(__a0: Layout<'a>, __a1: &'a [u8]) {\n    Layout::iter(__a0, __a1).next();",
            "Layout::iter(__a0, __a1).count();",
            "() {\n    evens().next();",
        ] {
            assert!(bound.contains(expected), "{expected}\n{bound}");
        }
    }

    #[test]
    fn a_function_with_a_raw_pointer_binds_nothing() {
        let text = "pub fn aligned(ptr: *const (), align: usize) -> bool { true }\n\
                    pub struct Batch { pub at: *mut i32, pub count: usize }\n\
                    pub fn odd(value: u8) -> impl ~const Clone { value }\n\
                    pub fn widened(value: u8) -> u16 { value.into() }\n";
        let bound = super::functions(text, &[], &|_| true, &Default::default());
        assert!(
            !bound.contains("aligned") && !bound.contains("*mut"),
            "{bound}"
        );
        assert!(bound.contains("widened("), "{bound}");
    }

    /// A method whose output holds a `&mut` rawr's check refuses, as
    /// iced_graphics' `Stack::current_mut` gives `(&mut T, Transformation)`,
    /// binds nothing, and a `&mut self` method that gives `&mut T` binds
    /// (D1156.4).
    /// A touched private field is one place, at each instance a recorded
    /// touch names, of a generic struct or a concrete one: its borrows and
    /// its store, which the runner reaches at the offset rustc recorded
    /// (D1193.3, D1197.3), the class's too, which the runner's root binds
    /// and rustc's layout of is recorded at.
    #[test]
    fn a_touched_private_field_binds_its_place() {
        let text = "pub struct MinHeap<T> { data: Vec<T> }\n\
                    pub struct Counter { count: u64 }\n";
        let mut instances = super::Instances::new();
        for (name, arguments) in [
            ("MinHeap", vec![("T", "(u64, usize)")]),
            ("MinHeap", vec![("T", super::CLASS)]),
            ("Counter", vec![]),
        ] {
            let field = if name == "Counter" { "count" } else { "data" };
            instances
                .entry(format!("{}{name}", super::TOUCH))
                .or_default()
                .insert(
                    std::iter::once((super::MEMBER.to_owned(), field.to_owned()))
                        .chain(
                            arguments
                                .into_iter()
                                .map(|(p, t)| (p.to_owned(), t.to_owned())),
                        )
                        .collect(),
                );
        }
        // A type of a private module is named by the path its set binds
        // it at, as iced_core's `size::Size` by its crate root's
        // re-export, its public field as its private one.
        let text = format!("{text}pub struct Size<T> {{ pub width: T }}\npub struct Tag(u64);\n");
        // A literal its crate writes of a struct with a private field.
        instances
            .entry(format!("{}Tag", super::TOUCH))
            .or_default()
            .insert(vec![(super::MEMBER.to_owned(), String::new())]);
        instances
            .entry(format!("{}Size", super::TOUCH))
            .or_default()
            .insert(
                [
                    (super::MEMBER, "width"),
                    ("T", "f32"),
                    (super::BOUND, "__rawr_source_core::Size"),
                ]
                .map(|(key, value)| (key.to_owned(), value.to_owned()))
                .to_vec(),
            );
        let bound = super::functions(&text, &[], &|_| false, &instances);
        for expected in [
            "(__a0: &__rawr_source_core::Size<f32>) {\n    let _field = &__a0.width;\n}",
            "(__a0: u64) -> Tag {\n    Tag(__a0)\n}",
            "(__a0: &mut __rawr_source_core::Size<f32>, __a1: f32) {\n    __a0.width = __a1;\n}",
            "(__a0: &MinHeap<(u64, usize)>) {\n    let _field = &__a0.data;\n}",
            "(__a0: &mut MinHeap<(u64, usize)>) {\n    let _field = &mut __a0.data;\n}",
            "(__a0: &mut MinHeap<(u64, usize)>, __a1: Vec<(u64, usize)>) {\n    __a0.data = __a1;\n}",
            "(__a0: &mut Counter) {\n    let _field = &mut __a0.count;\n}",
            "(__a0: &mut Counter, __a1: u64) {\n    __a0.count = __a1;\n}",
        ] {
            assert!(bound.contains(expected), "{expected}\n{bound}");
        }
        let classed = format!(
            "(__a0: &mut MinHeap<{}>) {{\n    let _field = &mut __a0.data;\n}}",
            super::CLASS
        );
        assert!(bound.contains(&classed), "{bound}");
        assert!(
            bound.contains(&format!("struct {};", super::CLASS)),
            "{bound}"
        );
    }

    /// An enum's variant a private generic body makes or matches at the
    /// runner's class binds there, as iced_widget's `Action<Message>` that
    /// its private `perform` matches at the program's `Message`; a
    /// struct's public field there binds nothing, as euclid's
    /// `Rect<T, U>::origin`, which the generator would read as a copy
    /// (D1157.2, D1159.3).
    #[test]
    fn a_variant_at_the_class_binds_and_a_public_field_there_does_not() {
        let text = "pub enum Action<Message> { None, Custom(Message) }\n\
                    pub struct Rect<T> { pub origin: T }\n";
        let mut instances = super::Instances::new();
        for (name, member) in [("Action", "None"), ("Action", "Custom"), ("Rect", "origin")] {
            let parameter = if name == "Action" { "Message" } else { "T" };
            instances
                .entry(format!("{}{name}", super::TOUCH))
                .or_default()
                .insert(
                    [(super::MEMBER, member), (parameter, super::CLASS)]
                        .map(|(key, value)| (key.to_owned(), value.to_owned()))
                        .to_vec(),
                );
        }
        let bound = super::functions(text, &[], &|_| false, &instances);
        for expected in [
            "() -> Action<__RawrClassed> {\n    Action::None\n}",
            "(__a0: __RawrClassed) -> Action<__RawrClassed> {\n    Action::Custom(__a0)\n}",
            "\nstruct __RawrClassed;\n",
        ] {
            assert!(bound.contains(expected), "{expected}\n{bound}");
        }
        assert!(!bound.contains("Rect<__RawrClassed>"), "{bound}");
    }

    /// A literal a crate body writes of a struct with a lifetime
    /// parameter binds at that lifetime, the binding's own, as iced_core's
    /// `input::Layout<'a>` with `placeholder: &'a str` that iced_widget's
    /// combo_box builds; a field of another lifetime binds nothing.
    #[test]
    fn a_touched_literal_of_a_struct_with_a_lifetime_binds_at_it() {
        let text = "pub struct Layout<'a> { pub width: u32, pub placeholder: &'a str }\n\
                    pub struct Fixed<'a> { pub name: &'static str, pub label: &'a str }\n";
        let mut instances = super::Instances::new();
        for name in ["Layout", "Fixed"] {
            instances
                .entry(format!("{}{name}", super::TOUCH))
                .or_default()
                .insert(
                    [
                        (super::MEMBER, ""),
                        (super::BOUND, &format!("__rawr_source_core::{name}")),
                    ]
                    .map(|(key, value)| (key.to_owned(), value.to_owned()))
                    .to_vec(),
                );
        }
        let bound = super::functions(text, &[], &|_| false, &instances);
        let expected = "<'a>(__a0: u32, __a1: &'a str) -> __rawr_source_core::Layout<'a> {\n    \
                        __rawr_source_core::Layout { width: __a0, placeholder: __a1 }\n}";
        assert!(bound.contains(expected), "{expected}\n{bound}");
        assert!(!bound.contains("Fixed"), "{bound}");
    }

    /// Each public field of a concrete struct with a lifetime parameter
    /// binds its borrow at that lifetime, the binding's own, as iced_core's
    /// `editor::Line<'a>`, whose `text: Cow<'a, str>` its from-source
    /// `Input::update` reads; an enum with one binds no variant yet.
    #[test]
    fn a_public_field_of_a_struct_with_a_lifetime_binds_at_it() {
        let text = "pub struct Line<'a> { pub text: Cow<'a, str>, pub ending: u8 }\n\
                    pub enum Part<'a> { Whole(&'a str) }\n";
        let bound = super::functions(text, &[], &|_| true, &super::Instances::new());
        for field in ["text", "ending"] {
            let expected = format!("<'a>(__a0: &Line<'a>) {{\n    let _field = &__a0.{field};\n}}");
            assert!(bound.contains(&expected), "{expected}\n{bound}");
        }
        assert!(!bound.contains("Part::Whole"), "{bound}");
    }

    /// A recorded call of a trait's member at a type a `macro_rules!`
    /// writes, as iced_core's `bitflags!` writes `Modifiers`, binds through
    /// the trait from the record alone: no item of the module's text
    /// declares the type (D1157.2).
    #[test]
    fn a_trait_call_at_a_type_a_macro_writes_binds_through_the_trait() {
        let text = "bitflags! {\n    #[derive(Clone, Copy, Default, PartialEq)]\n    \
                    pub struct Modifiers: u32 { const SHIFT = 1; }\n}\n";
        let mut instances = super::Instances::new();
        instances
            .entry(format!("{}Modifiers::default", super::TRAITED))
            .or_default()
            .insert(vec![
                (super::TRAIT.to_owned(), "core::default::Default".to_owned()),
                (String::new(), "fn default() -> Self".to_owned()),
            ]);
        instances
            .entry(format!("{}Modifiers::eq", super::TRAITED))
            .or_default()
            .insert(vec![
                (super::TRAIT.to_owned(), "core::cmp::PartialEq".to_owned()),
                (
                    String::new(),
                    "fn eq(&self, other: &Rhs) -> bool".to_owned(),
                ),
                ("Rhs".to_owned(), "Self".to_owned()),
            ]);
        let bound = super::functions(text, &[], &|_| true, &instances);
        assert!(
            bound.contains("() -> Modifiers {\n    <Modifiers as Default>::default()"),
            "{bound}"
        );
        assert!(
            bound.contains("(__a0: &Modifiers, __a1: &Modifiers) -> bool"),
            "{bound}"
        );
        let members = super::impl_members(
            text,
            [format!("{}Modifiers::default", super::TRAITED).as_str()].into_iter(),
        );
        assert_eq!(members, ["Modifiers::default"]);
    }

    /// A recorded call of a member of the type's own impl at a type a
    /// `macro_rules!` writes, as iced_core's `Modifiers::shift` beside its
    /// `bitflags!`, binds by the type from the record alone, in a module
    /// that re-exports the type, whose text writes neither (D1157.2).
    #[test]
    fn an_inherent_call_at_a_type_a_macro_writes_binds_by_the_type() {
        let text = "mod modifiers;\npub use modifiers::Modifiers;\n";
        let mut instances = super::Instances::new();
        let entry = format!("{}Modifiers::shift", super::INHERENT);
        instances
            .entry(entry.clone())
            .or_default()
            .insert(vec![(String::new(), "fn shift(self) -> bool".to_owned())]);
        let bound = super::functions(text, &[], &|_| true, &instances);
        assert!(
            bound.contains("(__a0: Modifiers) -> bool {\n    Modifiers::shift(__a0)"),
            "{bound}"
        );
        let members = super::impl_members(text, [entry.as_str()].into_iter());
        assert_eq!(members, ["Modifiers::shift"]);
    }

    /// A trait impl of a type with a lifetime parameter binds each method
    /// at the type's own lifetime, as unicode_segmentation's `impl<'a>
    /// Iterator for Graphemes<'a>` gives `next`; a method whose output
    /// borrows its receiver, or whose other input names a lifetime, binds
    /// nothing.
    #[test]
    fn a_trait_impl_of_a_type_at_its_lifetime_binds_at_it() {
        let text = "pub struct Graphemes<'a> { string: &'a str }\n\
                    impl<'a> Iterator for Graphemes<'a> {\n    \
                        type Item = &'a str;\n    \
                        fn next(&mut self) -> Option<&'a str> { None }\n}\n\
                    pub trait Marked<'b> { fn first(&self) -> &str; fn after(&self, by: &'b str) -> u8; }\n\
                    impl<'a> Marked<'a> for Graphemes<'a> {\n    \
                        fn first(&self) -> &str { self.string }\n    \
                        fn after(&self, by: &'a str) -> u8 { 0 }\n}\n";
        let wanted =
            |name: &str| matches!(name, "impl#0::next" | "impl#1::first" | "impl#1::after");
        let written = super::functions(text, &[], &wanted, &super::Instances::new());
        let expected = "<'a>(__a0: &mut Graphemes<'a>) -> Option<&'a str> {\n    \
                        <Graphemes<'a> as Iterator>::next(__a0)\n}";
        assert!(written.contains(expected), "{expected}\nin\n{written}");
        for unbound in ["::first(", "::after("] {
            assert!(!written.contains(unbound), "{unbound}\nin\n{written}");
        }
    }

    #[test]
    fn a_method_whose_output_holds_a_refused_mut_binds_nothing() {
        let text = "pub struct Stack { layer: u8, scale: f32 }\n\
                    impl Stack { pub fn current_mut(&mut self) -> (&mut u8, f32) { (&mut self.layer, self.scale) }\n\
                    pub fn layer_mut(&mut self) -> &mut u8 { &mut self.layer } }\n";
        let bound = super::functions(text, &[], &|_| true, &Default::default());
        assert!(!bound.contains("current_mut"), "{bound}");
        assert!(bound.contains("layer_mut"), "{bound}");
    }

    /// A module's static, struct, function, inherent method and trait
    /// impl's method each get a function that names it, a private method
    /// none, as it runs from source (D1197.2), and nothing of a private
    /// type, and so does each
    /// derive of its concrete types and of a type it names from elsewhere,
    /// and each method of that type's concrete trait impls, its names
    /// spelled by the module's paths to them. An impl with a name the
    /// module has no path to, or a method no binding can spell, is left
    /// out with its rule.
    /// A function whose parameter's `cfg` holds at the target is bound with
    /// that parameter alone, and one whose parameter names a feature is
    /// left out with why, which the configuration's refusals keep by the
    /// item's key (#2698).
    #[test]
    fn a_parameter_cfg_binds_at_the_target_or_is_left_out_with_why() {
        let text = "pub fn set(#[cfg(unix)] fd: u32, #[cfg(windows)] fd: u64) -> u8 { 0 }\n\
                    pub fn by_feature(#[cfg(feature = \"x\")] fd: u32) -> u8 { 0 }\n";
        let (written, left_out) =
            super::functions_left_out(text, &[], &|_| true, &super::Instances::new());
        let held = if cfg!(unix) { "u32" } else { "u64" };
        assert!(
            written.contains(&format!("(__a0: {held}) -> u8")),
            "{written}"
        );
        assert!(!written.contains("by_feature("), "{written}");
        assert!(
            left_out
                .iter()
                .any(|(key, reason)| key == "by_feature" && reason.contains("can't settle")),
            "{left_out:?}"
        );
    }

    #[test]
    fn each_concrete_item_is_named_by_a_function() {
        let text = "pub static SHADED: Counter = Counter { count: 0 };\n\
                    #[derive(Debug, Clone, Default)]\n\
                    pub struct Style { pub tint: Tint, pub order: usize }\n\
                    fn darken(tint: Tint) -> Tint { tint }\n\
                    impl Style { pub fn order(&self) -> usize { self.order } fn kept(&self) -> usize { 0 } }\n\
                    #[derive(Clone)]\n\
                    struct Cache { hit: bool }\n\
                    impl Cache { pub fn hit(&self) -> bool { self.hit } }\n\
                    fn cached() -> Cache { Cache { hit: true } }\n\
                    impl From<[u8; 3]> for Tint { fn from([r, g, b]: [u8; 3]) -> Self { Tint { r, g, b } } }\n";
        let border = "#[derive(Debug, Clone, Copy, PartialEq, Default)]\n\
                      pub struct Border { pub width: f32 }\n\
                      impl From<f32> for Border { fn from(width: f32) -> Self { Border { width } } }\n\
                      impl From<[u16; 2]> for Border { fn from(p: [u16; 2]) -> Border { Border { width: 0.0 } } }\n\
                      impl From<Pixels> for Border { fn from(p: Pixels) -> Self { Border { width: p.0 } } }\n\
                      impl fmt::Display for Border { fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { Ok(()) } }\n\
                      impl From<Hidden> for Border { fn from(_: Hidden) -> Self { Border { width: 0.0 } } }\n\
                      impl Catalog for Border { type Class = u8; fn style(&self, class: &Self::Class) -> u8 { *class } }\n\
                      impl Palette for Border { type Class<'a> = &'a u8; fn default<'a>() -> Self::Class<'a> { &0 } }\n\
                      impl Shade for Border { fn shade(&self, class: &Self::Tone) -> u8 { 0 } }\n\
                      impl<T> From<Vec<T>> for Border { fn from(_: Vec<T>) -> Self { Border { width: 0.0 } } }\n\
                      #[derive(Default)]\n\
                      pub struct Wrap<T>(T);\n\
                      #[derive(Default, Clone)]\n\
                      pub struct Frame<T = f32> { pub x: T }\n\
                      #[derive(Default)]\n\
                      pub(crate) struct Cache { x: u8 }\n";
        // The naming module writes `Border` as `Edge`, and reaches `Pixels`
        // and `fmt` by paths of its own; it has none to `Hidden`.
        let spell = |name: &str| match name {
            "Border" => Some("Edge".to_owned()),
            "Pixels" => Some("crate::core::Pixels".to_owned()),
            "fmt" => Some("std::fmt".to_owned()),
            "Catalog" => Some("crate::Catalog".to_owned()),
            "Palette" => Some("crate::Palette".to_owned()),
            "Shade" => Some("crate::Shade".to_owned()),
            _ => None,
        };
        let imported = super::derived(border, "Border", &spell).unwrap();
        assert!(super::derived(border, "Wrap", &spell).is_none());
        // A type its crate restricts is no other crate's to name.
        let cache = |name: &str| (name == "Cache").then(|| "Cache".to_owned());
        assert!(super::derived(border, "Cache", &cache).is_none());
        // `Frame` alone is `Frame<f32>`, whose derives the module binds.
        let frame = |name: &str| (name == "Frame").then(|| "Frame".to_owned());
        let framed = super::functions(
            "",
            &[super::derived(border, "Frame", &frame).unwrap()],
            &|_| true,
            &Default::default(),
        );
        assert!(
            framed.contains("() -> Frame {\n    <Frame as Default>::default()\n}"),
            "{framed}"
        );
        assert_eq!(
            imported.excluded(),
            [
                ("From<Hidden> for Border".to_owned(), super::UNNAMED),
                ("Shade for Border".to_owned(), super::PROJECTED),
            ]
        );
        // `Style` is a type the direct dependencies make nameable, so the
        // module binds its derives (D1158.2).
        let mut seeds = super::Instances::new();
        seeds
            .entry(format!("{}Style", super::DERIVED))
            .or_default()
            .insert(Vec::new());
        let bound = super::functions(text, &[imported], &|_| true, &seeds);
        for expected in [
            "() -> &'static Counter {\n    &SHADED\n}",
            "(__a0: Tint, __a1: usize) -> Style {\n    Style { tint: __a0, order: __a1 }\n}",
            "(__a0: Tint) -> Tint {\n    darken(__a0)\n}",
            "(__a0: &Style) -> usize {\n    Style::order(__a0)\n}",
            "(__a0: &Style) -> Style {\n    <Style as Clone>::clone(__a0)\n}",
            "() -> Style {\n    <Style as Default>::default()\n}",
            "(__a0: [u8; 3]) -> Tint {\n    <Tint as From<[u8; 3]>>::from(__a0)\n}",
            "() -> Edge {\n    <Edge as Default>::default()\n}",
            "(__a0: &Edge) -> Edge {\n    <Edge as Clone>::clone(__a0)\n}",
            "(__a0: &Edge, __a1: &Edge) -> bool {\n    <Edge as PartialEq>::eq(__a0, __a1)\n}",
            "(__a0: f32) -> Edge {\n    <Edge as From<f32>>::from(__a0)\n}",
            "(__a0: [u16; 2]) -> Edge {\n    <Edge as From<[u16; 2]>>::from(__a0)\n}",
            "(__a0: crate::core::Pixels) -> Edge {\n    <Edge as From<crate::core::Pixels>>::from(__a0)\n}",
            "<'a>() -> &'a u8 {\n    <Edge as crate::Palette>::default()\n}",
            "(__a0: &Edge, __a1: &u8) -> u8 {\n    <Edge as crate::Catalog>::style(__a0, __a1)\n}",
            "(__a0: &Edge, __a1: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {\n    <Edge as std::fmt::Display>::fmt(__a0, __a1)\n}",
        ] {
            assert!(bound.contains(expected), "{expected}\nin\n{bound}");
        }
        assert!(!bound.contains("kept("), "{bound}");
        // A generic impl is left to the program's uses, and nothing of a
        // private type is bound.
        assert!(!bound.contains("Vec"), "{bound}");
        assert!(!bound.contains("Cache"), "{bound}");
    }

    /// A unit struct binds its literal, as log's `pub struct GlobalLogger;`
    /// that its `log!` rules build in a crate's body; a tuple struct binds
    /// none here.
    #[test]
    fn a_unit_struct_binds_its_literal() {
        let text = "pub struct GlobalLogger;\npub struct Pair(pub u8, pub u8);\n";
        let written = super::functions(text, &[], &|_| true, &Default::default());
        assert!(
            written.contains("() -> GlobalLogger {\n    GlobalLogger\n}"),
            "{written}"
        );
        assert!(!written.contains("-> Pair"), "{written}");
    }

    /// A trait impl's method that lends a type at `'static` mutably binds,
    /// as its `&` sibling does: iced_wgpu's `configure_surface(&mut self,
    /// surface: &mut Self::Surface, ..)`, whose `Surface` is
    /// `wgpu::Surface<'static>`, has an adapter that leases it at
    /// `'static`.
    #[test]
    fn a_method_that_lends_a_static_type_mutably_binds() {
        let text = "pub struct Surface<'a>(&'a u8);\npub struct Compositor;\n\
                    pub trait Draw { type Surface; fn configure(&mut self, surface: &mut Self::Surface, width: u32); \
                    fn present(&self, surface: &Self::Surface); }\n\
                    impl Draw for Compositor {\n    type Surface = Surface<'static>;\n    \
                        fn configure(&mut self, surface: &mut Self::Surface, width: u32) {}\n    \
                        fn present(&self, surface: &Self::Surface) {}\n}\n";
        let written = super::functions(text, &[], &|_| true, &Default::default());
        assert!(written.contains("::configure("), "{written}");
        assert!(written.contains("::present("), "{written}");
        assert!(written.contains("&Surface<'static>"), "{written}");
    }

    /// A trait impl binds a member its trait provides that its prepared
    /// set names, through the trait, at the trait's declaration with the
    /// impl's types: std's `PartialOrd::le`, as log's `impl
    /// PartialOrd<LevelFilter> for Level` gives `lvl <= STATIC_MAX_LEVEL`,
    /// and a crate trait's provided `lighter`. A demand reads them as
    /// `Level::le`. A provided member no set names binds nothing.
    #[test]
    fn a_trait_impls_provided_member_binds_through_its_trait() {
        let text = "pub enum Level { Warn }\npub enum Filter { Off }\n\
                    impl PartialOrd<Filter> for Level {\n    \
                        fn partial_cmp(&self, other: &Filter) -> Option<core::cmp::Ordering> { None }\n}\n\
                    impl PartialEq<Filter> for Level { fn eq(&self, other: &Filter) -> bool { true } }\n\
                    pub trait Shade { fn base(&self) -> u8; fn lighter(&self, by: u8) -> u8 { self.base() + by } }\n\
                    impl Shade for Level { fn base(&self) -> u8 { 1 } }\n";
        let wanted = |name: &str| matches!(name, "impl#0::le" | "impl#2::lighter");
        let mut instances = super::Instances::new();
        for (key, declaration, parameters) in [
            (
                "impl#0::le",
                "fn le(&self, other: &Rhs) -> bool",
                &[("Rhs", "Self")][..],
            ),
            (
                "impl#0::lt",
                "fn lt(&self, other: &Rhs) -> bool",
                &[("Rhs", "Self")][..],
            ),
            (
                "impl#2::lighter",
                "fn lighter(&self, by: u8) -> u8",
                &[][..],
            ),
        ] {
            let set = std::iter::once((String::new(), declaration.to_owned()))
                .chain(
                    parameters
                        .iter()
                        .map(|(name, default)| ((*name).to_owned(), (*default).to_owned())),
                )
                .collect::<Vec<_>>();
            instances
                .entry(format!("{}{key}", super::PROVIDED))
                .or_default()
                .insert(set);
        }
        let written = super::functions(text, &[], &wanted, &instances);
        for expected in [
            "(__a0: &Level, __a1: &Filter) -> bool {\n    <Level as PartialOrd<Filter>>::le(__a0, __a1)\n}",
            "(__a0: &Level, __a1: u8) -> u8 {\n    <Level as Shade>::lighter(__a0, __a1)\n}",
        ] {
            assert!(written.contains(expected), "{expected}\nin\n{written}");
        }
        for unnamed in ["::lt(", "::ne(", "::partial_cmp(", "::base("] {
            assert!(!written.contains(unnamed), "{unnamed}\nin\n{written}");
        }
        let members = super::impl_members(text, ["impl#0::le"].into_iter());
        assert!(members.contains(&"Level::le".to_owned()), "{members:?}");
    }

    /// `from` of a std `From<X>` impl for a primitive binds through the
    /// trait, and its demand names `X`'s `into`, as rustc's `Into` comes
    /// from `From`: iced_core's `impl From<Pixels> for f32`, which a
    /// from-source `f32::from(text_line_height)` reads. An impl for a
    /// crate type names no `into`.
    #[test]
    fn a_std_from_impl_for_a_primitive_names_its_sources_into() {
        let text = "pub struct Pixels(pub f32);\n\
                    impl From<f32> for Pixels { fn from(amount: f32) -> Self { Pixels(amount) } }\n\
                    impl From<Pixels> for f32 { fn from(pixels: Pixels) -> f32 { pixels.0 } }\n";
        let written = super::functions(text, &[], &|_| true, &super::Instances::new());
        assert!(
            written.contains("(__a0: Pixels) -> f32 {\n    <f32 as From<Pixels>>::from(__a0)"),
            "{written}"
        );
        let members = super::impl_members(text, ["impl#0::from", "impl#1::from"].into_iter());
        assert!(members.contains(&"Pixels::into".to_owned()), "{members:?}");
        assert!(!members.contains(&"f32::into".to_owned()), "{members:?}");
    }

    /// An impl's associated type that projects through another impl of the
    /// module is written as the type rustc normalizes it to: `Add` is
    /// `Add<Self>` by its default, so half's `<bf16 as Add<bf16>>::Output`
    /// is `bf16`. A projection no impl of the module gives stays as it is.
    #[test]
    fn a_projection_through_the_modules_own_impl_is_its_type() {
        let text = "use core::ops::{Add, Neg};\n\
                    pub struct Half(pub u16);\n\
                    pub trait Scale<By = Self> { type Out; fn scale(self, by: By) -> Self::Out; }\n\
                    impl Add for Half { type Output = Self; fn add(self, rhs: Self) -> Self::Output { rhs } }\n\
                    impl Add<&Half> for Half { type Output = <Half as Add<Half>>::Output; \
                    fn add(self, rhs: &Half) -> Self::Output { self } }\n\
                    impl Neg for Half { type Output = <Half as Add>::Output; fn neg(self) -> Self::Output { self } }\n\
                    impl Scale for Half { type Out = u8; fn scale(self, by: Half) -> u8 { 0 } }\n\
                    impl Scale<u8> for Half { type Out = <Half as Scale>::Out; \
                    fn scale(self, by: u8) -> Self::Out { 0 } }\n\
                    impl Half { pub fn other(self) -> <Half as Iterator>::Item { 0 } }\n\
                    impl Drop for Half { fn drop(&mut self) {} }\n";
        let written = super::functions(text, &[], &|_| true, &Default::default());
        for expected in [
            "(__a0: Half, __a1: &Half) -> Half {",
            "(__a0: Half) -> Half {\n    <Half as Neg>::neg(__a0)",
            "(__a0: Half, __a1: u8) -> u8 {",
            "-> <Half as Iterator>::Item {",
        ] {
            assert!(written.contains(expected), "{expected}\nin\n{written}");
        }
        assert!(!written.contains("as Add<Half>>::Output"), "{written}");
        // A `Drop` impl's `drop` is never called by name (E0040).
        assert!(!written.contains("as Drop>::drop"), "{written}");
    }

    /// A failure inside a binding names the item it binds, and a name a
    /// binding writes names each binding that writes it (D1120.4).
    #[test]
    fn a_bindings_failure_names_the_item_it_binds() {
        let text = "pub type AllocFamily = MethodFamily<2>;\n\
                    pub fn alloc() -> AllocFamily { MethodFamily }\n\
                    pub struct Retained { pub count: usize }\n\
                    impl Retained { pub fn count(&self) -> usize { self.count } }\n";
        let written = super::functions(text, &[], &|_| true, &Default::default());
        let at = written.find("alloc()").expect(&written);
        assert_eq!(super::bound_item(&written, at), Some("alloc"));
        let at = written.find("count(").expect(&written);
        assert_eq!(super::bound_item(&written, at), Some("impl#0::count"));
        assert_eq!(super::bound_item(&written, 0), None);
        assert_eq!(super::items_writing(&written, "AllocFamily"), ["alloc"]);
        // The field's structural binding writes the type too (D1157.2).
        assert_eq!(
            super::items_writing(&written, "Retained"),
            ["Retained.count", "Retained", "impl#0::count"]
        );
    }
    /// A generic impl binds at each instance the configuration fixes, its
    /// parameters written as the instance's types, and a method with
    /// parameters of its own, a private inherent one or one that projects
    /// on a parameter binds nothing (D1130.2).
    #[test]
    fn an_impls_header_ends_at_its_where_clause_on_a_line_of_its_own() {
        assert_eq!(
            super::before_where("impl<R> Content<R>\nwhere\n    R: text::Renderer,"),
            "impl<R> Content<R>"
        );
        assert_eq!(
            super::before_where("Rectangle<T> where T: Copy"),
            "Rectangle<T>"
        );
        assert_eq!(super::before_where("Somewhere<T>"), "Somewhere<T>");
    }

    #[test]
    fn a_generic_impl_binds_at_each_fixed_instance() {
        let text = "pub trait Draw { fn draw(&self) -> u32; }\n\
                    pub struct Renderer<A, B>(A, B);\n\
                    impl<A: Draw, B: Draw> Draw for Renderer<A, B> { fn draw(&self) -> u32 { 0 } }\n\
                    impl<A, B> Renderer<A, B> {\n    \
                        pub fn first(&self, other: B) -> u8 { 0 }\n    \
                        fn hidden(&self) {}\n    \
                        pub fn each<T>(&self, _: T) {}\n    \
                        pub fn shaped(&self, _: A::Shape) {}\n}\n";
        let arguments = vec![
            ("A".to_owned(), "x::Gpu".to_owned()),
            ("B".to_owned(), "x::Soft".to_owned()),
        ];
        let mut instances = super::Instances::new();
        for at in ["impl#0", "impl#1"] {
            instances
                .entry(at.to_owned())
                .or_default()
                .insert(arguments.clone());
        }
        let written = super::functions(text, &[], &|_| true, &instances);
        assert!(
            written.contains("<Renderer<x::Gpu, x::Soft> as Draw>::draw(__a0)"),
            "{written}"
        );
        assert!(
            written.contains("(__a0: &Renderer<x::Gpu, x::Soft>, __a1: x::Soft) -> u8"),
            "{written}"
        );
        assert!(
            written.contains("Renderer::<x::Gpu, x::Soft>::first(__a0, __a1)"),
            "{written}"
        );
        assert!(
            !written.contains("hidden") && !written.contains("each") && !written.contains("shaped"),
            "{written}"
        );
    }

    /// A trait's object at a fixed instance binds a call of each method
    /// through the object, its parameters written as the instance's types
    /// (D1121.6, D1130.2).
    #[test]
    fn a_trait_object_binds_its_methods_at_a_fixed_instance() {
        let text = "pub trait Operation<T = ()> {\n    \
                    fn container(&mut self, depth: u8, each: &mut dyn FnMut(&mut dyn Operation<T>));\n    \
                    fn finish(&self) -> Option<T> { None }\n}\n";
        let mut instances = super::Instances::new();
        instances
            .entry("dyn#Operation".to_owned())
            .or_default()
            .insert(vec![("T".to_owned(), "()".to_owned())]);
        let written = super::functions(text, &[], &|_| true, &instances);
        assert!(
            written.contains("<dyn Operation<()> as Operation<()>>::finish(__a0)"),
            "{written}"
        );
        assert!(written.contains("-> Option<()>"), "{written}");
        assert!(
            written.contains("__a2: &mut dyn FnMut(&mut dyn Operation<()>)"),
            "{written}"
        );
    }

    /// A prepared impl member is demanded through its type, and one of a
    /// type that is no path through none (D1127.2). A private inherent
    /// method has no path another crate reads, so it is not demanded.
    /// A member of the module's impl of its own trait for another crate's
    /// type is demanded through the trait as well as the type, as
    /// read_fonts' `impl Domain for GlyphId` is: the type's crate holds no
    /// impl of the trait (#2698).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_member_of_an_impl_of_the_modules_own_trait_is_demanded_through_the_trait() {
        let text = "pub trait Domain { fn count() -> u64; }\n\
                    impl Domain for GlyphId { fn count() -> u64 { 1 } }\n\
                    impl<T: Copy> crate::shape::Area<T> for Tag { fn area(&self) -> T { todo!() } }\n\
                    impl Default for Tag { fn default() -> Self { Tag } }\n";
        let members = super::impl_members(
            text,
            ["impl#0::count", "impl#1::area", "impl#2::default"].into_iter(),
        );
        assert_eq!(
            members,
            [
                "GlyphId::count",
                "Domain::count",
                "Tag::area",
                "crate::shape::Area::area",
                "Tag::default",
            ]
        );
    }

    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_prepared_impl_member_is_its_types_path() {
        let text = "#[derive(Clone, Debug)]\npub struct Clipboard;\n\
                    impl Clipboard { pub fn new() -> Self { Clipboard } }\n\
                    impl Default for Clipboard { fn default() -> Self { Clipboard } }\n\
                    impl<'a> view::Set<'a> where Self: Sized { pub fn text(&self) {} }\n\
                    impl dyn Any { pub fn is(&self) -> bool { true } }\n\
                    impl Deref for &[u8] { fn deref(&self) -> &[u8] { self } }\n\
                    impl Clipboard { fn hidden() -> Self { Clipboard } }\n";
        let members = super::impl_members(
            text,
            [
                "Clipboard",
                "impl#0::new",
                "impl#1::default",
                "impl#2::text",
                "impl#3::is",
                "impl#4::deref",
                "impl#5::hidden",
                "impl#9::gone",
            ]
            .into_iter(),
        );
        assert_eq!(
            members,
            [
                "Clipboard::new",
                "Clipboard::default",
                "view::Set::text",
                "Clipboard::clone"
            ]
        );
    }
}
