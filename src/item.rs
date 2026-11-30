//! Parsed Rawr item headers.

use crate::{capability, program, receiver, signature, type_def, ImmutableString, Span};
use std::fmt;

/// Parsed type references used by item headers.
pub mod type_ref;

/// Constant expressions: const generic arguments and the consts they name.
pub(crate) mod constant;

/// The semantic kind of a declared Rawr item.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Kind {
    /// A nominal struct declaration.
    Struct,
    /// A nominal enum declaration.
    Enum,
    /// A free script function.
    Function,
    /// An inherent associated function without a receiver.
    AssociatedFunction,
    /// An inherent method with a receiver.
    Method,
    /// A nominal enum variant constructor.
    VariantConstructor,
}

/// A stable structural script item key.
///
/// Package, module path, optional owner, declared name, and semantic kind all
/// participate in identity. Dense resolver IDs never enter this key.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Key {
    path: program::Path,
    owner: Option<type_def::Identity>,
    kind: Kind,
}

impl fmt::Display for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(type_def::Identity::Script(owner)) = &self.owner {
            write!(formatter, "{owner}::{}", self.name())
        } else {
            self.path.fmt(formatter)
        }
    }
}

impl Key {
    pub(crate) fn new(
        package: ImmutableString,
        modules: Box<[ImmutableString]>,
        name: ImmutableString,
        kind: Kind,
    ) -> Self {
        Self {
            path: program::Path::new(package, modules, name),
            owner: None,
            kind,
        }
    }

    /// This key for the `block`th block item of its name in its module.
    pub(crate) fn in_block(self, block: Option<u32>) -> Self {
        Self {
            path: self.path.in_block(block),
            ..self
        }
    }

    pub(crate) fn associated(owner: &type_def::Key, name: ImmutableString, kind: Kind) -> Self {
        Self {
            path: program::Path::new(owner.package().into(), owner.modules().into(), name),
            owner: Some(type_def::Identity::Script(owner.clone())),
            kind,
        }
    }

    /// The `index`th closure `callable` writes, `{name}{closure#index}`: a
    /// method's at its owner, so the closures of a method and of a function
    /// of one name are not one.
    pub(crate) fn closure(callable: &Self, index: usize) -> Self {
        Self {
            path: program::Path::new(
                callable.package().into(),
                callable.modules().into(),
                format!("{}{{closure#{index}}}", callable.name()).into(),
            )
            .in_block(callable.path.block()),
            owner: callable.owner.clone(),
            kind: Kind::Function,
        }
    }

    /// Whether `closure` is one of the closures this callable writes, as
    /// [`Self::closure`] keys them.
    #[cfg(feature = "rust-import")]
    pub(crate) fn writes(&self, closure: &Self) -> bool {
        closure.package() == self.package()
            && closure.modules() == self.modules()
            && closure.owner == self.owner
            && closure.path.block() == self.path.block()
            && closure
                .name()
                .strip_prefix(self.name())
                .is_some_and(|rest| rest.starts_with("{closure#"))
    }

    /// Return the canonical package component.
    #[must_use]
    pub fn package(&self) -> &str {
        self.path.package()
    }

    /// Return the canonical module-path components.
    #[must_use]
    pub fn modules(&self) -> &[ImmutableString] {
        self.path.modules()
    }

    /// Return the declared item name.
    #[must_use]
    pub fn name(&self) -> &str {
        self.path.name()
    }

    /// What tells this item's generated names from those of another block
    /// item of its path: its place among its module's block items of its
    /// name, or its owner's, as `Point::new` of a body's `struct Point`.
    pub(crate) fn block(&self) -> Option<u32> {
        self.path.block().or_else(|| match &self.owner {
            Some(type_def::Identity::Script(owner)) => owner.block(),
            Some(type_def::Identity::Host(_)) | None => None,
        })
    }

    /// Return the stable owner identity for an associated item.
    #[must_use]
    pub const fn owner(&self) -> Option<&type_def::Identity> {
        self.owner.as_ref()
    }

    /// Return this item's semantic kind.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// The path native code's call names this function by, and whether it
    /// is owned: `widget::panel::Panel::content` for a method. A trait's
    /// impl for a crate's or a builtin type, as `impl From<&Theme> for
    /// style::Settings` (#1466), is owned by `std::` and the type's path:
    /// it is named by `::` and the type's name, as rawr's copy of the crate
    /// names it, which knows the type only as the impl writes it. `None`
    /// for a function of a host type, which native code doesn't call.
    pub(crate) fn island_path(&self) -> Option<(bool, String)> {
        let join = |modules: &[ImmutableString], names: &[&str]| {
            modules
                .iter()
                .map(ImmutableString::as_str)
                .chain(names.iter().copied())
                .collect::<Vec<_>>()
                .join("::")
        };
        match self.owner() {
            None => Some((false, join(self.modules(), &[self.name()]))),
            Some(type_def::Identity::Script(owner))
                if owner.package() == "std" && owner.modules().is_empty() =>
            {
                let name = owner.name().rsplit("::").next().unwrap_or_default();
                Some((true, format!("::{name}::{}", self.name())))
            }
            Some(type_def::Identity::Script(owner)) => {
                Some((true, join(owner.modules(), &[owner.name(), self.name()])))
            }
            Some(type_def::Identity::Host(_)) => None,
        }
    }

    /// This key with the declared name `name`, at the same owner and kind,
    /// as an instance of a generic method is keyed (D629), or a method of
    /// an impl by its Self type.
    pub(crate) fn renamed(&self, name: ImmutableString) -> Self {
        Self {
            path: program::Path::new(
                self.package().into(),
                self.modules().to_vec().into_boxed_slice(),
                name,
            )
            .in_block(self.path.block()),
            owner: self.owner.clone(),
            kind: self.kind,
        }
    }

    pub(crate) fn same_unowned_path(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

/// A persistent symbolic reference to executable Rawr intent.
///
/// Values contain only stable structural metadata. Invocation requires a
/// [`program::Authority`](crate::program::Authority) from a concrete compiled
/// generation.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Value {
    key: Key,
    kind: Kind,
    owner: Option<type_def::Identity>,
    receiver: Option<receiver::Mode>,
    signature: signature::Fingerprint,
    capabilities: capability::Fingerprint,
    bound: Option<Bound>,
}

/// The values a lifted closure captured where it was written, passed before
/// its own arguments whenever it is invoked. One capture is one value, equal
/// only to itself (and its clones): two closures are the same callable only
/// when they hold the same captures.
#[derive(Clone, Debug)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
struct Bound(crate::Shared<[crate::Dynamic]>);

impl Bound {
    fn address(&self) -> usize {
        crate::Shared::as_ptr(&self.0).cast::<crate::Dynamic>() as usize
    }
}

impl PartialEq for Bound {
    fn eq(&self, other: &Self) -> bool {
        crate::Shared::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for Bound {}

impl PartialOrd for Bound {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Bound {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.address().cmp(&other.address())
    }
}

impl std::hash::Hash for Bound {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.address().hash(state);
    }
}

impl Value {
    pub(crate) fn new(
        key: Key,
        kind: Kind,
        owner: Option<type_def::Identity>,
        receiver: Option<receiver::Mode>,
        signature: signature::Fingerprint,
        capabilities: capability::Fingerprint,
    ) -> Self {
        Self {
            key,
            kind,
            owner,
            receiver,
            signature,
            capabilities,
            bound: None,
        }
    }

    /// This item with `captures` passed before its own arguments: a closure
    /// that captured them where it was written.
    pub(crate) fn bind(&self, captures: Vec<crate::Dynamic>) -> Self {
        Self {
            bound: (!captures.is_empty()).then(|| Bound(captures.into())),
            ..self.clone()
        }
    }

    /// The captured values passed before this item's own arguments.
    pub fn captures(&self) -> &[crate::Dynamic] {
        self.bound.as_ref().map_or(&[], |bound| &bound.0)
    }

    /// The same item as `other`, whatever each captured.
    #[must_use]
    pub fn same_item(&self, other: &Self) -> bool {
        self.key == other.key
            && self.kind == other.kind
            && self.owner == other.owner
            && self.receiver == other.receiver
            && self.signature == other.signature
            && self.capabilities == other.capabilities
    }

    /// `current`'s proof with this value's captures, after a rebind.
    pub(crate) fn rebound(&self, current: &Self) -> Self {
        Self {
            bound: self.bound.clone(),
            ..current.clone()
        }
    }

    /// Return the stable structural item key.
    #[must_use]
    pub const fn key(&self) -> &Key {
        &self.key
    }

    /// Return the semantic callable kind.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// Return the stable nominal owner, when this is an associated item.
    #[must_use]
    pub const fn owner(&self) -> Option<&type_def::Identity> {
        self.owner.as_ref()
    }

    /// Return the receiver mode for an inherent method.
    #[must_use]
    pub const fn receiver(&self) -> Option<receiver::Mode> {
        self.receiver
    }

    /// Return the exact canonical signature fingerprint.
    #[must_use]
    pub const fn signature(&self) -> &signature::Fingerprint {
        &self.signature
    }

    /// Return the exact callable capability fingerprint.
    #[must_use]
    pub const fn capabilities(&self) -> &capability::Fingerprint {
        &self.capabilities
    }
}

/// A generation-local resolved item identifier.
///
/// Values are created only while resolving a complete compilation unit.
/// Stable declaration identity uses [`Key`] instead.
///
/// ```compile_fail
/// let _ = rawr::item::Id(0);
/// ```
#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Id(usize);

impl Id {
    pub(crate) const fn from_index(index: usize) -> Self {
        Self(index)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        numbered(formatter, "Id", self.0)
    }
}

std::thread_local! {
    /// Whether this thread writes item and method ids without their
    /// numbers (`unnumbered`).
    static UNNUMBERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What `write` gives, each item and method id this thread writes by
/// `Debug` meanwhile written without its number: a digest of what a
/// declaration is then reads the same however the program numbers its
/// items and methods, as a lowering's generated names do (#1718).
#[cfg(feature = "rust-import")]
pub(crate) fn unnumbered<T>(write: impl FnOnce() -> T) -> T {
    /// Puts back how ids were written before, as `write` ends or unwinds.
    struct Restore(bool);

    impl Drop for Restore {
        fn drop(&mut self) {
            UNNUMBERED.set(self.0);
        }
    }

    let _restore = Restore(UNNUMBERED.replace(true));
    write()
}

/// Write the id `name(index)`, or `name` alone while this thread writes
/// ids `unnumbered`.
pub(crate) fn numbered(
    formatter: &mut fmt::Formatter<'_>,
    name: &str,
    index: usize,
) -> fmt::Result {
    if UNNUMBERED.get() {
        return formatter.write_str(name);
    }
    formatter.debug_tuple(name).field(&index).finish()
}

/// A source name and its exact span.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Name {
    /// Name text.
    pub text: ImmutableString,
    /// Source span occupied by the name.
    pub span: Span,
}

/// A `pub` marker: a bare `pub`, or one restricted to a module, as
/// `pub(crate)`, `pub(super)`, `pub(self)` and `pub(in path)` write it.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Visibility {
    /// The `pub` keyword's span.
    pub span: Span,
    /// The restriction's path, its `crate`, `super` and `self` segments
    /// among the rest: `pub(super)` is `super`, `pub(in crate::a)` is
    /// `crate`, `a`. `None` for a bare `pub`.
    pub restriction: Option<Box<[Name]>>,
}

/// Where a restricted visibility's path leads from the module an item is
/// declared in.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Restricted<'v> {
    /// The module, as its path from the crate root.
    Module(Box<[ImmutableString]>),
    /// A `super` that would go above the crate root.
    AboveRoot(&'v Name),
}

impl Visibility {
    /// Where the restriction's path leads from `module`, the declaring
    /// module's path from the crate root; `None` for a bare `pub`. The
    /// module may be no ancestor of `module`, which the resolver refuses
    /// as rustc's E0742.
    #[must_use]
    pub fn restricted(&self, module: &[ImmutableString]) -> Option<Restricted<'_>> {
        let path = self.restriction.as_deref()?;
        let mut scope = Vec::with_capacity(module.len());
        let mut rest = path;
        match path.first().map(|segment| segment.text.as_str()) {
            Some("crate") => rest = &path[1..],
            Some("self") => {
                scope.extend_from_slice(module);
                rest = &path[1..];
            }
            _ => scope.extend_from_slice(module),
        }
        for segment in rest {
            if segment.text == "super" {
                if scope.pop().is_none() {
                    return Some(Restricted::AboveRoot(segment));
                }
            } else {
                scope.push(segment.text.clone());
            }
        }
        Some(Restricted::Module(scope.into_boxed_slice()))
    }

    /// The module the marker opens an item declared in `module` to, as its
    /// path from the crate root: `None` for a bare `pub`, which opens it
    /// everywhere. A path the resolver refuses opens it to `module` alone.
    #[must_use]
    pub fn scope(&self, module: &[ImmutableString]) -> Option<Box<[ImmutableString]>> {
        match self.restricted(module)? {
            Restricted::Module(scope) if module.starts_with(&scope) => Some(scope),
            _ => Some(module.into()),
        }
    }
}

/// Common metadata for an item or associated-function header.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Header {
    /// Attributes preceding the item.
    pub attributes: Box<[Attribute]>,
    /// The item's `pub` marker, when present.
    pub visibility: Option<Visibility>,
    /// Span from the first header token through its terminating delimiter.
    pub span: Span,
    /// The block the item is declared in, braces included, or `None` for
    /// a module's item. rustc names a block's item throughout that block
    /// and nowhere else.
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub scope: Option<Span>,
}

impl Header {
    /// The item spanning `span` as written, its attributes first: the text
    /// a derive's macro is given.
    pub(crate) fn written_span(&self, span: Span) -> Span {
        let start = self
            .attributes
            .iter()
            .map(|attribute| attribute.span.start())
            .chain([span.start()])
            .min()
            .unwrap_or(span.start());
        Span::new(start, span.end())
    }

    /// Each argument of the item's `#[derive(..)]` attributes, as written.
    #[cfg(feature = "rust-import")]
    pub(crate) fn derives(&self) -> impl Iterator<Item = &type_ref::Path> {
        self.attributes
            .iter()
            .filter(|attribute| {
                matches!(attribute.path.segments.as_ref(), [only] if only.name.text == "derive")
            })
            .flat_map(|attribute| attribute.arguments.iter())
    }
}

/// The name a derive argument writes, as `Serialize` or `serde::Serialize`.
pub(crate) fn written_path(path: &type_ref::Path) -> String {
    let joined = path
        .segments
        .iter()
        .map(|segment| segment.name.text.as_str())
        .collect::<Vec<_>>()
        .join("::");
    if path.global {
        format!("::{joined}")
    } else {
        joined
    }
}

/// Whether `path` names a Rawr attribute: `preview`, or `rawr::preview`.
pub(crate) fn is_attribute_path(path: &type_ref::Path, name: &str) -> bool {
    match path.segments.as_ref() {
        [only] => only.name.text == name,
        [krate, only] => krate.name.text == "rawr" && only.name.text == name,
        _ => false,
    }
}

/// A parsed source attribute.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Attribute {
    /// Attribute path.
    pub path: type_ref::Path,
    /// Comma-separated path arguments inside parentheses, as `derive`'s.
    /// Empty when the arguments are other tokens, as `serde(rename_all =
    /// "camelCase")`'s, and for a field's or variant's attribute.
    pub arguments: Box<[type_ref::Path]>,
    /// Complete `#[...]` source span.
    pub span: Span,
    /// The source text between `#[` and `]`, word for word: the path and
    /// its tokens, as `serde(rename_all = "camelCase")`.
    pub text: ImmutableString,
}

/// The attributes that leave what a program does as it is: documentation,
/// lints, and hints to rustc's code generation and its warnings. Rawr reads
/// none of them, and they change no more than a warning of the native build
/// of the Rust it writes for a marked file, so a save that adds, edits or
/// removes one changes nothing another file's lowering reads and needs no
/// new native build (#1646).
const INERT: &[&str] = &[
    "doc",
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "inline",
    "cold",
    "must_use",
    "deprecated",
];

/// The tools whose attributes (`#[rustfmt::skip]`, `#[clippy::msrv]`)
/// rustc leaves to them.
const INERT_TOOLS: &[&str] = &["rustfmt", "clippy"];

/// Whether the attribute whose path has `segments` is inert (`INERT`).
pub(crate) fn inert<'a>(mut segments: impl Iterator<Item = &'a str>) -> bool {
    match (segments.next(), segments.next()) {
        (Some(name), None) => INERT.contains(&name),
        (Some(tool), Some(_)) => INERT_TOOLS.contains(&tool),
        (None, _) => false,
    }
}

#[cfg(feature = "rust-import")]
impl Attribute {
    /// Whether it leaves what the program does as it is (`INERT`).
    pub(crate) fn inert(&self) -> bool {
        !self.path.global
            && inert(
                self.path
                    .segments
                    .iter()
                    .map(|segment| segment.name.text.as_str()),
            )
    }
}

/// A parsed top-level Rawr item.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Parsed {
    /// A file module declaration.
    Module(Module),
    /// A compile-time import.
    Use(Use),
    /// A nominal struct declaration.
    Struct(Struct),
    /// A nominal enum declaration.
    Enum(Enum),
    /// An inherent implementation block.
    Impl(Impl),
    /// A trait declaration.
    Trait(Trait),
    /// A top-level function with a Rawr header.
    Function(Function),
    /// A type alias: `type Name<T> = Type;`.
    TypeAlias(TypeAlias),
}

impl Parsed {
    /// Complete source span occupied by the item.
    #[must_use]
    pub const fn span(&self) -> Span {
        match self {
            Self::Module(item) => item.span,
            Self::Use(item) => item.span,
            Self::Struct(item) => item.span,
            Self::Enum(item) => item.span,
            Self::Impl(item) => item.span,
            Self::Trait(item) => item.span,
            Self::Function(item) => item.span,
            Self::TypeAlias(item) => item.span,
        }
    }

    /// The item's header metadata.
    #[must_use]
    pub const fn header(&self) -> &Header {
        match self {
            Self::Module(item) => &item.header,
            Self::Use(item) => &item.header,
            Self::Struct(item) => &item.header,
            Self::Enum(item) => &item.header,
            Self::Impl(item) => &item.header,
            Self::Trait(item) => &item.header,
            Self::Function(item) => &item.header,
            Self::TypeAlias(item) => &item.header,
        }
    }

    /// The block the item is declared in, or `None` for a module's item.
    #[must_use]
    pub const fn scope(&self) -> Option<Span> {
        self.header().scope
    }

    /// Declare the item in the block `scope`, unless a block nested in it
    /// declares it already.
    pub(crate) fn enclose(&mut self, scope: Span) {
        let header = match self {
            Self::Module(item) => &mut item.header,
            Self::Use(item) => {
                item.scope.get_or_insert(scope);
                &mut item.header
            }
            Self::Struct(item) => &mut item.header,
            Self::Enum(item) => &mut item.header,
            Self::Impl(item) => &mut item.header,
            Self::Trait(item) => &mut item.header,
            Self::Function(item) => &mut item.header,
            Self::TypeAlias(item) => &mut item.header,
        };
        header.scope.get_or_insert(scope);
    }

    /// Take the item out of the block `scope`, when that is its block, so
    /// the block around `scope` declares it: the braces a macro's
    /// statements are parsed in are no block of the program's.
    pub(crate) fn leave(&mut self, scope: Span) {
        let header = match self {
            Self::Module(item) => &mut item.header,
            Self::Use(item) => {
                if item.scope == Some(scope) {
                    item.scope = None;
                }
                &mut item.header
            }
            Self::Struct(item) => &mut item.header,
            Self::Enum(item) => &mut item.header,
            Self::Impl(item) => &mut item.header,
            Self::Trait(item) => &mut item.header,
            Self::Function(item) => &mut item.header,
            Self::TypeAlias(item) => &mut item.header,
        };
        if header.scope == Some(scope) {
            header.scope = None;
        }
    }
}

/// A type alias: `type Grid<T> = Vec<Vec<T>>;`. The resolver reads its
/// target once, in the module that declares it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TypeAlias {
    /// Alias header metadata.
    pub header: Header,
    /// Declared alias name.
    pub name: Name,
    /// The alias's generic parameters.
    pub generics: Box<[GenericParam]>,
    /// The aliased type.
    pub target: type_ref::Type,
    /// Complete item span, including the semicolon.
    pub span: Span,
}

/// A declared file module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Module {
    /// Module declaration metadata.
    pub header: Header,
    /// Declared module name.
    pub name: Name,
    /// Complete item span, including the semicolon or the closing brace.
    pub span: Span,
    /// `mod name { .. }`: the span inside its braces, whose items are the
    /// module's, read as a file module of their own.
    pub inline: Option<Span>,
}

/// A call of a crate's macro in a module's items or in a block, where an
/// item goes or used as an expression, which the parse leaves as it is:
/// its expansion is known once the crate's facade is
/// (`package::item_macro`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MacroCall {
    /// The macro's path as written.
    pub(crate) path: Box<[ImmutableString]>,
    /// Where the path is written.
    pub(crate) name: Span,
    /// From the opening delimiter through the closing one.
    pub(crate) group: Span,
    /// The whole call, with the `;` after it among a module's items.
    pub(crate) span: Span,
    /// The block whose statement it is, `None` among a module's items.
    pub(crate) scope: Option<Span>,
    /// Whether it is a block's expression rather than its statement: the
    /// items it expands to are the call's own, not its block's.
    pub(crate) expression: bool,
}

/// A `macro_rules!` definition among a module's items. Its rules are read
/// from its span of the source where the program is lowered.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MacroRules {
    /// Definition metadata: `#[macro_export]` among its attributes, and
    /// the span from the first attribute.
    pub header: Header,
    /// The macro's name.
    pub name: Name,
    /// From `macro_rules` through the closing delimiter, and the `;` a
    /// `(..)` or `[..]` body ends with.
    pub span: Span,
}

/// A compile-time import.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Use {
    /// Enclosing lexical block, or `None` for a module-level import.
    pub scope: Option<Span>,
    /// Import header metadata.
    pub header: Header,
    /// Imported path or path group.
    pub tree: UseTree,
    /// Complete item span, including the semicolon.
    pub span: Span,
}

/// The supported shell forms of a compile-time import.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UseTree {
    /// One complete path, optionally renamed with `as`.
    Path(type_ref::Path, Option<Name>),
    /// A path prefix followed by a brace-delimited group.
    Group {
        /// Common path prefix.
        prefix: type_ref::Path,
        /// Names imported from the prefix.
        members: Box<[UseMember]>,
        /// Complete grouped path span.
        span: Span,
    },
    /// A glob import, `prefix::*`: every public name of a Rust module.
    Glob {
        /// The module path.
        prefix: type_ref::Path,
        /// Complete path span, including `*`.
        span: Span,
    },
}

/// One member of an import group: a name or `self`, optionally renamed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UseMember {
    /// The imported name; `self` imports the group prefix itself.
    pub name: Name,
    /// The local name given with `as`.
    pub alias: Option<Name>,
}

impl Use {
    /// Whether the import is in scope at `at` in its source: a module's
    /// everywhere, a block's inside the block.
    #[must_use]
    pub fn visible_at(&self, at: crate::Position) -> bool {
        self.scope
            .is_none_or(|scope| scope.start() <= at && at <= scope.end())
    }

    /// Whether the import starts with `::`, which names an outside crate.
    #[must_use]
    pub fn global(&self) -> bool {
        match &self.tree {
            UseTree::Path(path, _)
            | UseTree::Group { prefix: path, .. }
            | UseTree::Glob { prefix: path, .. } => path.global,
        }
    }

    /// Whether `name` is bound by `self` in a group, `use a::m::{self}`,
    /// which imports only the module `m`, not a function of its name.
    #[must_use]
    pub fn binds_module_only(&self, name: &Name) -> bool {
        let UseTree::Group { members, .. } = &self.tree else {
            return false;
        };
        members.iter().any(|member| {
            member.name.text == "self"
                && member.alias.as_ref().unwrap_or(&member.name).span == name.span
        })
    }

    /// Each local name this import binds, with the full path it names.
    #[must_use]
    pub fn bindings(&self) -> Vec<(Name, Box<[ImmutableString]>)> {
        let segments = |path: &type_ref::Path| -> Vec<ImmutableString> {
            path.segments
                .iter()
                .map(|segment| segment.name.text.clone())
                .collect()
        };
        match &self.tree {
            UseTree::Path(path, alias) => {
                let name = path
                    .segments
                    .last()
                    .map(|segment| segment.name.clone())
                    .expect("parsed import paths retain one segment");
                vec![(alias.clone().unwrap_or(name), segments(path).into())]
            }
            UseTree::Group {
                prefix, members, ..
            } => members
                .iter()
                .map(|member| {
                    let mut path = segments(prefix);
                    let mut name = member.name.clone();
                    if member.name.text == "self" {
                        let last = prefix
                            .segments
                            .last()
                            .expect("parsed import paths retain one segment");
                        name.text = last.name.text.clone();
                    } else {
                        path.push(member.name.text.clone());
                    }
                    (member.alias.clone().unwrap_or(name), path.into())
                })
                .collect(),
            // A glob binds the names its module has, which only the resolver knows.
            UseTree::Glob { .. } => Vec::new(),
        }
    }

    /// Where the binding `name` (one of [`Self::bindings`]) is written, as
    /// rustc shows it: its path and its `as` name, `b::f` of `use b::f;`,
    /// or its group member, `f as g` of `use b::{f as g};`.
    #[must_use]
    pub fn written(&self, name: &Name) -> Span {
        let to = |start: crate::Position, alias: Option<&Name>, end: Span| {
            Span::new(start, alias.map_or(end, |alias| alias.span).end())
        };
        match &self.tree {
            UseTree::Path(path, alias) => to(path.span.start(), alias.as_ref(), path.span),
            UseTree::Group { members, .. } => members
                .iter()
                .find(|member| member.alias.as_ref().unwrap_or(&member.name).span == name.span)
                .map_or(name.span, |member| {
                    to(
                        member.name.span.start(),
                        member.alias.as_ref(),
                        member.name.span,
                    )
                }),
            UseTree::Glob { span, .. } => *span,
        }
    }

    /// Where an `as` rename of the binding `name` goes: after the path's
    /// last segment or the group member, through the rename written there
    /// if any, as rustc replaces it to suggest another name.
    #[must_use]
    pub fn rename(&self, name: &Name) -> Span {
        let written = self.written(name);
        let imported = match &self.tree {
            UseTree::Path(path, _) => path.span,
            UseTree::Group { members, .. } => members
                .iter()
                .find(|member| member.alias.as_ref().unwrap_or(&member.name).span == name.span)
                .map_or(name.span, |member| member.name.span),
            UseTree::Glob { .. } => written,
        };
        Span::new(imported.end(), written.end())
    }

    /// What the import binds, apart from where it is written: each name
    /// with its path, and a glob's module under `*`. One import written in
    /// several bodies has one key, and is hoisted once.
    #[must_use]
    pub fn hoist_key(&self) -> Vec<(ImmutableString, Box<[ImmutableString]>)> {
        let mut key = self
            .bindings()
            .into_iter()
            .map(|(name, path)| (name.text, path))
            .collect::<Vec<_>>();
        if let UseTree::Glob { prefix, .. } = &self.tree {
            let path = prefix
                .segments
                .iter()
                .map(|segment| segment.name.text.clone())
                .collect();
            key.push(("*".into(), path));
        }
        key
    }
}

/// An associated type equality of a bound, as `(trait, name, type)`:
/// `(Shape, Output, i64)` of `Shape<Output = i64>`.
pub type Equality = (Name, Name, type_ref::Type);

/// A generic type parameter: `T`, or `T: Clone + Debug`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct GenericParam {
    /// Parameter name.
    pub name: Name,
    /// Trait bounds, from the parameter list and any `where` clause.
    pub bounds: Box<[type_ref::Path]>,
    /// Associated type equalities of its bounds: `Output = i64` of
    /// `T: Shape<Output = i64>`.
    /// Each is `(trait, name, type)`: `(Shape, Output, i64)`.
    pub projections: Box<[(Name, Name, type_ref::Type)]>,
    /// A default type: `Self` of `trait Add<Rhs = Self>`.
    pub default: Option<type_ref::Type>,
    /// An argument-position `impl Trait` read as a parameter of its own,
    /// which a turbofish doesn't name: `content::<Message>(..)` for
    /// `fn content<Message>(content: impl IntoView<Message>)`.
    pub lifted: bool,
    /// The type of a const parameter's value: `usize` of `const N: usize`.
    pub constant: Option<type_ref::Type>,
    /// The type a function's `where` bound on a type other than its
    /// parameters bounds (`Vec<T>` of `where Vec<T>: Debug`), which this
    /// lifted parameter is wherever the function is called; or the type
    /// that stands for a parameter bounded by `Fn(A) -> B` or `Iterator<Item
    /// = T>` (`erase_fn_bounds`).
    pub fixed: Option<type_ref::Type>,
}

/// The lifetimes an item declares and the outlives bounds written on them,
/// which the borrow checker reads (D572.4).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Lifetimes {
    /// Declared lifetime parameters, in order: `'a` of `<'a, T>`.
    pub params: Box<[Name]>,
    /// Outlives bounds, from the parameter list and any `where` clause:
    /// `('b, 'a)` for `'b: 'a`, and `(T, 'a)` for `T: 'a`.
    pub bounds: Box<[(Name, Name)]>,
}

impl Lifetimes {
    pub(crate) fn new(params: Vec<Name>, bounds: Vec<(Name, Name)>) -> Self {
        Self {
            params: params.into_boxed_slice(),
            bounds: bounds.into_boxed_slice(),
        }
    }
}

/// A nominal struct declaration shell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Struct {
    /// Struct header metadata.
    pub header: Header,
    /// Declared struct name.
    pub name: Name,
    /// Generic type parameters.
    pub generics: Box<[GenericParam]>,
    /// The parameters lifted for its `where` bounds on other types
    /// (`Vec<T>: Debug`), which building a value checks.
    pub where_bounds: Box<[GenericParam]>,
    /// Lifetime parameters.
    pub lifetimes: Lifetimes,
    /// Named fields in declaration order; a tuple struct's are named
    /// `0`, `1`, ...
    pub fields: Box<[Field]>,
    /// How the fields are declared: `{ .. }`, `( .. )` or none (`;`).
    pub form: StructForm,
    /// Complete item span.
    pub span: Span,
}

/// How a struct declares its fields, which decides how it is built and
/// matched: `S { a: x }`, `S(x)`, or the unit value `S`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum StructForm {
    /// `struct S { a: T }`, also `struct S {}`.
    Named,
    /// `struct S(T);`, also `struct S();`.
    Tuple,
    /// `struct S;`.
    Unit,
}

/// One named struct field.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    /// Field name.
    pub name: Name,
    /// Declared field type.
    pub ty: type_ref::Type,
    /// Complete field span.
    pub span: Span,
    /// The field's attributes, as `#[serde(default)]`, in source order.
    pub attributes: Box<[Attribute]>,
    /// The field's `pub` marker, when it has one.
    pub visibility: Option<Visibility>,
}

/// A nominal enum declaration shell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Enum {
    /// Enum header metadata.
    pub header: Header,
    /// Declared enum name.
    pub name: Name,
    /// Generic type parameters.
    pub generics: Box<[GenericParam]>,
    /// The parameters lifted for its `where` bounds on other types
    /// (`Vec<T>: Debug`), which building a value checks.
    pub where_bounds: Box<[GenericParam]>,
    /// Lifetime parameters.
    pub lifetimes: Lifetimes,
    /// Variants in declaration order.
    pub variants: Box<[Variant]>,
    /// Complete item span.
    pub span: Span,
}

/// One enum variant and its positional payload types.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Variant {
    /// Variant name.
    pub name: Name,
    /// Positional payload types.
    pub payload: Box<[type_ref::Type]>,
    /// The field names of a struct variant `V { x: T }`, one per payload
    /// type in declaration order.
    pub fields: Option<Box<[Name]>>,
    /// `#[default]`: the variant a derived `Default` builds.
    pub default: Option<Span>,
    /// `V = 5`: the explicit discriminant an `as` cast reads.
    pub discriminant: Option<crate::INT>,
    /// Complete variant span.
    pub span: Span,
    /// The variant's attributes, as `#[serde(rename = "all")]` or
    /// `#[default]`, in source order.
    pub attributes: Box<[Attribute]>,
    /// Each payload field's attributes, one list per payload type, as
    /// `V { #[serde(skip)] x: i64 }` or `V(#[serde(with = "m")] T)` has.
    pub field_attributes: Box<[Box<[Attribute]>]>,
}

/// An inherent or trait implementation block shell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Impl {
    /// Impl header metadata.
    pub header: Header,
    /// Generic type parameters of `impl<T> ..`.
    pub generics: Box<[GenericParam]>,
    /// Lifetime parameters of `impl<'a> ..`.
    pub lifetimes: Lifetimes,
    /// The implemented trait of `impl Trait for Type`, when present.
    pub trait_: Option<type_ref::Path>,
    /// Type receiving the implementation.
    pub owner: type_ref::Type,
    /// Associated function headers.
    pub functions: Box<[Function]>,
    /// Associated types: `type Output = i64;`.
    pub associated: Box<[(Name, type_ref::Type)]>,
    /// Complete item span.
    pub span: Span,
}

/// A trait declaration: `trait Shape { fn area(&self) -> f64; .. }`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Trait {
    /// Trait header metadata.
    pub header: Header,
    /// Declared trait name.
    pub name: Name,
    /// Associated functions: required ones end in `;`, provided ones have a
    /// default body.
    pub functions: Box<[Function]>,
    /// Whether each function in `functions` has a default body.
    pub provided: Box<[bool]>,
    /// Associated types each impl names: `type Output;`.
    pub associated: Box<[Name]>,
    /// The bounds of each of `associated`: `Clone` of `type Output: Clone;`.
    pub associated_bounds: Box<[Box<[type_ref::Path]>]>,
    /// The associated type equalities of each of `associated`'s bounds:
    /// `(Iterator, Item, Self::For)` of `type Fore: Iterator<Item =
    /// Self::For>;`, as `(trait, name, type)`.
    pub associated_projections: Box<[Box<[Equality]>]>,
    /// Supertraits: `Shape + Clone` of `trait Named: Shape + Clone`.
    pub supertraits: Box<[type_ref::Path]>,
    /// Type parameters: `T` of `trait Convert<T>`.
    pub generics: Box<[GenericParam]>,
    /// Lifetime parameters: `'a` of `trait IntoView<'a, Message>`.
    pub lifetimes: Lifetimes,
    /// Complete item span.
    pub span: Span,
}

/// A function or associated-function header shell.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Function {
    /// Function header metadata.
    pub header: Header,
    /// Declared function name.
    pub name: Name,
    /// Generic type parameters.
    pub generics: Box<[GenericParam]>,
    /// Lifetime parameters.
    pub lifetimes: Lifetimes,
    /// The receiver's lifetime: `'a` of `&'a self`.
    pub receiver_lifetime: Option<Name>,
    /// Receiver for an associated function.
    pub receiver: Option<Receiver>,
    /// Named parameters after the receiver.
    pub parameters: Box<[Parameter]>,
    /// Declared return type, when present.
    pub output: Option<type_ref::Type>,
    /// Source span occupied by the body, including braces.
    pub body_span: Span,
    pub(crate) body_syntax: BodySyntax,
    /// `const NAME: T = value;`, lowered as a zero-argument function whose
    /// body span covers `value`; uses evaluate it, as Rust inlines it.
    pub(crate) constant: bool,
    /// `static NAME: T = value;`: a `constant` that is one place for the
    /// program's life, which no use moves out of and every thread shares.
    pub(crate) static_item: bool,
    /// A key `thread_local!` declares: a `constant` of `LocalKey<T>`, `T`
    /// its `output`, whose value each thread makes at its first access.
    pub(crate) thread_local: bool,
    /// `async fn`: the declared output is the future's, and the body runs
    /// as an `async move` block.
    pub(crate) asynchronous: bool,
    /// `Self` of `where Self: Sized`: a trait's method that `dyn Trait`
    /// does not have, so it may name `Self` or take no `self`.
    pub(crate) sized_self: Option<Span>,
    /// Complete item span.
    pub span: Span,
}

/// The tokens of a body that resolution reads. They are shared: a copy of
/// an item, as resolution and each lowering's interface make, copies none
/// of them (#1850).
#[derive(Clone, Debug, Default, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Serialize))]
pub(crate) struct BodySyntax(crate::Shared<[BodyToken]>);

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Serialize))]
pub(crate) struct BodyToken {
    kind: BodyTokenKind,
    span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Serialize))]
pub(crate) enum BodyTokenKind {
    Identifier(ImmutableString),
    DoubleColon,
    DoubleArrow,
    Match,
    LeftParen,
    RightParen,
    Unit,
    Comma,
    Dot,
    LeftBrace,
    RightBrace,
    LeftBracket,
    RightBracket,
    Semicolon,
    If,
    /// `||`: a closure of no parameters, as `iced::application(|| false, ..)`
    /// boots.
    OrOr,
    /// An integer literal, so a `const N: usize = 3;` has its value.
    Integer(crate::INT),
    /// `!`, as after a macro's name.
    Bang,
    /// `*`, `&`, `&&`, `<`, `>`, `as`, `self` and `mut`, which a forwarding
    /// impl for references writes (`<T as Trait>::f(*self)`).
    Star,
    StarStar,
    Ampersand,
    AndAnd,
    LessThan,
    GreaterThan,
    As,
    SelfValue,
    Mut,
    /// `+`, `-`, `/`, `%`, `^`, `|`, `<<` or `>>`, so a `const N: T = 2 *
    /// 3 + 1;` has its value.
    Operator(constant::Operator),
    /// `true`, `false` or a char literal.
    Value(constant::Value),
    Other,
}

impl BodySyntax {
    pub(crate) fn new(tokens: Vec<BodyToken>) -> Self {
        Self(tokens.into())
    }

    /// These tokens with `more` after them, as a body's own are followed
    /// by those of the expansions laid out of its calls.
    #[cfg(feature = "rust-import")]
    pub(crate) fn followed_by(&self, more: &Self) -> Self {
        Self(self.0.iter().chain(more.0.iter()).cloned().collect())
    }

    pub(crate) fn tokens(&self) -> &[BodyToken] {
        &self.0
    }
}

impl BodySyntax {
    /// The value of a body that is one integer literal: of `const N: T =
    /// 3;`, as an array length names it.
    pub(crate) fn integer(&self) -> Option<crate::INT> {
        match self.tokens() {
            [token] => match token.kind() {
                BodyTokenKind::Integer(value) => Some(*value),
                _ => None,
            },
            _ => None,
        }
    }

    /// The value of a body that is a constant expression, as of `const N:
    /// T = 2 * SIZE;`, each name's value found by `lookup`.
    pub(crate) fn constant(
        &self,
        lookup: &mut dyn FnMut(&str) -> Option<constant::Value>,
    ) -> Option<constant::Value> {
        let mut pieces = Vec::<constant::Piece>::new();
        let mut path = false;
        for token in self.tokens() {
            let piece = match token.kind() {
                BodyTokenKind::Integer(value) => {
                    constant::Piece::Value(constant::Value::Integer(i128::from(*value)))
                }
                BodyTokenKind::Value(value) => constant::Piece::Value(*value),
                BodyTokenKind::Identifier(name) => {
                    if path && let Some(constant::Piece::Name(head)) = pieces.last_mut() {
                        *head = format!("{head}::{name}").into();
                        path = false;
                        continue;
                    }
                    constant::Piece::Name(name.clone())
                }
                BodyTokenKind::DoubleColon => {
                    path = true;
                    continue;
                }
                BodyTokenKind::LeftParen => constant::Piece::Open,
                BodyTokenKind::RightParen => constant::Piece::Close,
                BodyTokenKind::Star => constant::Piece::Operator(constant::Operator::Multiply),
                BodyTokenKind::Ampersand => constant::Piece::Operator(constant::Operator::And),
                BodyTokenKind::Bang => constant::Piece::Operator(constant::Operator::Not),
                BodyTokenKind::Operator(operator) => constant::Piece::Operator(*operator),
                _ => return None,
            };
            pieces.push(piece);
        }
        constant::evaluate(&pieces, lookup)
    }
}

impl BodyToken {
    pub(crate) const fn new(kind: BodyTokenKind, span: Span) -> Self {
        Self { kind, span }
    }

    pub(crate) const fn kind(&self) -> &BodyTokenKind {
        &self.kind
    }

    pub(crate) const fn span(&self) -> Span {
        self.span
    }
}

/// An associated function receiver.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Serialize))]
pub enum Receiver {
    /// An `&self` receiver.
    Shared(Span),
    /// An `&mut self` receiver.
    Mutable(Span),
    /// A `self` receiver, which takes the value.
    Owned(Span),
    /// A `mut self` receiver, which takes the value into a mutable binding.
    OwnedMutable(Span),
    /// A `self: Box<Self>` receiver, which takes the box itself, as rustc
    /// passes it: a call's receiver is a `Box` of the owner, or of a trait
    /// object of it, and the body's `self` is that `Box`.
    Boxed {
        /// The receiver's source span.
        span: Span,
        /// Whether it is `mut self: Box<Self>`.
        mutable: bool,
    },
}

impl Receiver {
    /// The receiver's source span.
    #[must_use]
    pub const fn span(&self) -> Span {
        match self {
            Self::Shared(span)
            | Self::Mutable(span)
            | Self::Owned(span)
            | Self::OwnedMutable(span)
            | Self::Boxed { span, .. } => *span,
        }
    }

    /// Whether the receiver takes its value, as `self`, `mut self` and
    /// `self: Box<Self>` do, rather than borrowing it.
    #[must_use]
    pub const fn takes_value(&self) -> bool {
        matches!(
            self,
            Self::Owned(_) | Self::OwnedMutable(_) | Self::Boxed { .. }
        )
    }
}

/// One named function parameter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Parameter {
    /// Parameter name; a compiler-private name for a pattern parameter.
    pub name: Name,
    /// Declared parameter type.
    pub ty: type_ref::Type,
    /// Complete parameter span.
    pub span: Span,
    /// The pattern of a parameter written as one (`(x, y): (i64, i64)`,
    /// `&n: &i64`, `mut x: i64`, `_: i64`), bound at the top of the body.
    pub pattern: Option<ParameterPattern>,
}

/// A parameter pattern, which the body's lowering refuses where it misses
/// some of its parameter's values (rustc's E0005).
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Serialize))]
pub enum ParameterPattern {
    /// `name` or `mut name`.
    Binding {
        /// The bound name.
        name: Name,
        /// Whether the binding is `mut`.
        mutable: bool,
    },
    /// `_`.
    Discard(Span),
    /// `(a, b, ..)`.
    Tuple {
        /// Member patterns in order.
        members: Box<[ParameterPattern]>,
        /// Complete pattern span.
        span: Span,
    },
    /// `&p` or `&mut p`.
    Reference {
        /// Whether the reference is `&mut`.
        mutable: bool,
        /// The referenced pattern.
        pattern: Box<ParameterPattern>,
        /// Complete pattern span.
        span: Span,
    },
    /// `W(a, ..)` of a tuple struct, named by its path.
    TupleStruct {
        /// The struct's path segments.
        path: Box<[Name]>,
        /// Field patterns in order.
        members: Box<[ParameterPattern]>,
        /// Complete pattern span.
        span: Span,
    },
    /// `S { a, b: p, .. }` of a struct or a struct variant, named by its
    /// path.
    Struct {
        /// The struct's or variant's path segments.
        path: Box<[Name]>,
        /// Each written field and its pattern, `a` alone binding `a`.
        fields: Box<[(Name, ParameterPattern)]>,
        /// Whether `..` ends the fields.
        rest: bool,
        /// Complete pattern span.
        span: Span,
    },
    /// `1`, `-1`, `'a'`, `true` or `"s"`.
    Literal {
        /// The value.
        literal: PatternLiteral,
        /// The literal's span, its `-` included.
        span: Span,
    },
    /// `[a, b, rest @ .., z]` of an array, as iced's `fn from([x, y]:
    /// [T; 2])` takes one.
    Slice {
        /// Element patterns in order, a [`ParameterPattern::Rest`] among
        /// them where written.
        members: Box<[ParameterPattern]>,
        /// Complete pattern span.
        span: Span,
    },
    /// `..` or `name @ ..`, an element of a slice or tuple pattern.
    Rest {
        /// The name bound to the rest, `name` of `name @ ..`.
        binding: Option<Name>,
        /// Complete pattern span.
        span: Span,
    },
}

/// A literal in a parameter pattern.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Serialize))]
pub enum PatternLiteral {
    /// An integer, negated by its `-`.
    Integer {
        /// The value.
        value: crate::INT,
        /// The type its suffix names: `u8` of `1u8`.
        suffix: Option<ImmutableString>,
    },
    /// A `char`.
    Char(char),
    /// A `bool`.
    Bool(bool),
    /// A string.
    Str(ImmutableString),
}

impl ParameterPattern {
    /// Complete source span occupied by the pattern.
    #[must_use]
    pub const fn span(&self) -> Span {
        match self {
            Self::Binding { name, .. } => name.span,
            Self::Discard(span)
            | Self::Tuple { span, .. }
            | Self::Reference { span, .. }
            | Self::TupleStruct { span, .. }
            | Self::Struct { span, .. }
            | Self::Literal { span, .. }
            | Self::Slice { span, .. }
            | Self::Rest { span, .. } => *span,
        }
    }
}
