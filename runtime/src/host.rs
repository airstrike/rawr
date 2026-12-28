//! Host metadata consulted while resolving Rawr source.

pub mod debug;
pub mod declared;
pub mod defined;
pub mod display;
mod error;
pub mod export;
pub mod facade;
#[cfg(feature = "rust-import")]
pub mod family;
pub mod item;
mod merge;
#[cfg(feature = "rust-import")]
pub mod outline;
pub mod path;
pub mod projection;
pub mod reads;
#[cfg(feature = "rust-import")]
mod remembered;
pub mod runtime;
pub mod signature;
#[cfg(feature = "rust-import")]
pub mod source;
pub mod structural;
pub mod type_def;
pub mod type_ref;
pub mod usage;
pub mod value;

pub use error::Error;
#[cfg(feature = "rust-import")]
pub use source::Source;

use crate::tokenizer::is_valid_identifier;
use crate::ImmutableString;
use sha2::{Digest as _, Sha256};
use std::any::TypeId;

/// The name an exported field's items take beside the type's methods:
/// `Order::__rawr_field_items` for the field `items`.
pub const EXPORTED_FIELD: &str = "__rawr_field_";

const BUILTIN_TYPES: &[&str] = &[
    "bool", "char", "f64", "i64", "String", "i8", "i16", "i32", "isize", "u8", "u16", "u32", "u64",
    "usize", "f32", "i128", "u128",
];

/// Whether a re-export's `target` is a builtin type, as a facade's
/// `builtin_alias` names one: a single segment such as `String`.
pub(crate) fn is_builtin_alias_target(target: &path::Path) -> bool {
    matches!(target.segments(), [name] if BUILTIN_TYPES.contains(&name.as_str()))
}

/// Whether a re-export's `target` is an item of the standard library, as a
/// crate's re-export of one names it (`std_alias`): a path under `std`.
pub(crate) fn is_std_alias_target(target: &path::Path) -> bool {
    matches!(target.segments(), [root, _, ..] if root.as_str() == "std")
}

/// The runtime builtin a Rust numeric type is: every integer kind up to 64
/// bits an `i64`, `f32` an `f64` (the checker keeps the kinds apart), and
/// `i128` and `u128` an `i64` or, past its range, a boxed `i128` or `u128`.
pub fn runtime_builtin(name: &str) -> &str {
    match name {
        "i8" | "i16" | "i32" | "isize" | "u8" | "u16" | "u32" | "u64" | "usize" => "i64",
        "u128" => "i128",
        "f32" => "f64",
        name => name,
    }
}

#[cfg(feature = "rust-import")]
pub trait ImportAllocation {
    fn retain_checked(&mut self, items: Option<usize>, bytes: Option<usize>) -> Result<(), Error>;

    /// Only private candidate construction supplies retained support ownership.
    fn support_owner(&self) -> Option<crate::keep::Keep> {
        None
    }
}

/// What a registry's own merge of other tables' members retains: the
/// members are already held, so it admits each (D1209.3).
#[cfg(feature = "rust-import")]
struct Admitted;

#[cfg(feature = "rust-import")]
impl ImportAllocation for Admitted {
    fn retain_checked(&mut self, _: Option<usize>, _: Option<usize>) -> Result<(), Error> {
        Ok(())
    }
}

#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
pub struct TestImportAllocation {
    items: usize,
    bytes: usize,
    item_limit: usize,
    byte_limit: usize,
}

#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
impl Default for TestImportAllocation {
    fn default() -> Self {
        Self::new(usize::MAX, usize::MAX)
    }
}

#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
impl TestImportAllocation {
    pub const fn new(item_limit: usize, byte_limit: usize) -> Self {
        Self {
            items: 0,
            bytes: 0,
            item_limit,
            byte_limit,
        }
    }

    pub const fn usage(&self) -> (usize, usize) {
        (self.items, self.bytes)
    }
}

#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
impl ImportAllocation for TestImportAllocation {
    fn retain_checked(&mut self, items: Option<usize>, bytes: Option<usize>) -> Result<(), Error> {
        let actual_items = self
            .items
            .checked_add(items.ok_or(Error::Allocation)?)
            .ok_or(Error::Allocation)?;
        let actual_bytes = self
            .bytes
            .checked_add(bytes.ok_or(Error::Allocation)?)
            .ok_or(Error::Allocation)?;
        if actual_items > self.item_limit || actual_bytes > self.byte_limit {
            return Err(Error::Allocation);
        }
        self.items = actual_items;
        self.bytes = actual_bytes;
        Ok(())
    }
}

/// A segment of the trait impls another crate writes that names a type,
/// as the registry indexes it by the type's identity: the segment, the
/// root of the table that holds it, and the type's role in the impl
/// (D1209.3, D1210.2).
#[cfg(feature = "rust-import")]
#[derive(Clone, Debug)]
struct Extending {
    segment: path::Path,
    #[allow(
        dead_code,
        reason = "the table each segment is removed with on reload (D1209.3)"
    )]
    root: ImmutableString,
    role: rawr_identity::Role,
}

/// Static compiler metadata registered by the embedding host.
///
/// Runtime functions and script modules remain outside this registry.
#[derive(Clone, Debug)]
pub struct Registry {
    modules: Vec<path::Path>,
    types: Vec<type_def::Definition>,
    #[cfg(feature = "rust-import")]
    imported: Vec<ImportedIndex>,
    #[cfg(feature = "rust-import")]
    imported_aliases: Vec<usize>,
    #[cfg(feature = "rust-import")]
    structural: Vec<structural::Definition>,
    #[cfg(feature = "rust-import")]
    families: Vec<family::Pending>,
    /// Proof-backed applications, each by the key of the source call it
    /// answers.
    #[cfg(feature = "rust-import")]
    applied: Vec<Applied>,
    items: Vec<item::Definition>,
    facades: Vec<facade::Dependency>,
    /// Facade re-exports, sorted: a path and the canonical path it names.
    aliases: Vec<(path::Path, path::Path)>,
    /// The modules a facade reaches at another path, sorted: each path and
    /// the module's path its entries are below (`facade::Builder::
    /// imported_reexport`).
    reexports: Vec<(path::Path, path::Path)>,
    /// The same, sorted by the module's path, which a path's other
    /// spellings are found by (`Self::reexported`).
    reexported: Vec<(path::Path, path::Path)>,
    /// Each other path a program names a module by whose items its
    /// runner binds at another, sorted, with that path (D1123.1): set once,
    /// from the configuration the runner's facades were resolved for
    /// (`Self::respell`).
    respelled: std::sync::OnceLock<Box<[(path::Path, path::Path)]>>,
    /// Crate type aliases, sorted by path (`iced::Result`).
    type_aliases: Vec<facade::TypeAlias>,
    /// The traits Rawr code names, sorted by path, and the crates' trait
    /// impls (D604).
    trait_headers: Vec<facade::TraitHeader>,
    impl_headers: Vec<facade::ImplHeader>,
    /// Where each trait's impls are in `impl_headers`, in order, by the
    /// trait's identity: a lookup reads its trait's alone.
    #[cfg(feature = "rust-import")]
    impl_index: std::collections::BTreeMap<[u8; 32], Vec<usize>>,
    /// The segments of the trait impls other crates than a type's write
    /// for it, by the type's identity, each with the root of the table
    /// that holds it and the type's role in the impl, in the order
    /// installed: a type's members, items and overloads chain those it is
    /// the self type of after its own (D1209.3, D1210.2).
    #[cfg(feature = "rust-import")]
    extensions: std::collections::BTreeMap<[u8; 32], Vec<Extending>>,
    /// The paths whose items a family merged with other tables' members of
    /// the type holds, as a lookup reads them (`Self::merge_extensions`).
    #[cfg(feature = "rust-import")]
    superseded: std::collections::BTreeSet<path::Path>,
    /// The items at each path where a type's own and other tables' members
    /// of one name are ordinary overloads together, as a lookup reads them
    /// (`Self::merge_extensions`).
    #[cfg(feature = "rust-import")]
    merged: std::collections::BTreeMap<path::Path, Box<[item::Definition]>>,
    /// The type each impl segment extends, by the segment (D1209.2).
    #[cfg(feature = "rust-import")]
    segments: std::collections::BTreeMap<path::Path, [u8; 32]>,
    /// The root of the one table that holds each crate type, by its
    /// identity, which a lookup that binds an imported identity reads:
    /// set as the configuration's tables are linked (D1212.2).
    #[cfg(feature = "rust-import")]
    homes: std::collections::BTreeMap<type_def::import::Identity, ImmutableString>,
    /// The imported tables installed since the last link, which the next
    /// link checks and merges together (`Self::link_imported`).
    #[cfg(feature = "rust-import")]
    unlinked: Vec<Unlinked>,
    /// Where each facade's impl headers end in `impl_headers`, and its
    /// root, in the order they were registered: a header names its types
    /// as its own facade has them.
    impl_roots: Vec<(usize, ImmutableString)>,
    /// The crates' derive macros, sorted by path (`serde::Serialize`).
    derives: Vec<path::Path>,
    /// Roots an app exported with `#[rawr_runtime::export]`. Their types keep
    /// fields and methods apart, as Rust does.
    exported: Vec<ImmutableString>,
    /// The facades a runner's image holds (`image`), sorted by root: each
    /// builds an entry the first time a lookup here reaches it. Each keeps
    /// where its impl headers go among the others' (`impl_headers`), and
    /// how many held facades were installed before it.
    #[cfg(feature = "rust-import")]
    held: Vec<(crate::Shared<dyn Source>, (usize, usize))>,
    /// The runner image every held facade is of, once one is installed: a
    /// facade of another image is refused (`Error::ForeignImage`).
    #[cfg(feature = "rust-import")]
    image: Option<crate::Shared<dyn source::Image>>,
    /// The paths of each imported type that hold a member, by the
    /// member's name, as [`Self::through_owner`] reads them.
    #[cfg(feature = "rust-import")]
    owner_members: remembered::Remembered<
        (type_def::import::Identity, ImmutableString),
        std::sync::Arc<[path::Path]>,
    >,
    /// Each path's canonical spelling ([`Self::canonical`]).
    #[cfg(feature = "rust-import")]
    canonicals: remembered::Remembered<path::Path, Option<path::Path>>,
    /// The paths each imported type is bound at in any facade's table, by
    /// its identity ([`Self::bound_paths`]).
    #[cfg(feature = "rust-import")]
    bound: remembered::Remembered<type_def::import::Identity, std::sync::Arc<[path::Path]>>,
    /// What each crate trait is asked by its identity, and which declare a
    /// name ([`Traits`]).
    #[cfg(feature = "rust-import")]
    traits: Traits,
    /// The structural rows of each selector, by their places in
    /// `structural` ([`Self::structural_route`]).
    #[cfg(feature = "rust-import")]
    selected: std::sync::OnceLock<std::collections::HashMap<[u8; 32], Vec<usize>>>,
    /// The path each structural row's use is recorded at, by the type's
    /// path and the row's selector.
    #[cfg(feature = "rust-import")]
    routes: remembered::Remembered<(ImmutableString, [u8; 32]), Option<ImmutableString>>,
    /// What it declares: a digest of each declaration in the order it
    /// came, each facade installed by its proof, each Rust type
    /// registered, each family deferred and each root marked exported. An
    /// adapter or an application it admits declares no name, so it isn't
    /// in it (#2698).
    declared: [u8; 32],
}

/// One proof-backed application's host method, owned by its receiver's facade.
#[cfg(feature = "rust-import")]
#[derive(Clone, Debug)]
pub(crate) struct Applied {
    key: [u8; 32],
    item: item::Definition,
    owner: facade::Dependency,
}

/// An imported table installed and not yet linked: its root, the impls
/// it writes for other tables' types, and the crate types its items name
/// that another table holds (D1212.2).
#[cfg(feature = "rust-import")]
#[derive(Clone, Debug)]
struct Unlinked {
    root: ImmutableString,
    extensions: Vec<facade::Extension>,
    foreign: Box<[facade::Foreign]>,
}

#[cfg(feature = "rust-import")]
#[derive(Clone, Debug)]
struct ImportedIndex {
    identity: type_def::import::Identity,
    facade: usize,
    aliases: std::ops::Range<usize>,
}

#[cfg(feature = "rust-import")]
pub(crate) const fn imported_index_bytes() -> usize {
    std::mem::size_of::<ImportedIndex>()
}

/// Which of an imported type's paths a read of them takes.
#[cfg(feature = "rust-import")]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reach {
    /// Those with no crate's hidden segment, which rank before the rest.
    Public,
    /// Every one: the public ones, then each with a hidden segment, which
    /// are found only when a read goes past the public ones. A type
    /// re-exported through many crates' hidden segments has millions.
    Every,
}

#[derive(Clone, Copy, Debug)]
pub enum Entry<'a> {
    Module,
    ModuleItem(&'a [item::Definition]),
    Type(&'a type_def::Definition),
    Item(&'a [item::Definition]),
    /// A facade's alias of a builtin type, as iced's `markdown::Uri` is
    /// `String`: the builtin's name.
    Builtin(&'a str),
    /// A crate's type alias, as `iced::Result` is.
    TypeAlias(&'a facade::TypeAlias),
}

#[cfg(feature = "rust-import")]
#[derive(Debug)]
pub struct ImportedType<'a> {
    pub(crate) definition: &'a type_def::Definition,
    pub(crate) alias: Option<&'a type_def::Definition>,
    pub(crate) owner: Option<&'a facade::Dependency>,
}

#[cfg(feature = "rust-import")]
impl<'a> ImportedType<'a> {
    /// The type's definition.
    pub const fn definition(&self) -> &'a type_def::Definition {
        self.definition
    }

    /// The alias the type was reached through, if any.
    pub const fn alias(&self) -> Option<&'a type_def::Definition> {
        self.alias
    }

    /// The dependency whose facade owns the type, if any.
    pub const fn owner(&self) -> Option<&'a facade::Dependency> {
        self.owner
    }
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

/// The registry an engine holds. Each compile shares it as it stands
/// instead of copying it, so a compile costs what its program uses, not
/// what the engine registered: a universe runner's registry holds every
/// binding of its crates (#1065). A registration after a compile copies it
/// then, once, and the compile keeps the registry it read.
#[derive(Clone, Debug, Default)]
pub struct Current {
    held: std::sync::OnceLock<crate::Shared<Registry>>,
}

impl Current {
    /// An engine's registry before anything is registered.
    pub(crate) const fn new() -> Self {
        Self {
            held: std::sync::OnceLock::new(),
        }
    }

    /// The registry as it stands, for a compile to keep.
    pub fn share(&self) -> crate::Shared<Registry> {
        crate::Shared::clone(self.held())
    }

    fn held(&self) -> &crate::Shared<Registry> {
        self.held
            .get_or_init(|| crate::Shared::new(Registry::new()))
    }
}

impl std::ops::Deref for Current {
    type Target = Registry;

    fn deref(&self) -> &Registry {
        self.held()
    }
}

/// Write `bytes` into `digest` with its length before it, so two
/// writes never read as one.
fn framed(digest: &mut Sha256, bytes: &[u8]) {
    digest.update(bytes.len().to_le_bytes());
    digest.update(bytes);
}

/// `bytes` in hex, as a message names a crate type's identity.
#[cfg(feature = "rust-import")]
fn hex(bytes: &[u8]) -> ImmutableString {
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
        .into()
}

/// A digest a value is written into by its `Hash`.
struct Hashing<'d>(&'d mut Sha256);

impl std::hash::Hasher for Hashing<'_> {
    fn write(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    /// Never read: the digest is what it wrote.
    fn finish(&self) -> u64 {
        0
    }
}

impl std::ops::DerefMut for Current {
    fn deref_mut(&mut self) -> &mut Registry {
        self.held();
        let held = self.held.get_mut().expect("the registry was just made");
        crate::Shared::make_mut(held)
    }
}

/// What the crate traits' headers answer, remembered while the registry is
/// unchanged: each answer reads every header of every facade, held ones
/// too, and a program's bodies ask the same of the same trait and the same
/// name again and again. A reader's query is noted before an answer is
/// read from here (`reads`), so a remembered answer is a dependency as a
/// found one is.
#[cfg(feature = "rust-import")]
#[derive(Clone, Debug)]
struct Traits {
    /// The name of each trait, by its identity ([`Registry::trait_name`]).
    names: remembered::Remembered<[u8; 32], Option<ImmutableString>>,
    /// Every path of each trait, by its identity
    /// ([`Registry::trait_paths`]).
    paths: remembered::Remembered<[u8; 32], std::sync::Arc<[path::Path]>>,
    /// The traits that declare each associated type, by its name
    /// ([`Registry::traits_declaring`]).
    declaring: remembered::Remembered<ImmutableString, std::sync::Arc<[[u8; 32]]>>,
    /// The traits that declare each associated function, by its name
    /// ([`Registry::traits_with_method`]).
    with_method: remembered::Remembered<ImmutableString, std::sync::Arc<[[u8; 32]]>>,
}

#[cfg(feature = "rust-import")]
impl Traits {
    const fn new() -> Self {
        Self {
            names: remembered::Remembered::new(),
            paths: remembered::Remembered::new(),
            declaring: remembered::Remembered::new(),
            with_method: remembered::Remembered::new(),
        }
    }

    /// Drop every answer, as the registry they were read from changes.
    fn forget(&self) {
        self.names.forget();
        self.paths.forget();
        self.declaring.forget();
        self.with_method.forget();
    }
}

impl Registry {
    /// Create a registry containing Rawr's built-in header types.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            modules: Vec::new(),
            types: Vec::new(),
            #[cfg(feature = "rust-import")]
            imported: Vec::new(),
            #[cfg(feature = "rust-import")]
            imported_aliases: Vec::new(),
            #[cfg(feature = "rust-import")]
            structural: Vec::new(),
            #[cfg(feature = "rust-import")]
            families: Vec::new(),
            #[cfg(feature = "rust-import")]
            applied: Vec::new(),
            items: Vec::new(),
            facades: Vec::new(),
            aliases: Vec::new(),
            reexports: Vec::new(),
            reexported: Vec::new(),
            respelled: std::sync::OnceLock::new(),
            type_aliases: Vec::new(),
            trait_headers: Vec::new(),
            impl_headers: Vec::new(),
            #[cfg(feature = "rust-import")]
            impl_index: std::collections::BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            extensions: std::collections::BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            superseded: std::collections::BTreeSet::new(),
            #[cfg(feature = "rust-import")]
            merged: std::collections::BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            segments: std::collections::BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            homes: std::collections::BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            unlinked: Vec::new(),
            impl_roots: Vec::new(),
            derives: Vec::new(),
            exported: Vec::new(),
            #[cfg(feature = "rust-import")]
            held: Vec::new(),
            #[cfg(feature = "rust-import")]
            image: None,
            #[cfg(feature = "rust-import")]
            owner_members: remembered::Remembered::new(),
            #[cfg(feature = "rust-import")]
            canonicals: remembered::Remembered::new(),
            #[cfg(feature = "rust-import")]
            bound: remembered::Remembered::new(),
            #[cfg(feature = "rust-import")]
            traits: Traits::new(),
            #[cfg(feature = "rust-import")]
            selected: std::sync::OnceLock::new(),
            #[cfg(feature = "rust-import")]
            routes: remembered::Remembered::new(),
            declared: [0; 32],
        }
    }

    /// Mark `root` as an app's exported items.
    pub(crate) fn mark_exported(&mut self, root: &str) {
        self.changed();
        self.declare(|digest| {
            digest.update(b"exported");
            framed(digest, root.as_bytes());
        });
        self.exported.push(root.into());
    }

    /// What a resolution reads of the registry: what it declares, and the
    /// other paths a program names its modules by (`Self::respell`). An
    /// adapter or an application it admits leaves it as it was (#2698).
    pub fn declared(&self) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(self.declared);
        for (spelled, bound) in self.respelled.get().into_iter().flatten() {
            framed(&mut digest, spelled.to_string().as_bytes());
            framed(&mut digest, bound.to_string().as_bytes());
        }
        digest.finalize().into()
    }

    /// Forget what was read of the registry before it changes.
    fn changed(&mut self) {
        #[cfg(feature = "rust-import")]
        {
            self.selected.take();
            self.forget_paths();
        }
    }

    /// Forget each answer a path was read for.
    #[cfg(feature = "rust-import")]
    fn forget_paths(&self) {
        self.owner_members.forget();
        self.canonicals.forget();
        self.bound.forget();
        self.routes.forget();
        self.traits.forget();
    }

    /// Add what `declaration` writes to what it declares.
    fn declare(&mut self, declaration: impl FnOnce(&mut Sha256)) {
        let mut digest = Sha256::new();
        digest.update(self.declared);
        declaration(&mut digest);
        self.declared = digest.finalize().into();
    }

    /// Whether the type or item at `path` is an app's export, whose fields
    /// and methods are apart.
    pub fn is_exported(&self, path: &str) -> bool {
        self.ask(
            || path.to_owned(),
            |registry, path| reads::digest(&registry.is_exported(path)),
        );
        let root = path::segments(path).next().unwrap_or(path);
        self.exported.iter().any(|exported| exported == root)
    }

    /// The facades installed, sorted by root.
    #[cfg(feature = "rust-import")]
    pub fn facades(&self) -> &[facade::Dependency] {
        self.ask(
            || (),
            |registry, ()| reads::digest_whole(&registry.facades()),
        );
        &self.facades
    }

    /// The facades a runner's image holds, sorted by root.
    #[cfg(feature = "rust-import")]
    pub fn held_facades(&self) -> impl Iterator<Item = &dyn Source> {
        self.held.iter().map(|(held, _)| &**held)
    }

    /// The runner image every held facade is of, when one is held.
    #[cfg(feature = "rust-import")]
    pub fn held_image(&self) -> Option<&dyn source::Image> {
        self.image.as_deref()
    }

    /// The Rust types its facades link, by their `TypeId`s.
    #[cfg(feature = "rust-import")]
    pub fn linked(&self) -> impl Iterator<Item = std::any::TypeId> + '_ {
        self.types
            .iter()
            .filter_map(type_def::Definition::native_identity)
    }

    /// Where an app exported the Rust type `identity`: its root and path.
    pub(crate) fn exported_path(&self, identity: std::any::TypeId) -> Option<String> {
        self.types
            .iter()
            .find(|definition| {
                definition.native_identity() == Some(identity)
                    && self.is_exported(&definition.path())
            })
            .map(type_def::Definition::path)
    }

    #[cfg(feature = "rust-import")]
    pub fn clone_for_import<A: ImportAllocation + ?Sized>(
        &self,
        allocation: &mut A,
    ) -> Result<Self, Error> {
        let items = Some(1_usize)
            .and_then(|items| items.checked_add(self.modules.len()))
            .and_then(|items| items.checked_add(self.types.len()))
            .and_then(|items| items.checked_add(self.imported.len()))
            .and_then(|items| items.checked_add(self.imported_aliases.len()))
            .and_then(|items| items.checked_add(self.structural.len()))
            .and_then(|items| {
                self.families.iter().try_fold(items, |items, family| {
                    items.checked_add(1)?.checked_add(family.len())
                })
            })
            .and_then(|items| items.checked_add(self.applied.len()))
            .and_then(|items| items.checked_add(self.items.len()))
            .and_then(|items| items.checked_add(self.facades.len()));
        let mut bytes = Some(std::mem::size_of::<Self>());
        for path in &self.modules {
            bytes = bytes.and_then(|bytes| bytes.checked_add(path.retained_bytes()?));
        }
        for definition in &self.types {
            bytes = bytes.and_then(|bytes| bytes.checked_add(definition.retained_bytes()?));
        }
        bytes = bytes.and_then(|bytes| {
            bytes.checked_add(
                self.imported
                    .len()
                    .checked_mul(std::mem::size_of::<ImportedIndex>())?,
            )
        });
        bytes = bytes.and_then(|bytes| {
            bytes.checked_add(
                self.imported_aliases
                    .len()
                    .checked_mul(std::mem::size_of::<usize>())?,
            )
        });
        for definition in &self.structural {
            bytes = bytes.and_then(|bytes| bytes.checked_add(definition.retained_bytes()?));
        }
        for family in &self.families {
            bytes = bytes.and_then(|bytes| bytes.checked_add(family.retained_bytes()?));
        }
        for applied in &self.applied {
            bytes = bytes.and_then(|bytes| {
                bytes
                    .checked_add(std::mem::size_of::<Applied>())?
                    .checked_add(applied.item.retained_bytes()?)?
                    .checked_add(applied.owner.retained_bytes()?)
            });
        }
        for definition in &self.items {
            bytes = bytes.and_then(|bytes| bytes.checked_add(definition.retained_bytes()?));
        }
        for facade in &self.facades {
            bytes = bytes.and_then(|bytes| bytes.checked_add(facade.retained_bytes()?));
        }
        allocation.retain_checked(items, bytes)?;
        let mut clone = Self::new();
        if let Some(respelled) = self.respelled.get() {
            let mut cloned = Vec::new();
            cloned
                .try_reserve_exact(respelled.len())
                .map_err(|_| Error::Allocation)?;
            for (spelled, bound) in respelled {
                cloned.push((spelled.try_clone()?, bound.try_clone()?));
            }
            let _ = clone.respelled.set(cloned.into_boxed_slice());
        }
        clone
            .modules
            .try_reserve_exact(self.modules.len())
            .map_err(|_| Error::Allocation)?;
        for path in &self.modules {
            clone.modules.push(path.try_clone()?);
        }
        clone
            .types
            .try_reserve_exact(self.types.len())
            .map_err(|_| Error::Allocation)?;
        for definition in &self.types {
            clone.types.push(definition.try_clone()?);
        }
        clone
            .imported
            .try_reserve_exact(self.imported.len())
            .map_err(|_| Error::Allocation)?;
        clone.imported.extend(self.imported.iter().cloned());
        clone
            .imported_aliases
            .try_reserve_exact(self.imported_aliases.len())
            .map_err(|_| Error::Allocation)?;
        clone
            .imported_aliases
            .extend(self.imported_aliases.iter().copied());
        clone
            .structural
            .try_reserve_exact(self.structural.len())
            .map_err(|_| Error::Allocation)?;
        clone.structural.extend(self.structural.iter().cloned());
        clone
            .families
            .try_reserve_exact(self.families.len())
            .map_err(|_| Error::Allocation)?;
        for family in &self.families {
            clone.families.push(family.try_clone()?);
        }
        clone
            .applied
            .try_reserve_exact(self.applied.len())
            .map_err(|_| Error::Allocation)?;
        for applied in &self.applied {
            clone.applied.push(Applied {
                key: applied.key,
                item: applied.item.try_clone()?,
                owner: applied.owner.try_clone()?,
            });
        }
        clone
            .items
            .try_reserve_exact(self.items.len())
            .map_err(|_| Error::Allocation)?;
        for definition in &self.items {
            clone.items.push(definition.try_clone()?);
        }
        clone
            .facades
            .try_reserve_exact(self.facades.len())
            .map_err(|_| Error::Allocation)?;
        for facade in &self.facades {
            clone.facades.push(facade.try_clone()?);
        }
        clone
            .aliases
            .try_reserve_exact(self.aliases.len())
            .map_err(|_| Error::Allocation)?;
        for (alias, target) in &self.aliases {
            clone
                .aliases
                .push((alias.try_clone()?, target.try_clone()?));
        }
        for (reexports, cloned) in [
            (&self.reexports, &mut clone.reexports),
            (&self.reexported, &mut clone.reexported),
        ] {
            cloned
                .try_reserve_exact(reexports.len())
                .map_err(|_| Error::Allocation)?;
            for (path, module) in reexports {
                cloned.push((path.try_clone()?, module.try_clone()?));
            }
        }
        clone
            .type_aliases
            .try_reserve_exact(self.type_aliases.len())
            .map_err(|_| Error::Allocation)?;
        for alias in &self.type_aliases {
            clone.type_aliases.push(alias.try_clone()?);
        }
        clone
            .trait_headers
            .try_reserve_exact(self.trait_headers.len())
            .map_err(|_| Error::Allocation)?;
        for header in &self.trait_headers {
            clone.trait_headers.push(header.try_clone()?);
        }
        clone
            .impl_headers
            .try_reserve_exact(self.impl_headers.len())
            .map_err(|_| Error::Allocation)?;
        for header in &self.impl_headers {
            clone.impl_headers.push(header.try_clone()?);
        }
        #[cfg(feature = "rust-import")]
        clone.impl_index.clone_from(&self.impl_index);
        #[cfg(feature = "rust-import")]
        clone.extensions.clone_from(&self.extensions);
        #[cfg(feature = "rust-import")]
        clone.superseded.clone_from(&self.superseded);
        #[cfg(feature = "rust-import")]
        clone.merged.clone_from(&self.merged);
        #[cfg(feature = "rust-import")]
        clone.segments.clone_from(&self.segments);
        #[cfg(feature = "rust-import")]
        clone.homes.clone_from(&self.homes);
        #[cfg(feature = "rust-import")]
        clone.unlinked.clone_from(&self.unlinked);
        clone.impl_roots.clone_from(&self.impl_roots);
        clone
            .derives
            .try_reserve_exact(self.derives.len())
            .map_err(|_| Error::Allocation)?;
        for path in &self.derives {
            clone.derives.push(path.try_clone()?);
        }
        clone.exported.clone_from(&self.exported);
        clone.declared = self.declared;
        // A held facade's entries are built once and shared by every copy.
        clone.held.clone_from(&self.held);
        clone.image.clone_from(&self.image);
        Ok(clone)
    }

    /// Register a Rust type under a qualified path used in item headers.
    pub fn register_type<T: 'static>(
        &mut self,
        path: impl Into<ImmutableString>,
    ) -> Result<&mut Self, Error> {
        let path = path.into();

        if path.is_empty()
            || path
                .split("::")
                .any(|segment| !is_valid_identifier(segment))
        {
            return Err(Error::InvalidTypePath(path));
        }

        let canonical =
            path::Path::parse(path.clone()).map_err(|_| Error::InvalidTypePath(path))?;
        if self.owner_for_path(&canonical).is_some() {
            return Err(Error::RegistryConflict {
                path: canonical.to_string().into(),
                existing: self.entry_kind(&canonical).unwrap_or("binding"),
                incoming: "legacy type",
            });
        }
        if let Some(existing) = self.entry_kind(&canonical)
            && existing != "type"
        {
            return Err(Error::RegistryConflict {
                path: canonical.to_string().into(),
                existing,
                incoming: "legacy type",
            });
        }
        let index = self
            .types
            .binary_search_by(|definition| definition.path_ref().cmp(&canonical))
            .unwrap_or_else(|index| index);
        self.types.try_reserve(1).map_err(|_| Error::Allocation)?;
        // Once what precedes it asked the registry as it was.
        self.changed();
        self.declare(|digest| {
            digest.update(b"type");
            framed(digest, canonical.to_string().as_bytes());
            std::hash::Hash::hash(&TypeId::of::<T>(), &mut Hashing(digest));
        });
        let definition = type_def::Definition::legacy(canonical.clone(), TypeId::of::<T>());
        if index < self.types.len() && self.types[index].path_ref() == &canonical {
            self.types[index] = definition;
        } else {
            self.types.insert(index, definition);
            #[cfg(feature = "rust-import")]
            for alias in &mut self.imported_aliases {
                if *alias >= index {
                    *alias += 1;
                }
            }
        }
        Ok(self)
    }

    /// Atomically install a finished static facade proof.
    pub fn install(&mut self, definition: facade::Definition) -> Result<&mut Self, Error> {
        self.preflight(&definition)?;
        self.changed();

        let module_count = definition
            .modules()
            .len()
            .checked_add(1)
            .ok_or(Error::Allocation)?;
        let type_count = definition.type_map().len();
        let item_count = definition.item_count();
        #[cfg(feature = "rust-import")]
        let imported_count = definition
            .type_map()
            .iter()
            .filter(|ty| ty.identity().imported().is_some())
            .count();
        #[cfg(feature = "rust-import")]
        let held = definition.held().cloned();
        self.modules
            .try_reserve(module_count)
            .map_err(|_| Error::Allocation)?;
        self.types
            .try_reserve(type_count)
            .map_err(|_| Error::Allocation)?;
        self.items
            .try_reserve(item_count)
            .map_err(|_| Error::Allocation)?;
        self.facades.try_reserve(1).map_err(|_| Error::Allocation)?;
        #[cfg(feature = "rust-import")]
        {
            self.imported
                .try_reserve(imported_count)
                .map_err(|_| Error::Allocation)?;
            self.imported_aliases
                .try_reserve(imported_count)
                .map_err(|_| Error::Allocation)?;
        }

        #[cfg_attr(not(feature = "rust-import"), allow(unused_mut))]
        let mut parts = definition.into_registry_parts();
        #[cfg(feature = "rust-import")]
        let extensions = match &held {
            Some(held) => held.extensions().to_vec(),
            None => std::mem::take(&mut parts.extensions).into_vec(),
        };
        let dependency = facade::Dependency::try_new(&parts.root, parts.fingerprint)?;
        self.declare(|digest| {
            digest.update(b"facade");
            framed(digest, dependency.root().as_bytes());
            digest.update(dependency.fingerprint().content());
        });
        // Merged into each sorted table: an entry already registered stays
        // ahead of an incoming one at its path, and only the incoming ones
        // are compared, so an install costs what its facade holds (#1755).
        let mut modules = Vec::from(parts.modules);
        modules.push(parts.root);
        merge::merge(&mut self.modules, modules, Ord::cmp);
        #[cfg_attr(not(feature = "rust-import"), allow(unused_variables))]
        let types = merge::merge(&mut self.types, parts.types.into_vec(), |left, right| {
            left.path_ref().cmp(right.path_ref())
        });
        merge::merge(&mut self.items, parts.items.into_vec(), |left, right| {
            left.path_ref().cmp(right.path_ref())
        });
        self.aliases
            .try_reserve(parts.aliases.len())
            .map_err(|_| Error::Allocation)?;
        merge::merge(&mut self.aliases, parts.aliases.into_vec(), Ord::cmp);
        self.reexports
            .try_reserve(parts.reexports.len())
            .map_err(|_| Error::Allocation)?;
        self.reexported
            .try_reserve(parts.reexports.len())
            .map_err(|_| Error::Allocation)?;
        // A path below the module it reaches, as a `$crate` segment is
        // below its own crate's root, spells nothing new of that module's:
        // each spelling below it would hold another, without end.
        merge::merge(
            &mut self.reexported,
            parts
                .reexports
                .iter()
                .filter(|(path, module)| !path.segments().starts_with(module.segments()))
                .map(|(path, module)| (module.clone(), path.clone()))
                .collect(),
            Ord::cmp,
        );
        merge::merge(&mut self.reexports, parts.reexports.into_vec(), Ord::cmp);
        self.type_aliases
            .try_reserve(parts.type_aliases.len())
            .map_err(|_| Error::Allocation)?;
        merge::merge(
            &mut self.type_aliases,
            parts.type_aliases.into_vec(),
            |left, right| left.path().cmp(right.path()),
        );
        self.trait_headers
            .try_reserve(parts.trait_headers.len())
            .map_err(|_| Error::Allocation)?;
        merge::merge(
            &mut self.trait_headers,
            parts.trait_headers.into_vec(),
            |left, right| left.path.cmp(&right.path),
        );
        self.impl_headers
            .try_reserve(parts.impl_headers.len())
            .map_err(|_| Error::Allocation)?;
        #[cfg(feature = "rust-import")]
        let start = self.impl_headers.len();
        self.impl_headers.extend(parts.impl_headers);
        #[cfg(feature = "rust-import")]
        for (index, header) in self.impl_headers.iter().enumerate().skip(start) {
            self.impl_index
                .entry(header.trait_identity)
                .or_default()
                .push(index);
        }
        self.impl_roots
            .try_reserve(1)
            .map_err(|_| Error::Allocation)?;
        self.impl_roots
            .push((self.impl_headers.len(), dependency.root().into()));
        self.derives
            .try_reserve(parts.derives.len())
            .map_err(|_| Error::Allocation)?;
        merge::merge(&mut self.derives, parts.derives.into_vec(), Ord::cmp);
        let facade_index = self
            .facades
            .binary_search_by(|facade| facade.root().cmp(dependency.root()))
            .expect_err("registration preflight rejects occupied roots");
        #[cfg(feature = "rust-import")]
        let dependency_root = ImmutableString::from(dependency.root());
        self.facades.insert(facade_index, dependency);
        #[cfg(feature = "rust-import")]
        if let Some(held) = held {
            let index = self
                .held
                .binary_search_by(|(candidate, _)| candidate.root().cmp(held.root()))
                .expect_err("registration preflight rejects occupied roots");
            let installed = (self.impl_headers.len(), self.held.len());
            self.image.get_or_insert_with(|| held.image());
            self.held.insert(index, (held, installed));
        }
        #[cfg(feature = "rust-import")]
        self.index_installed(&types, facade_index);
        // Its impls of other tables' types merge, and the types its items
        // name are checked, once every table is in (`Self::link_imported`).
        #[cfg(feature = "rust-import")]
        if !extensions.is_empty() || !parts.foreign.is_empty() {
            self.unlinked
                .try_reserve(1)
                .map_err(|_| Error::Allocation)?;
            self.unlinked.push(Unlinked {
                root: dependency_root,
                extensions,
                foreign: parts.foreign,
            });
        }
        Ok(self)
    }

    /// Index `extensions`, the segments of the trait impls the facade of
    /// `root` writes for other crates' types, by each type's identity, and
    /// merge each of their methods into the family at each path that holds
    /// the type, beside its own of that name, recording each member's
    /// table by its path (D1209.3). A link merges them once every table
    /// is in, so each type is (`Self::link_imported`).
    #[cfg(feature = "rust-import")]
    fn merge_extensions(
        &mut self,
        extensions: Vec<facade::Extension>,
        root: &ImmutableString,
    ) -> Result<(), Error> {
        for (segment, extends, role) in extensions {
            // An impl that names the type as an argument gives it no
            // member (D1210.2).
            let owners = match role {
                rawr_identity::Role::SelfType => self.type_paths_with_identity(&extends),
                rawr_identity::Role::Argument => Vec::new(),
            };
            let members = self
                .members_at(&segment)
                .into_iter()
                .cloned()
                .collect::<Vec<_>>();
            for owner in owners {
                let mut names = members
                    .iter()
                    .map(|member| member.path_ref().name_owned())
                    .collect::<Vec<_>>();
                names.sort();
                names.dedup();
                for name in names {
                    let path = owner.child(&name);
                    let mut methods = match self.pending_family_at(&path) {
                        Some(family) => family.methods().to_vec(),
                        None => self
                            .item_slice(&path)
                            .map(<[_]>::to_vec)
                            .unwrap_or_default(),
                    };
                    // A path with nothing of the type's own is reached
                    // through the extension's segment (`Self::extended`).
                    if methods.is_empty() {
                        continue;
                    }
                    methods.extend(
                        members
                            .iter()
                            .filter(|member| member.path_ref().name() == name.as_str())
                            .cloned(),
                    );
                    self.admit_merged(path, methods)?;
                }
            }
            self.segments.insert(segment.clone(), extends);
            self.extensions.entry(extends).or_default().push(Extending {
                segment,
                root: root.clone(),
                role,
            });
        }
        Ok(())
    }

    /// Hold `methods`, a type's own members at `path` and other tables'
    /// of its name, as a facade holds a group of its own: ordinary
    /// overloads, or a family when their inputs are alike
    /// (`family::Pending::partition`), either one read at `path` in place
    /// of what was there (D1209.3).
    #[cfg(feature = "rust-import")]
    fn admit_merged(
        &mut self,
        path: path::Path,
        methods: Vec<item::Definition>,
    ) -> Result<(), Error> {
        let position = self
            .families
            .binary_search_by(|prior| prior.path().cmp(&path));
        match family::Pending::partition(methods, &mut Admitted)? {
            family::Admission::Ordinary(items) => {
                if let Ok(index) = position {
                    self.families.remove(index);
                }
                self.superseded.remove(&path);
                self.merged.insert(path, items.into_boxed_slice());
            }
            family::Admission::Pending(family) => {
                match position {
                    Ok(index) => self.families[index] = family,
                    Err(index) => {
                        self.families
                            .try_reserve(1)
                            .map_err(|_| Error::Allocation)?;
                        self.families.insert(index, family);
                    }
                }
                self.merged.remove(&path);
                self.superseded.insert(path);
            }
        }
        Ok(())
    }

    /// Every path a type of `identity` is held at, in the installed
    /// facades and the held ones.
    #[cfg(feature = "rust-import")]
    fn type_paths_with_identity(&self, identity: &[u8; 32]) -> Vec<path::Path> {
        let imported = type_def::import::Identity::new(*identity);
        let first = self
            .imported
            .partition_point(|entry| entry.identity < imported);
        let mut paths = self.imported[first..]
            .iter()
            .take_while(|entry| entry.identity == imported)
            .flat_map(|entry| entry.aliases.clone())
            .map(|alias| self.types[self.imported_aliases[alias]].path_ref().clone())
            .collect::<Vec<_>>();
        for (held, _) in &self.held {
            for index in held.identity_types(&imported) {
                paths.push(held.type_at(index).path_ref().clone());
            }
        }
        paths.sort();
        paths.dedup();
        paths
    }

    /// The segments of the trait impls other crates write for the type at
    /// `owner`, by its identity, in which it has the role `role`
    /// (D1209.3, D1210.2).
    #[cfg(feature = "rust-import")]
    fn extending(
        &self,
        owner: &path::Path,
        role: rawr_identity::Role,
    ) -> impl Iterator<Item = &Extending> {
        self.type_by_path(owner)
            .and_then(|ty| ty.identity().imported())
            .and_then(|identity| self.extensions.get(identity.as_bytes()))
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .filter(move |extending| extending.role == role)
    }

    /// The items at `path` that an extension of its owner type holds,
    /// when the type's own facade holds none there: those of the one
    /// segment that holds some (D1209.3).
    #[cfg(feature = "rust-import")]
    fn extended(&self, path: &path::Path) -> Option<&[item::Definition]> {
        let owner = path.parent()?;
        let name = path.name_owned();
        let mut found = self
            .extending(&owner, rawr_identity::Role::SelfType)
            .filter_map(|extending| self.item_slice(&extending.segment.child(&name)));
        let items = found.next()?;
        found.next().is_none().then_some(items)
    }

    /// The path of the items named as `path`'s last segment that the one
    /// segment of another crate's impl naming `path`'s owner type as a
    /// trait argument holds, as natives' `impl Mul<Radians> for f32` holds
    /// `mul` when another crate than `Radians`'s writes it. An operator
    /// reads it where the type's own entry holds none, and a method
    /// lookup never does (D1210.2).
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn argument_path(&self, path: &str) -> Option<String> {
        self.ask(
            || path.to_owned(),
            |registry, path| reads::digest(&registry.argument_path(path)),
        );
        let path = path::Path::parse(path).ok()?;
        let owner = path.parent()?;
        let name = path.name_owned();
        let mut found = self
            .extending(&owner, rawr_identity::Role::Argument)
            .map(|extending| extending.segment.child(&name))
            .filter(|held| self.item_slice(held).is_some());
        let held = found.next()?;
        found.next().is_none().then(|| held.to_string())
    }

    /// Every path the registry holds a module, type, item, family or
    /// re-export at, which a held registry's lookups are tested at.
    #[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
    pub fn every_path(&self) -> Vec<String> {
        self.ask(|| (), |registry, ()| reads::digest(&registry.every_path()));
        let mut paths = self
            .modules
            .iter()
            .chain(self.types.iter().map(type_def::Definition::path_ref))
            .chain(self.items.iter().map(item::Definition::path_ref))
            .chain(self.families.iter().map(family::Pending::path))
            .chain(self.aliases.iter().map(|(alias, _)| alias))
            .chain(self.trait_headers.iter().map(|header| &header.path))
            .chain(self.derives.iter())
            .map(path::Path::to_string)
            .collect::<Vec<_>>();
        paths.sort();
        paths.dedup();
        paths
    }

    /// The crate type identities the registry's types have, and the trait
    /// identities of its impl headers.
    #[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
    pub fn every_identity(&self) -> (Vec<type_def::import::Identity>, Vec<[u8; 32]>) {
        let mut types = self
            .types
            .iter()
            .filter_map(|definition| definition.identity().imported().copied())
            .collect::<Vec<_>>();
        types.sort();
        types.dedup();
        let mut traits = self
            .impl_headers
            .iter()
            .map(|header| header.trait_identity)
            .collect::<Vec<_>>();
        traits.sort();
        traits.dedup();
        (types, traits)
    }

    /// The held facade whose root is `path`'s first segment.
    #[cfg(feature = "rust-import")]
    fn held(&self, path: &path::Path) -> Option<&dyn Source> {
        self.held_named(path.segments().first()?)
    }

    /// The held facade whose root is the crate `root`.
    #[cfg(feature = "rust-import")]
    fn held_named(&self, root: &str) -> Option<&dyn Source> {
        self.held
            .binary_search_by(|(held, _)| held.root().name().cmp(root))
            .ok()
            .map(|index| &*self.held[index].0)
    }

    /// Whether a facade holds the module at `path`.
    fn has_module(&self, path: &path::Path) -> bool {
        self.modules.binary_search(path).is_ok() || {
            #[cfg(feature = "rust-import")]
            {
                self.held(path).is_some_and(|held| held.module(path))
            }
            #[cfg(not(feature = "rust-import"))]
            {
                false
            }
        }
    }

    /// The type at exactly `path`.
    fn type_at(&self, path: &path::Path) -> Option<&type_def::Definition> {
        if let Ok(index) = self
            .types
            .binary_search_by(|definition| definition.path_ref().cmp(path))
        {
            return Some(&self.types[index]);
        }
        #[cfg(feature = "rust-import")]
        if let Some(held) = self.held(path) {
            return held.type_index(path).map(|index| held.type_at(index));
        }
        None
    }

    /// Look up a registered type by its canonical qualified path.
    #[must_use]
    pub fn type_(&self, path: &str) -> Option<&type_def::Definition> {
        self.ask(
            || path.to_owned(),
            |registry, path| reads::digest(&registry.type_(path)),
        );
        let path = path::Path::parse(path).ok()?;
        // Below a re-exported module, the type below the module it names.
        let found = self
            .type_at(&path)
            .or_else(|| self.type_at(&self.through_reexports(&path)?));
        // An impl's segment in another crate's table stands for the type
        // its items extend, as their owner (D1209.2).
        #[cfg(feature = "rust-import")]
        let found = found.or_else(|| {
            let extends = self.segments.get(&path)?;
            let owner = self.type_paths_with_identity(extends).into_iter().next()?;
            self.type_at(&owner)
        });
        found
    }

    #[cfg(feature = "rust-import")]
    pub fn structural(
        &self,
        path: &str,
        selector: &rawr_identity::Selector,
        kind: structural::Kind,
        instance: Option<[u8; 32]>,
    ) -> Option<&structural::Definition> {
        self.ask(
            || (path.to_owned(), selector.clone(), kind, instance),
            |registry, (path, selector, kind, instance)| {
                reads::digest(&registry.structural(path, selector, *kind, *instance))
            },
        );
        let fingerprint = selector.fingerprint();
        // A variant's selector names its constructor and its matchers, and
        // a field's its reader and its store.
        let selected = |definition: &&structural::Definition| {
            definition.selector() == &fingerprint
                && definition.instance() == instance
                && if kind.shares_selector() || definition.kind().shares_selector() {
                    definition.kind() == kind
                } else {
                    true
                }
        };
        // One type at two paths has one adapter, at one of them (D536.1):
        // `ratatui::style::Color` is also `ratatui_core::style::Color`
        // through `ratatui::macros`.
        let identity = |path: &str| {
            self.type_(path)
                .and_then(|definition| definition.identity().imported())
                .cloned()
        };
        self.structural
            .iter()
            .filter(selected)
            .find(|definition| definition.path() == path)
            .or_else(|| {
                let wanted = identity(path)?;
                self.structural
                    .iter()
                    .filter(selected)
                    .find(|definition| identity(definition.path()).as_ref() == Some(&wanted))
            })
    }

    /// Whether the runner holds a structural row of the crate type at
    /// `path` at any instance, at whichever path its rows are recorded,
    /// by the type's identity (D1157.2): native code touches a value of
    /// it somewhere.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn holds_rows_of(&self, path: &str) -> bool {
        self.ask(
            || path.to_owned(),
            |registry, path| reads::digest(&registry.holds_rows_of(path)),
        );
        let Some(wanted) = self
            .type_(path)
            .and_then(|definition| definition.identity().imported())
            .cloned()
        else {
            return false;
        };
        let mut paths = self
            .structural
            .iter()
            .map(structural::Definition::path)
            .collect::<Vec<_>>();
        paths.sort_unstable();
        paths.dedup();
        paths.into_iter().any(|held| {
            held == path
                || self
                    .type_(held)
                    .and_then(|definition| definition.identity().imported())
                    == Some(&wanted)
        })
    }

    /// The path a use of the structural row `selector` selects of the
    /// type at `path` is recorded at, which the runner's row must hold
    /// byte for byte (D1157.2): the type's one path in its facade when a
    /// row is there or none is held, else the path of a row the runner
    /// holds for the same type by its identity. The floor writes a type's
    /// rows below its own crate's root, as iced_core's
    /// `__rawr_source_iced_core::Shadow`, and a body may name it through
    /// another crate's re-export, as `__rawr_source_iced_winit::core::
    /// Shadow`. `None` when `path` names no crate type.
    #[cfg(feature = "rust-import")]
    pub fn structural_route(
        &self,
        path: &str,
        selector: &rawr_identity::Selector,
    ) -> Option<String> {
        self.ask(
            || (path.to_owned(), selector.clone()),
            |registry, (path, selector)| reads::digest(&registry.structural_route(path, selector)),
        );
        let asked = (path.into(), selector.fingerprint());
        self.routes
            .answer(&asked, || {
                self.selected_route(path, &asked.1)
                    .map(ImmutableString::from)
            })
            .map(|route| route.to_string())
    }

    /// [`Self::structural_route`] of the row whose selector's fingerprint
    /// is `fingerprint`, read again.
    #[cfg(feature = "rust-import")]
    fn selected_route(&self, path: &str, fingerprint: &[u8; 32]) -> Option<String> {
        let route = self.imported_type_path(path)?.to_string();
        let selected = self.selected.get_or_init(|| {
            let mut selected = std::collections::HashMap::<_, Vec<usize>>::new();
            for (index, definition) in self.structural.iter().enumerate() {
                selected
                    .entry(*definition.selector())
                    .or_default()
                    .push(index);
            }
            selected
        });
        let Some(rows) = selected.get(fingerprint) else {
            return Some(route);
        };
        let wanted = self.type_(path)?.identity().imported()?;
        let held = rows
            .iter()
            .map(|index| &self.structural[*index])
            .filter(|definition| {
                self.type_(definition.path())
                    .and_then(|ty| ty.identity().imported())
                    == Some(wanted)
            })
            .map(structural::Definition::path)
            .collect::<Vec<_>>();
        let chosen = [route.as_str(), path]
            .into_iter()
            .find(|preferred| held.contains(preferred))
            .or_else(|| held.first().copied())
            .unwrap_or(&route);
        Some(chosen.to_owned())
    }

    /// Whether the runner admitted the adapter `definition`.
    #[cfg(feature = "rust-import")]
    pub fn admits_structural(&self, definition: &structural::Definition) -> bool {
        self.ask(
            || definition.clone(),
            |registry, definition| reads::digest(&registry.admits_structural(definition)),
        );
        // Sorted by this key, which admits each once (`admit_structural`).
        let key = (
            definition.owner(),
            definition.path(),
            definition.selector(),
            definition.kind(),
            definition.instance(),
        );
        self.structural
            .binary_search_by(|candidate| {
                (
                    candidate.owner(),
                    candidate.path(),
                    candidate.selector(),
                    candidate.kind(),
                    candidate.instance(),
                )
                    .cmp(&key)
            })
            .is_ok_and(|index| self.structural[index] == *definition)
    }

    #[cfg(feature = "rust-import")]
    pub fn admit_structural<A: ImportAllocation + ?Sized>(
        &mut self,
        definition: structural::Definition,
        allocation: &mut A,
    ) -> Result<(), Error> {
        self.changed();
        let key = (
            definition.owner(),
            definition.path(),
            definition.selector(),
            definition.kind(),
            definition.instance(),
        );
        let index = match self.structural.binary_search_by(|candidate| {
            (
                candidate.owner(),
                candidate.path(),
                candidate.selector(),
                candidate.kind(),
                candidate.instance(),
            )
                .cmp(&key)
        }) {
            Ok(_) => {
                return Err(Error::DuplicateStructural);
            }
            Err(index) => index,
        };
        allocation.retain_checked(Some(1), definition.retained_bytes())?;
        self.structural
            .try_reserve(1)
            .map_err(|_| Error::Allocation)?;
        self.structural.insert(index, definition);
        Ok(())
    }

    /// A public type source names by `path`, also through a facade
    /// re-export (`iced::Renderer`), as Rust names a re-exported type.
    pub fn source_type(&self, path: &str) -> Option<&type_def::Definition> {
        self.ask(
            || path.to_owned(),
            |registry, path| reads::digest(&registry.source_type(path)),
        );
        self.type_by_path(&path::Path::parse(path).ok()?)
            .filter(|definition| definition.visibility() == type_def::Visibility::Public)
    }

    /// The one path of the crate type at `path`, whatever route `path`
    /// takes to it: its first in its facade, the one its signatures name
    /// it by. `iced::theme::Mode` and `iced::advanced::graphics::core::
    /// theme::Mode` are one type with one such path. `None` when `path`
    /// names no crate type.
    #[cfg(feature = "rust-import")]
    pub fn imported_type_path(&self, path: &str) -> Option<&path::Path> {
        self.ask(
            || path.to_owned(),
            |registry, path| reads::digest(&registry.imported_type_path(path)),
        );
        let identity = self.type_(path)?.identity().imported()?;
        let owner = self.type_owner(path)?;
        Some(
            self.imported_type(identity, owner, None)?
                .definition
                .path_ref(),
        )
    }

    #[cfg(feature = "rust-import")]
    pub fn imported_type(
        &self,
        identity: &type_def::import::Identity,
        owner: &facade::Dependency,
        originating: Option<&type_def::Definition>,
    ) -> Option<ImportedType<'_>> {
        self.ask(
            || (*identity, owner.clone(), originating.cloned()),
            |registry, (identity, owner, originating)| {
                reads::digest(&registry.imported_type(identity, owner, originating.as_ref()))
            },
        );
        let facade = self
            .facades
            .binary_search_by(|candidate| candidate.root().cmp(owner.root()))
            .ok()?;
        if &self.facades[facade] != owner {
            return None;
        }
        if let Some(held) = self.held_named(path::segments(owner.root()).next()?) {
            let aliases = held.identity_types(identity);
            let first = *aliases.first()?;
            let originating =
                originating.filter(|definition| definition.identity().imported() == Some(identity));
            let exact = originating.and_then(|originating| {
                aliases
                    .iter()
                    .copied()
                    .find(|alias| held.type_is_at(*alias, originating.path_ref()))
            });
            // A type below a re-exported module has its paths below each
            // module that re-exports it too.
            let exact_alias = exact.is_some()
                || aliases.len() == 1 && !self.is_reexported(held.type_at(first).path_ref());
            let definition = held.type_at(exact.unwrap_or(first));
            return Some(ImportedType {
                definition,
                alias: exact_alias.then_some(definition),
                owner: Some(&self.facades[facade]),
            });
        }
        let index = self
            .imported
            .binary_search_by(|candidate| {
                candidate
                    .identity
                    .cmp(identity)
                    .then_with(|| candidate.facade.cmp(&facade))
            })
            .ok()?;
        let aliases = &self.imported_aliases[self.imported[index].aliases.clone()];
        let originating =
            originating.filter(|definition| definition.identity().imported() == Some(identity));
        let exact = originating.and_then(|originating| {
            aliases
                .iter()
                .copied()
                .find(|alias| self.types[*alias].path_ref() == originating.path_ref())
        });
        // A type below a re-exported module has its paths below each
        // module that re-exports it too.
        let exact_alias = exact.is_some()
            || aliases.len() == 1 && !self.is_reexported(self.types[aliases[0]].path_ref());
        let alias = exact.unwrap_or(aliases[0]);
        let definition = &self.types[alias];
        Some(ImportedType {
            definition,
            alias: exact_alias.then_some(definition),
            owner: Some(&self.facades[facade]),
        })
    }

    /// The crate type `identity` names, through `owner`'s facade where it
    /// holds the type, else through the one table that holds it (D1212.2):
    /// one type whichever facade names it, as a crate type a path
    /// re-exports through another crate is `owner`'s by that path alone,
    /// as iced's `__rawr_source_iced_core::widget::Tree` is
    /// `iced_renderer`'s, whose facade holds no `tree::State` its field
    /// names. A type no link gave a home, as a table built apart from a
    /// configuration's, is the first facade's that holds it.
    #[cfg(feature = "rust-import")]
    pub fn imported_type_held(
        &self,
        identity: &type_def::import::Identity,
        owner: Option<&facade::Dependency>,
        originating: Option<&type_def::Definition>,
    ) -> Option<ImportedType<'_>> {
        self.ask(
            || *identity,
            |registry, identity| reads::digest(&registry.homes.get(identity)),
        );
        if let Some(held) = owner.and_then(|owner| self.imported_type(identity, owner, originating))
        {
            return Some(held);
        }
        if self.homes.contains_key(identity) {
            return self
                .home(identity)
                .and_then(|home| self.imported_type(identity, home, originating));
        }
        self.facades
            .iter()
            .find_map(|facade| self.imported_type(identity, facade, originating))
    }

    #[cfg(feature = "rust-import")]
    pub fn imported_type_paths<'a>(
        &'a self,
        identity: &type_def::import::Identity,
        owner: &facade::Dependency,
        reach: Reach,
    ) -> Option<impl Iterator<Item = String> + 'a> {
        self.ask(
            || (*identity, owner.clone(), reach),
            |registry, (identity, owner, reach)| {
                reads::digest(
                    &registry
                        .imported_type_paths(identity, owner, *reach)
                        .map(Iterator::collect::<Vec<_>>),
                )
            },
        );
        let facade = self
            .facades
            .binary_search_by(|candidate| candidate.root().cmp(owner.root()))
            .ok()?;
        if &self.facades[facade] != owner {
            return None;
        }
        if let Some(held) = self.held_named(path::segments(owner.root()).next()?) {
            let aliases = held.identity_types(identity);
            if aliases.is_empty() {
                return None;
            }
            return Some(
                self.type_paths(
                    aliases
                        .into_iter()
                        .map(|alias| held.type_path(alias))
                        .collect(),
                    reach,
                ),
            );
        }
        let imported = self
            .imported
            .binary_search_by(|candidate| {
                candidate
                    .identity
                    .cmp(identity)
                    .then_with(|| candidate.facade.cmp(&facade))
            })
            .ok()?;
        Some(
            self.type_paths(
                self.imported_aliases[self.imported[imported].aliases.clone()]
                    .iter()
                    .map(|alias| self.types[*alias].path_ref().clone())
                    .collect(),
                reach,
            ),
        )
    }

    /// The paths of the types at `aliases` and each other path a
    /// re-exported module gives them, as far as `reach` reads, in the order
    /// a type's paths take: a crate's hidden segment after its public
    /// paths, then path order. The public ones are found first, by a search
    /// that passes no hidden path where none leads back to a public one
    /// ([`Self::reexported`]), and the hidden ones only once a read goes
    /// past them. Nothing found is kept.
    #[cfg(feature = "rust-import")]
    fn type_paths<'a>(
        &'a self,
        aliases: Vec<path::Path>,
        reach: Reach,
    ) -> Box<dyn Iterator<Item = String> + 'a> {
        let spelled = |aliases: &[path::Path], spelling: Spelling| {
            let mut paths = aliases
                .iter()
                .filter(|alias| spelling.takes(alias))
                .cloned()
                .collect::<Vec<_>>();
            for alias in aliases {
                paths.extend(self.reexported(alias, spelling));
            }
            ranked(paths)
                .iter()
                .map(path::Path::to_string)
                .collect::<Vec<_>>()
        };
        let public = spelled(&aliases, Spelling::Public);
        match reach {
            Reach::Public => Box::new(public.into_iter()),
            Reach::Every => Box::new(public.into_iter().chain(
                std::iter::once_with(move || spelled(&aliases, Spelling::Hidden)).flatten(),
            )),
        }
    }

    /// Every path of the imported type `identity` in any facade: another
    /// crate's facade names it under that crate's hidden segment
    /// (`natives::__rawr_crate_parts_<id>::Terminal`) when a trait of that
    /// crate gives it members (#1450).
    #[cfg(feature = "rust-import")]
    pub fn imported_type_paths_anywhere<'a>(
        &'a self,
        identity: &type_def::import::Identity,
        reach: Reach,
    ) -> impl Iterator<Item = String> + 'a {
        self.ask(
            || (*identity, reach),
            |registry, (identity, reach)| {
                reads::digest(
                    &registry
                        .imported_type_paths_anywhere(identity, *reach)
                        .collect::<Vec<_>>(),
                )
            },
        );
        let start = self
            .imported
            .partition_point(|candidate| candidate.identity < *identity);
        let end = self
            .imported
            .partition_point(|candidate| candidate.identity <= *identity);
        let eager = &self.imported[start..end];
        let identity = *identity;
        // In facade order: each facade's paths of the type, held or not.
        self.facades.iter().enumerate().flat_map(
            move |(facade, dependency)| -> Box<dyn Iterator<Item = String> + 'a> {
                if let Some(held) = path::Path::parse(dependency.root())
                    .ok()
                    .and_then(|root| self.held(&root))
                {
                    return self.type_paths(
                        held.identity_types(&identity)
                            .into_iter()
                            .map(|alias| held.type_path(alias))
                            .collect(),
                        reach,
                    );
                }
                Box::new(
                    eager
                        .iter()
                        .filter(move |imported| imported.facade == facade)
                        .flat_map(move |imported| {
                            self.type_paths(
                                self.imported_aliases[imported.aliases.clone()]
                                    .iter()
                                    .map(|alias| self.types[*alias].path_ref().clone())
                                    .collect(),
                                reach,
                            )
                        }),
                )
            },
        )
    }

    /// The paths the imported type `identity` is bound at in any facade's
    /// table, in the order [`Self::imported_type_paths_anywhere`] gives
    /// them, without the other spellings a re-exported module gives each:
    /// a table holds a type's members below the paths it binds the type
    /// at, never below such a spelling, and a type re-exported through
    /// many crates' hidden segments has millions of them. A function of
    /// the installed facades, so each identity's are found once and kept
    /// while the registry is unchanged.
    #[cfg(feature = "rust-import")]
    fn bound_paths(&self, identity: &type_def::import::Identity) -> std::sync::Arc<[path::Path]> {
        self.bound
            .answer(identity, || self.bound_paths_unremembered(identity))
    }

    /// [`Self::bound_paths`], read again.
    #[cfg(feature = "rust-import")]
    fn bound_paths_unremembered(
        &self,
        identity: &type_def::import::Identity,
    ) -> std::sync::Arc<[path::Path]> {
        let start = self
            .imported
            .partition_point(|candidate| candidate.identity < *identity);
        let end = self
            .imported
            .partition_point(|candidate| candidate.identity <= *identity);
        let eager = &self.imported[start..end];
        // In facade order: each facade's paths of the type, held or not.
        self.facades
            .iter()
            .enumerate()
            .flat_map(|(facade, dependency)| {
                if let Some(held) = path::Path::parse(dependency.root())
                    .ok()
                    .and_then(|root| self.held(&root))
                {
                    return ranked(
                        held.identity_types(identity)
                            .into_iter()
                            .map(|alias| held.type_path(alias))
                            .collect(),
                    );
                }
                eager
                    .iter()
                    .filter(|imported| imported.facade == facade)
                    .flat_map(|imported| {
                        ranked(
                            self.imported_aliases[imported.aliases.clone()]
                                .iter()
                                .map(|alias| self.types[*alias].path_ref().clone())
                                .collect(),
                        )
                    })
                    .collect()
            })
            .collect()
    }

    /// Look up a registered static item by its canonical qualified path.
    #[must_use]
    pub fn item(&self, path: &str) -> Option<&item::Definition> {
        self.ask(
            || path.to_owned(),
            |registry, path| reads::digest(&registry.item(path)),
        );
        let path = path::Path::parse(path).ok()?;
        let items = self
            .item_slice(&path)
            .or_else(|| self.item_slice(&self.through_reexports(&path)?));
        // Then what another crate's impl for the owner type holds there
        // (D1209.3).
        #[cfg(feature = "rust-import")]
        let items = items.or_else(|| self.extended(&path));
        let [item] = items? else {
            return None;
        };
        Some(item)
    }

    /// The paths of the free functions and macros named `name`, in any
    /// module: `iced::widget::center` for `center`.
    pub fn functions_named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = String> + 'a {
        self.ask(
            || name.to_owned(),
            |registry, name| reads::digest(&registry.functions_named(name).collect::<Vec<_>>()),
        );
        #[allow(unused_mut)]
        let mut functions = self
            .items
            .iter()
            .filter(move |item| {
                item.path_ref().name() == name
                    && matches!(
                        item.kind(),
                        item::Kind::Function | item::Kind::IntrinsicFunction
                    )
            })
            .collect::<Vec<_>>();
        #[cfg(feature = "rust-import")]
        {
            for (held, _) in &self.held {
                functions.extend(held.functions_named(name));
            }
            functions.sort_by(|left, right| left.path_ref().cmp(right.path_ref()));
        }
        // And at each path a re-exported module gives it.
        functions.into_iter().flat_map(|item| {
            let path = item.path_ref();
            std::iter::once(path.to_string())
                .chain(
                    self.reexported(path, Spelling::Every)
                        .iter()
                        .map(path::Path::to_string),
                )
                .collect::<Vec<_>>()
        })
    }

    /// Items declared directly under `owner`, such as a type's methods.
    /// Below a re-exported module, those under the owner below the module
    /// it names.
    pub fn members<'a>(&'a self, owner: &str) -> impl Iterator<Item = &'a item::Definition> {
        self.ask(
            || owner.to_owned(),
            |registry, owner| reads::digest(&registry.members(owner).collect::<Vec<_>>()),
        );
        let Some(owner) = path::Path::parse(owner)
            .ok()
            .map(|owner| self.through_reexports(&owner).unwrap_or(owner))
        else {
            return Vec::new().into_iter();
        };
        #[cfg_attr(not(feature = "rust-import"), allow(unused_mut))]
        let mut members = self.members_at(&owner);
        // Then those of the trait impls other crates write for the owner
        // type, in their tables (D1209.3).
        #[cfg(feature = "rust-import")]
        for extending in self.extending(&owner, rawr_identity::Role::SelfType) {
            members.extend(self.members_at(&extending.segment));
        }
        members.into_iter()
    }

    /// Items declared directly under exactly `owner`.
    fn members_at(&self, owner: &path::Path) -> Vec<&item::Definition> {
        #[cfg(feature = "rust-import")]
        if let Some(held) = self.held(owner) {
            return held.members(owner);
        }
        // The items are sorted by path, so those below `owner` are the run
        // that starts where `owner` would be.
        let depth = owner.segments().len();
        let start = self.items.partition_point(|item| item.path_ref() < owner);
        self.items[start..]
            .iter()
            .take_while(|item| item.path_ref().segments().starts_with(owner.segments()))
            .filter(|item| item.path_ref().segments().len() == depth + 1)
            .collect()
    }

    pub fn overloads(&self, path: &str) -> Option<&[item::Definition]> {
        self.ask(
            || path.to_owned(),
            |registry, path| reads::digest(&registry.overloads(path)),
        );
        let path = path::Path::parse(path).ok()?;
        // `canvas::stroke::Style::Solid` through the re-export of `Style`.
        let found = self
            .item_slice(&path)
            .or_else(|| self.item_slice(&self.canonical(&path)?))
            .or_else(|| self.hidden_macro(&path));
        // Then what another crate's impl for the owner type holds there
        // (D1209.3).
        #[cfg(feature = "rust-import")]
        let found = found.or_else(|| self.extended(&path));
        found
    }

    /// The `macro_rules!` macro at a path through its crate's hidden
    /// segment, as a macro's `$crate::name!` reads
    /// (`tokio::__rawr_crate_tokio_<id>::select`). A facade holds a crate's
    /// macros at their public paths only, so the path with the segment
    /// left out ([`path::visible`]) names it, when that macro's `$crate`
    /// reads as the path up to the segment.
    fn hidden_macro(&self, path: &path::Path) -> Option<&[item::Definition]> {
        let text = path.to_string();
        if !path::is_hidden(&text) {
            return None;
        }
        let items = self.item_slice(&path::Path::parse(path::visible(&text)).ok()?)?;
        items
            .iter()
            .filter_map(item::Definition::macro_rules_source)
            .any(|rules| {
                text.strip_prefix(rules.krate())
                    .is_some_and(|rest| rest.starts_with("::"))
            })
            .then_some(items)
    }

    /// Link the imported tables installed since the last link as one
    /// configuration (D1212.2): bind each crate type of `homes` to the one
    /// table that holds it, by its root, and check each type a table's
    /// items name against its home. Then merge the impls each table writes
    /// for other tables' types beside those types' own members, and admit
    /// `families`, the tables' overload families, merged with those
    /// impls' members of their names (D1209.3). Tables install in an order
    /// that expresses no dependency, so their merges wait for all of them.
    ///
    /// # Errors
    ///
    /// [`Error::UnownedImportedType`] when no table holds a type a table
    /// names, [`Error::MisplacedImportedType`] when a type's home holds no
    /// type of it, [`Error::StaleImportedType`] when a table names a type
    /// with other parameters than its home declares, and
    /// [`Error::ImportedTypeOwners`] when an earlier link gave a type
    /// another home.
    #[cfg(feature = "rust-import")]
    pub fn link_imported(
        &mut self,
        homes: impl IntoIterator<Item = (type_def::import::Identity, ImmutableString)>,
        families: Vec<family::Pending>,
    ) -> Result<(), Error> {
        self.changed();
        let mut linked = Vec::new();
        for (identity, root) in homes {
            match self.homes.entry(identity) {
                std::collections::btree_map::Entry::Occupied(home) if *home.get() != root => {
                    return Err(Error::ImportedTypeOwners {
                        identity: hex(identity.as_bytes()),
                        first: home.get().clone(),
                        second: root,
                    });
                }
                std::collections::btree_map::Entry::Occupied(_) => {}
                std::collections::btree_map::Entry::Vacant(home) => {
                    linked.try_reserve(1).map_err(|_| Error::Allocation)?;
                    linked.push(identity);
                    home.insert(root);
                }
            }
        }
        for identity in &linked {
            self.home_parameters(identity)?;
        }
        let unlinked = std::mem::take(&mut self.unlinked);
        for table in &unlinked {
            for (identity, parameters) in &table.foreign {
                let Some(declared) = self.home_parameters(identity)? else {
                    return Err(Error::UnownedImportedType {
                        facade: table.root.clone(),
                        identity: hex(identity.as_bytes()),
                    });
                };
                if declared != *parameters {
                    return Err(Error::StaleImportedType {
                        facade: table.root.clone(),
                        identity: hex(identity.as_bytes()),
                        home: self.homes[identity].clone(),
                        expected: *parameters,
                        actual: declared,
                    });
                }
            }
        }
        let linked = linked
            .into_iter()
            .map(|identity| (identity, self.homes[&identity].clone()))
            .collect::<Vec<_>>();
        self.declare(|digest| {
            for (identity, root) in &linked {
                digest.update(b"home");
                digest.update(identity.as_bytes());
                framed(digest, root.as_bytes());
            }
        });
        for table in unlinked {
            self.merge_extensions(table.extensions, &table.root)?;
        }
        self.defer_imported(families)
    }

    /// The root of the table that holds each crate type a link bound, by
    /// its identity, in identity order (D1212.2).
    #[cfg(feature = "rust-import")]
    pub fn homes(
        &self,
    ) -> impl ExactSizeIterator<Item = (&type_def::import::Identity, &ImmutableString)> {
        self.homes.iter()
    }

    /// How many type parameters the table that holds the crate type
    /// `identity` declares it with, read without building a runner image's
    /// entry (#1518); `None` when no table holds it.
    ///
    /// # Errors
    ///
    /// [`Error::MisplacedImportedType`] when its home holds no such type.
    #[cfg(feature = "rust-import")]
    fn home_parameters(
        &self,
        identity: &type_def::import::Identity,
    ) -> Result<Option<usize>, Error> {
        let Some(root) = self.homes.get(identity) else {
            return Ok(None);
        };
        let declared = self.home(identity).and_then(|home| {
            if let Some(held) = self.held_named(path::segments(home.root()).next()?) {
                return held.type_parameters(identity);
            }
            let facade = self
                .facades
                .binary_search_by(|facade| facade.root().cmp(home.root()))
                .ok()?;
            let index = self
                .imported
                .binary_search_by(|candidate| {
                    candidate
                        .identity
                        .cmp(identity)
                        .then_with(|| candidate.facade.cmp(&facade))
                })
                .ok()?;
            let first = self.imported_aliases[self.imported[index].aliases.start];
            Some(self.types[first].parameters().len())
        });
        declared
            .map(Some)
            .ok_or_else(|| Error::MisplacedImportedType {
                identity: hex(identity.as_bytes()),
                home: root.clone(),
            })
    }

    /// The installed table that holds the crate type `identity`, as the
    /// configuration's link gave it (D1212.2).
    #[cfg(feature = "rust-import")]
    fn home(&self, identity: &type_def::import::Identity) -> Option<&facade::Dependency> {
        let root = self.homes.get(identity)?;
        self.facades
            .binary_search_by(|facade| facade.root().cmp(root))
            .ok()
            .map(|index| &self.facades[index])
    }

    /// Admit `families`, each merged with the members of its name of the
    /// impls other tables write for its owner type (D1209.3).
    #[cfg(feature = "rust-import")]
    fn defer_imported(&mut self, families: Vec<family::Pending>) -> Result<(), Error> {
        // A family at a member of a type other crates' impls extend holds
        // theirs of its name too (D1209.3).
        let families = families
            .into_iter()
            .map(|family| {
                let (Some(owner), name) = (family.path().parent(), family.path().name()) else {
                    return family;
                };
                let extended = self
                    .extending(&owner, rawr_identity::Role::SelfType)
                    .flat_map(|extending| self.members_at(&extending.segment))
                    .filter(|member| member.path_ref().name() == name)
                    .cloned()
                    .collect::<Vec<_>>();
                if extended.is_empty() {
                    return family;
                }
                let path = family.path().clone();
                let mut methods = family.methods().to_vec();
                methods.extend(extended);
                family::Pending::merged(path, methods)
            })
            .collect::<Vec<_>>();
        self.merged
            .retain(|path, _| families.iter().all(|family| family.path() != path));
        for family in &families {
            // Families stay sorted by path, so a prior one is found by search.
            if self.item_slice(family.path()).is_some()
                || self
                    .families
                    .binary_search_by(|prior| prior.path().cmp(family.path()))
                    .is_ok()
            {
                return Err(Error::DuplicateFacadeOverloadInputs {
                    item: family.path().to_string().into(),
                });
            }
        }
        self.families
            .try_reserve_exact(families.len())
            .map_err(|_| Error::Allocation)?;
        self.declare(|digest| {
            for family in &families {
                digest.update(b"family");
                framed(digest, family.path().to_string().as_bytes());
                for method in family.methods() {
                    // A facade a signature names hashes as its proof's
                    // digest, never its contract written out.
                    std::hash::Hash::hash(&method.fingerprint(), &mut Hashing(digest));
                }
            }
        });
        self.families.extend(families);
        self.families
            .sort_by(|left, right| left.path().cmp(right.path()));
        Ok(())
    }

    /// Admit one proof-backed application's method, owned by the facade of
    /// `root`. Its key is the source call's; one key has one application.
    #[cfg(feature = "rust-import")]
    pub fn admit_applied(
        &mut self,
        key: [u8; 32],
        root: &str,
        item: item::Definition,
    ) -> Result<(), Error> {
        self.changed();
        let owner = self
            .facades
            .iter()
            .find(|facade| facade.root() == root)
            .cloned()
            .ok_or_else(|| Error::MissingFacadeModule {
                path: item.path().to_string().into(),
                module: root.into(),
            })?;
        match self
            .applied
            .binary_search_by(|applied| applied.key.cmp(&key))
        {
            Ok(index) if self.applied[index].item.fingerprint() == item.fingerprint() => Ok(()),
            Ok(_) => Err(Error::DuplicateFacadeOverloadInputs {
                item: item.path().to_string().into(),
            }),
            Err(index) => {
                self.applied.try_reserve(1).map_err(|_| Error::Allocation)?;
                self.applied.insert(index, Applied { key, item, owner });
                Ok(())
            }
        }
    }

    /// Whether the runner admitted the proof-backed application
    /// `identity`.
    #[cfg(feature = "rust-import")]
    pub fn admits_application(&self, identity: &[u8; 32]) -> bool {
        self.ask(
            || *identity,
            |registry, identity| reads::digest(&registry.admits_application(identity)),
        );
        self.applied
            .iter()
            .any(|applied| applied.item.application() == Some(identity))
    }

    /// The proof-backed application answering the source call `key`.
    #[cfg(feature = "rust-import")]
    pub fn applied(&self, key: &[u8; 32]) -> Option<(&item::Definition, &facade::Dependency)> {
        self.ask(
            || *key,
            |registry, key| reads::digest(&registry.applied(key)),
        );
        self.applied
            .binary_search_by(|applied| applied.key.cmp(key))
            .ok()
            .map(|index| (&self.applied[index].item, &self.applied[index].owner))
    }

    #[cfg(feature = "rust-import")]
    pub fn pending_family(&self, qualified: &str) -> Option<&family::Pending> {
        self.ask(
            || qualified.to_owned(),
            |registry, qualified| reads::digest(&registry.pending_family(qualified)),
        );
        let path = path::Path::parse(qualified).ok()?;
        self.pending_family_at(&path)
            .or_else(|| self.pending_family_at(&self.canonical(&path)?))
    }

    /// The family at exactly `path`: one this registry merged or deferred,
    /// else a held facade's.
    #[cfg(feature = "rust-import")]
    fn pending_family_at(&self, path: &path::Path) -> Option<&family::Pending> {
        self.families
            .binary_search_by(|family| family.path().cmp(path))
            .ok()
            .map(|index| &self.families[index])
            .or_else(|| self.held(path)?.family(path))
    }

    /// Return the exact facade owner of a registered type: the facade that
    /// declares it, whichever facade's module `path` reaches it through, as
    /// `iced_widget::core::Layout` is iced_core's.
    ///
    /// Legacy direct type registrations return `None`.
    #[must_use]
    pub fn type_owner(&self, path: &str) -> Option<&facade::Dependency> {
        self.ask(
            || path.to_owned(),
            |registry, path| reads::digest(&registry.type_owner(path)),
        );
        let path = path::Path::parse(path).ok()?;
        let declared = self.type_by_path(&path).map(type_def::Definition::path_ref);
        self.owner_for_path(declared.unwrap_or(&path))
    }

    pub fn trait_types(
        &self,
    ) -> impl Iterator<Item = (&type_def::Definition, &facade::Dependency)> {
        self.ask(
            || (),
            |registry, ()| reads::digest(&registry.trait_types().collect::<Vec<_>>()),
        );
        self.types.iter().filter_map(|definition| {
            (definition.role() == type_def::Role::Trait)
                .then(|| {
                    self.owner_for_path(definition.path_ref())
                        .map(|owner| (definition, owner))
                })
                .flatten()
        })
    }

    /// Return the exact facade owner of a registered item.
    #[must_use]
    pub fn item_owner(&self, path: &str) -> Option<&facade::Dependency> {
        self.ask(
            || path.to_owned(),
            |registry, path| reads::digest(&registry.item_owner(path)),
        );
        let path = path::Path::parse(path).ok()?;
        self.owner_for_path(&path)
    }

    /// Return the exact proof for an installed facade root.
    #[must_use]
    pub fn facade_fingerprint(&self, root: &str) -> Option<&facade::Fingerprint> {
        self.ask(
            || root.to_owned(),
            |registry, root| reads::digest_whole(&registry.facade_fingerprint(root)),
        );
        let root = path::Path::parse(root).ok()?;
        self.facades
            .binary_search_by(|facade| facade.root().cmp(root.name()))
            .ok()
            .map(|index| self.facades[index].fingerprint())
    }

    pub fn is_builtin(&self, path: &str) -> bool {
        BUILTIN_TYPES.contains(&path)
    }

    pub fn entry(&self, qualified: &str) -> Option<Entry<'_>> {
        self.ask(
            || qualified.to_owned(),
            |registry, qualified| reads::digest(&registry.entry(qualified)),
        );
        let path = path::Path::parse(qualified).ok()?;
        // Below a re-exported module, what lies below the module it names;
        // below a crate's whole-crate re-export, as iced_winit's `core`, what
        // lies at the path it stands for (#2698).
        self.entry_at(&path)
            .or_else(|| self.entry_at(&self.through_reexports(&path)?))
            .or_else(|| self.entry_at(&self.canonical(&path)?))
    }

    fn entry_at(&self, path: &path::Path) -> Option<Entry<'_>> {
        if self.has_module(path) {
            Some(match self.item_slice(path) {
                Some(items) => Entry::ModuleItem(items),
                None => Entry::Module,
            })
        } else if let Some(ty) = self.type_by_path(path) {
            (ty.visibility() == type_def::Visibility::Public).then_some(Entry::Type(ty))
        } else if let Some(builtin) = self.builtin_alias(path) {
            Some(Entry::Builtin(builtin))
        } else if let Some(alias) = self.type_alias(path) {
            Some(Entry::TypeAlias(alias))
        } else {
            if path
                .parent()
                .and_then(|parent| self.type_by_path(&parent))
                .is_some_and(|owner| owner.visibility() == type_def::Visibility::Private)
            {
                return None;
            }
            self.item_slice(path).map(Entry::Item)
        }
    }

    /// The names a glob import of `module` binds: each module, type and item
    /// directly inside it that resolves as an import, sorted and distinct.
    pub fn children(&self, module: &str) -> Vec<ImmutableString> {
        self.ask(
            || module.to_owned(),
            |registry, module| reads::digest(&registry.children(module)),
        );
        let Ok(module) = path::Path::parse(module) else {
            return Vec::new();
        };
        let mut names = self.inside(&module);
        // A re-exported module's are those of the module it names.
        if let Some(reexported) = self.through_reexports(&module) {
            names.extend(self.inside(&reexported));
            names.sort_unstable();
            names.dedup();
        }
        names
    }

    fn inside(&self, module: &path::Path) -> Vec<ImmutableString> {
        let inside = |path: &path::Path| {
            path.segments().len() == module.segments().len() + 1
                && path.segments().starts_with(module.segments())
        };
        // Each table is sorted by path, so the paths below `module` are
        // one run of it.
        let aliases = below(&self.aliases, |(alias, _)| alias, module);
        #[allow(unused_mut)]
        let mut candidates = below(&self.modules, |path| path, module)
            .iter()
            .chain(
                below(&self.types, type_def::Definition::path_ref, module)
                    .iter()
                    .map(type_def::Definition::path_ref),
            )
            .chain(
                below(&self.items, item::Definition::path_ref, module)
                    .iter()
                    .map(item::Definition::path_ref),
            )
            .chain(
                aliases
                    .iter()
                    .filter(|(_, target)| is_builtin_alias_target(target))
                    .map(|(alias, _)| alias),
            )
            .chain(
                below(&self.type_aliases, facade::TypeAlias::path, module)
                    .iter()
                    .map(facade::TypeAlias::path),
            )
            .chain(
                aliases
                    .iter()
                    .filter(|(alias, _)| inside(alias))
                    .filter(|(alias, _)| self.enum_variant(&alias.to_string()).is_some())
                    .map(|(alias, _)| alias),
            )
            .filter(|path| inside(path))
            .cloned()
            .collect::<Vec<_>>();
        #[cfg(feature = "rust-import")]
        if let Some(held) = self.held(module) {
            let held = held.inside(module);
            candidates.extend(held.modules);
            candidates.extend(held.types);
            candidates.extend(held.items);
            candidates.extend(held.aliases.into_iter().filter_map(|(alias, kind)| {
                (kind == source::Kind::Builtin || self.enum_variant(&alias.to_string()).is_some())
                    .then_some(alias)
            }));
        }
        let mut names = candidates
            .iter()
            .filter(|path| {
                let qualified = path.segments().join("::");
                self.entry(&qualified).is_some() || self.enum_variant(&qualified).is_some()
            })
            .map(|path| ImmutableString::from(path.name()))
            .collect::<Vec<_>>();
        names.sort_unstable();
        names.dedup();
        names
    }

    fn preflight(&self, definition: &facade::Definition) -> Result<(), Error> {
        let root = definition.root_path();
        #[cfg(feature = "rust-import")]
        if let (Some(image), Some(held)) = (&self.image, definition.held())
            && !std::ptr::addr_eq(
                crate::Shared::as_ptr(image),
                crate::Shared::as_ptr(&held.image()),
            )
        {
            return Err(Error::ForeignImage {
                root: root.to_string().into(),
            });
        }
        if self
            .facades
            .binary_search_by(|facade| facade.root().cmp(root.name()))
            .is_ok()
            || self.entry_kind(root).is_some()
        {
            return Err(Error::RegistryConflict {
                path: root.to_string().into(),
                existing: self.entry_kind(root).unwrap_or("bindings"),
                incoming: "bindings",
            });
        }

        for module in definition.modules() {
            self.ensure_registry_vacant(module, "module")?;
        }
        for incoming in definition.type_map() {
            let path = incoming.path_ref();
            self.ensure_registry_vacant(path, "type")?;
            for projection in incoming.projections() {
                let Some(target) = projection.external_target() else {
                    continue;
                };
                let Some(installed_facade) = self.facade_fingerprint_path(target.facade_root())
                else {
                    return Err(Error::MissingFacadeDependency {
                        source: incoming.path().into(),
                        facade: target.facade_root().to_string().into(),
                    });
                };
                let target_definition = self.type_by_path(target.contract().path_ref());
                if installed_facade != target.facade()
                    || target_definition
                        .map(type_def::Definition::contract)
                        .as_ref()
                        != Some(target.contract())
                {
                    return Err(Error::FacadeDependencyMismatch {
                        source: incoming.path().into(),
                        target: target.path().into(),
                    });
                }
            }
            if let Some(existing) = self.type_with_identity(incoming.identity())
                && !existing.same_identity_contract(incoming)
            {
                return Err(Error::ConflictingHostIdentity {
                    existing: existing.path().into(),
                    incoming: incoming.path().into(),
                });
            }
        }
        for (path, items) in definition.item_sets() {
            self.ensure_registry_vacant(path, "item")?;
            for item in items {
                for export in item.signature().external_types() {
                    self.validate_export(item.path(), export)?;
                }
            }
        }
        Ok(())
    }

    fn validate_export(&self, source: String, export: &type_def::Export) -> Result<(), Error> {
        let Some(installed_facade) = self.facade_fingerprint_path(export.facade_root()) else {
            return Err(Error::MissingFacadeDependency {
                source: source.into(),
                facade: export.facade_root().to_string().into(),
            });
        };
        let target_definition = self.type_by_path(export.contract().path_ref());
        if installed_facade != export.facade()
            || target_definition
                .map(type_def::Definition::contract)
                .as_ref()
                != Some(export.contract())
        {
            return Err(Error::FacadeDependencyMismatch {
                source: source.into(),
                target: export.path().into(),
            });
        }
        Ok(())
    }

    fn ensure_registry_vacant(
        &self,
        path: &path::Path,
        incoming: &'static str,
    ) -> Result<(), Error> {
        if let Some(existing) = self.entry_kind(path) {
            return Err(Error::RegistryConflict {
                path: path.to_string().into(),
                existing,
                incoming,
            });
        }
        Ok(())
    }

    fn entry_kind(&self, path: &path::Path) -> Option<&'static str> {
        if self.has_module(path) {
            Some("module")
        } else if self.type_at(path).is_some() {
            Some("type")
        } else if self.item_slice(path).is_some() {
            Some("item")
        } else {
            None
        }
    }

    fn type_by_path(&self, path: &path::Path) -> Option<&type_def::Definition> {
        self.type_at(path)
            .or_else(|| self.type_at(&self.canonical(path)?))
    }

    /// The enum whose variant `qualified` names, as `Enum::Variant` or
    /// through a facade's re-export of the variant: `iced::Center` is
    /// `iced::Alignment::Center`. The enum's path, as the facade spells it.
    pub fn enum_variant(&self, qualified: &str) -> Option<ImmutableString> {
        self.ask(
            || qualified.to_owned(),
            |registry, qualified| reads::digest(&registry.enum_variant(qualified)),
        );
        let path = path::Path::parse(qualified).ok()?;
        let path = self.canonical(&path).unwrap_or(path);
        let owner = path.parent()?;
        let ty = self.type_by_path(&owner)?;
        if ty.visibility() != type_def::Visibility::Public {
            return None;
        }
        let type_def::Shape::Enum { variants, .. } = ty.shape() else {
            return None;
        };
        variants
            .iter()
            .any(|variant| variant.name() == path.name())
            .then(|| ty.path_ref().to_string().into())
    }

    /// The variants of the public crate enum `qualified` names, as a glob
    /// import of it (`use iced::Alignment::*;`) reaches them.
    pub fn enum_variants(&self, qualified: &str) -> Option<Vec<ImmutableString>> {
        self.ask(
            || qualified.to_owned(),
            |registry, qualified| reads::digest(&registry.enum_variants(qualified)),
        );
        let path = path::Path::parse(qualified).ok()?;
        let path = self.canonical(&path).unwrap_or(path);
        let ty = self.type_by_path(&path)?;
        if ty.visibility() != type_def::Visibility::Public {
            return None;
        }
        let type_def::Shape::Enum { variants, .. } = ty.shape() else {
            return None;
        };
        Some(
            variants
                .iter()
                .map(|variant| ImmutableString::from(variant.name()))
                .collect(),
        )
    }

    /// A crate type alias that passes its own parameters on, all and in
    /// order, to the imported type `identity`, as iced's `canvas::Cache<
    /// Renderer = ..>` does to `geometry::Cache<Renderer>`. Its path reaches
    /// the type's associated functions when the type has no path of its own.
    #[cfg(feature = "rust-import")]
    pub fn passing_alias(
        &self,
        identity: &type_def::import::Identity,
    ) -> Option<&facade::TypeAlias> {
        self.ask(
            || *identity,
            |registry, identity| reads::digest(&registry.passing_alias(identity)),
        );
        self.type_aliases.iter().find(|alias| {
            matches!(
                alias.target().shape(),
                type_ref::Shape::Imported { identity: target, arguments }
                    if target == identity
                        && arguments.len() == alias.parameters().len()
                        && arguments.iter().zip(alias.parameters()).all(|(argument, parameter)| {
                            matches!(
                                argument.shape(),
                                type_ref::Shape::Parameter(name)
                                    if name.to_string() == parameter.as_str()
                            )
                        })
            )
        })
    }

    /// The crate type alias at `path` (`Entry::TypeAlias`), or at the path
    /// a facade re-export of it names.
    pub(crate) fn type_alias(&self, path: &path::Path) -> Option<&facade::TypeAlias> {
        self.ask(
            || path.clone(),
            |registry, path| reads::digest(&registry.type_alias(path)),
        );
        self.type_alias_at(path)
            .or_else(|| self.type_alias_at(&self.canonical(path)?))
    }

    /// The crate type alias at `path` itself.
    fn type_alias_at(&self, path: &path::Path) -> Option<&facade::TypeAlias> {
        self.type_aliases
            .binary_search_by(|alias| alias.path().cmp(path))
            .ok()
            .map(|index| &self.type_aliases[index])
    }

    /// Whether `qualified` names a crate's derive macro, as
    /// `serde::Serialize`, directly or through a facade re-export.
    pub fn derive_macro(&self, qualified: &str) -> bool {
        self.ask(
            || qualified.to_owned(),
            |registry, qualified| reads::digest(&registry.derive_macro(qualified)),
        );
        let Ok(path) = path::Path::parse(qualified) else {
            return false;
        };
        let found = |path: &path::Path| {
            let found = self.derives.binary_search(path).is_ok();
            #[cfg(feature = "rust-import")]
            let found = found || self.held(path).is_some_and(|held| held.derive(path));
            found
        };
        found(&path) || self.canonical(&path).is_some_and(|path| found(&path))
    }

    #[cfg(feature = "rust-import")]
    /// The header of the crate trait at `path`, or at the path a facade
    /// re-export of it names (D604).
    pub fn trait_header(&self, path: &path::Path) -> Option<&facade::TraitHeader> {
        self.ask(
            || path.clone(),
            |registry, path| reads::digest(&registry.trait_header(path)),
        );
        let found = |path: &path::Path| {
            self.trait_headers
                .binary_search_by(|header| header.path.cmp(path))
                .ok()
                .map(|index| &self.trait_headers[index])
                .or_else(|| self.held(path)?.trait_header(path))
        };
        found(path).or_else(|| found(&self.canonical(path)?))
    }

    /// The name a trait object of the crate trait `identity` has (D872):
    /// the first path, in order, of the headers the facades write for it,
    /// held ones too, so one trait reached through several crates' paths
    /// is one trait.
    #[cfg(feature = "rust-import")]
    pub fn trait_name(&self, identity: &[u8; 32]) -> Option<ImmutableString> {
        self.ask(
            || *identity,
            |registry, identity| reads::digest(&registry.trait_name(identity)),
        );
        self.traits.names.answer(identity, || {
            self.each_trait_header()
                .filter(|header| header.identity == *identity)
                .map(|header| header.path.to_string())
                .min()
                .map(ImmutableString::from)
        })
    }

    /// Each crate trait's header the facades write, held ones too.
    #[cfg(feature = "rust-import")]
    fn each_trait_header(&self) -> impl Iterator<Item = &facade::TraitHeader> {
        let held = self.held.iter().flat_map(|(held, _)| held.trait_headers());
        self.trait_headers.iter().chain(held)
    }

    /// The identity of each crate trait whose header `declares`, each
    /// once, in order.
    #[cfg(feature = "rust-import")]
    fn traits_where(
        &self,
        declares: impl Fn(&facade::TraitHeader) -> bool,
    ) -> std::sync::Arc<[[u8; 32]]> {
        let mut found = self
            .each_trait_header()
            .filter(|header| declares(header))
            .map(|header| header.identity)
            .collect::<Vec<_>>();
        found.sort_unstable();
        found.dedup();
        found.into()
    }

    /// Each crate trait that declares an associated type `name`, by its
    /// identity, held ones too, each once: a projection `T::Paragraph` of
    /// a crate type is one of theirs that an impl gives the type.
    #[cfg(feature = "rust-import")]
    pub fn traits_declaring(&self, name: &str) -> Vec<[u8; 32]> {
        self.ask(
            || name.to_owned(),
            |registry, name| reads::digest(&registry.traits_declaring(name)),
        );
        self.traits
            .declaring
            .answer(&ImmutableString::from(name), || {
                self.traits_where(|header| header.associated.iter().any(|own| own.as_str() == name))
            })
            .to_vec()
    }

    /// Each crate trait that declares an associated function `name`, by
    /// its identity, held ones too, each once: a method call `value.name(..)`
    /// of a crate type may select one of theirs that an impl gives the type
    /// or leaves to the trait.
    #[cfg(feature = "rust-import")]
    pub fn traits_with_method(&self, name: &str) -> Vec<[u8; 32]> {
        self.ask(
            || name.to_owned(),
            |registry, name| reads::digest(&registry.traits_with_method(name)),
        );
        self.traits
            .with_method
            .answer(&ImmutableString::from(name), || {
                self.traits_where(|header| {
                    header
                        .methods()
                        .is_some_and(|methods| methods.iter().any(|own| own.as_str() == name))
                })
            })
            .to_vec()
    }

    /// The path of the crate type `identity`, for a diagnostic: the first,
    /// in order, of the paths the facades hold it at, held ones too, as
    /// [`Self::trait_name`] names a trait.
    #[cfg(feature = "rust-import")]
    pub fn imported_type_name(
        &self,
        identity: &type_def::import::Identity,
    ) -> Option<ImmutableString> {
        self.ask(
            || *identity,
            |registry, identity| reads::digest(&registry.imported_type_name(identity)),
        );
        let held = self.held.iter().flat_map(|(held, _)| {
            held.identity_types(identity)
                .into_iter()
                .map(|index| held.type_path(index).to_string())
        });
        let start = self
            .imported
            .partition_point(|candidate| candidate.identity < *identity);
        let end = self
            .imported
            .partition_point(|candidate| candidate.identity <= *identity);
        self.imported[start..end]
            .iter()
            .flat_map(|index| &self.imported_aliases[index.aliases.clone()])
            .map(|alias| self.types[*alias].path_ref().to_string())
            .chain(held)
            .min()
            .map(ImmutableString::from)
    }

    /// Every path the facades write a header of the crate trait
    /// `identity` at, held ones too: one trait a crate re-exports has
    /// members under each (`Trait::__rawr_self::m`).
    #[cfg(feature = "rust-import")]
    pub fn trait_paths(&self, identity: &[u8; 32]) -> Vec<path::Path> {
        self.ask(
            || *identity,
            |registry, identity| reads::digest(&registry.trait_paths(identity)),
        );
        self.traits
            .paths
            .answer(identity, || {
                let mut paths = self
                    .each_trait_header()
                    .filter(|header| header.identity == *identity)
                    .map(|header| header.path.clone())
                    .collect::<Vec<_>>();
                paths.sort_by_key(ToString::to_string);
                paths.dedup();
                paths.into()
            })
            .to_vec()
    }

    /// The crates' impls of the trait whose identity is `identity` (D604).
    #[cfg(feature = "rust-import")]
    pub fn impl_headers(&self, identity: [u8; 32]) -> impl Iterator<Item = &facade::ImplHeader> {
        self.owned_impl_headers(identity).map(|(header, _)| header)
    }

    /// The crates' impls of the trait whose identity is `identity`, each
    /// with the facade that declares it, whose types its header names: a
    /// game's `impl Framed<Message> for` its own opaque type names that
    /// type as only the game's facade has it.
    #[cfg(feature = "rust-import")]
    pub fn owned_impl_headers(
        &self,
        identity: [u8; 32],
    ) -> impl Iterator<Item = (&facade::ImplHeader, Option<&facade::Dependency>)> {
        self.ask(
            || identity,
            |registry, identity| {
                reads::digest(&registry.owned_impl_headers(*identity).collect::<Vec<_>>())
            },
        );
        // Each held facade's impls go where its install put them.
        let mut headers = Vec::new();
        let mut start = 0;
        for (held, position) in self.held_by_install() {
            self.registered_impls(identity, start..position, &mut headers);
            let owner = self.facade(&held.root().to_string());
            headers.extend(
                held.impl_headers(&identity)
                    .into_iter()
                    .map(|header| (header, owner)),
            );
            start = position;
        }
        self.registered_impls(identity, start..self.impl_headers.len(), &mut headers);
        headers.into_iter()
    }

    /// The registered impls of the trait `identity` within `range` of
    /// `impl_headers`, each with the facade that declares it, onto
    /// `headers`.
    #[cfg(feature = "rust-import")]
    fn registered_impls<'s>(
        &'s self,
        identity: [u8; 32],
        range: std::ops::Range<usize>,
        headers: &mut Vec<(&'s facade::ImplHeader, Option<&'s facade::Dependency>)>,
    ) {
        let indices = self
            .impl_index
            .get(&identity)
            .map_or(&[][..], Vec::as_slice);
        let first = indices.partition_point(|index| *index < range.start);
        for &index in indices[first..]
            .iter()
            .take_while(|index| **index < range.end)
        {
            let header = &self.impl_headers[index];
            let roots = self.impl_roots.partition_point(|(end, _)| *end <= index);
            let owner = self
                .impl_roots
                .get(roots)
                .and_then(|(_, root)| self.facade(root));
            headers.push((header, owner));
        }
    }

    /// The registered facade whose root is `root`.
    #[cfg(feature = "rust-import")]
    fn facade(&self, root: &str) -> Option<&facade::Dependency> {
        self.facades
            .binary_search_by(|facade| facade.root().cmp(root))
            .ok()
            .map(|index| &self.facades[index])
    }

    /// The held facades, each with where its impl headers go, in the order
    /// they were installed.
    #[cfg(feature = "rust-import")]
    fn held_by_install(&self) -> Vec<(&dyn Source, usize)> {
        let mut held = self.held.iter().collect::<Vec<_>>();
        held.sort_by_key(|(_, installed)| *installed);
        held.into_iter()
            .map(|(facade, (position, _))| (&**facade, *position))
            .collect()
    }

    /// The builtin a facade names at `path` (`Entry::Builtin`).
    pub fn builtin_alias(&self, path: &path::Path) -> Option<&str> {
        self.ask(
            || path.clone(),
            |registry, path| reads::digest(&registry.builtin_alias(path)),
        );
        let found = named(&self.aliases, path).iter().find_map(|(_, target)| {
            is_builtin_alias_target(target).then(|| target.segments()[0].as_str())
        });
        #[cfg(feature = "rust-import")]
        let found = found.or_else(|| {
            let (_, target) = self
                .held(path)?
                .alias(path, &|kind| kind == source::Kind::Builtin)?;
            Some(target.segments()[0].as_str())
        });
        found
    }

    /// The std path `qualified` names through a crate's re-export of a std
    /// item, as `iced::time::Duration` is `std::time::Duration`. A re-export
    /// of an item by its definition, whose module is private, as futures's
    /// `task::Context` is `std::task::wake::Context`, is the item's public
    /// path, as a program writes it (`std::task::Context`).
    pub fn std_alias(&self, qualified: &str) -> Option<ImmutableString> {
        self.ask(
            || qualified.to_owned(),
            |registry, qualified| reads::digest(&registry.std_alias(qualified)),
        );
        let path = path::Path::parse(qualified).ok()?;
        let found = through_alias(&self.aliases, &path, is_std_alias_target);
        #[cfg(feature = "rust-import")]
        let found = found.or_else(|| {
            self.held(&path)?
                .through_alias(&path, &|kind| kind == source::Kind::Std)
        });
        let found = found?.to_string();
        let segments = found.split("::").collect::<Vec<_>>();
        let public = [
            crate::std_table::Namespace::Type,
            crate::std_table::Namespace::Value,
            crate::std_table::Namespace::Macro,
        ]
        .into_iter()
        .any(|namespace| crate::std_table::resolve(&segments, namespace).is_ok());
        if public {
            return Some(found.into());
        }
        Some(
            crate::std_table::public_path(&found)
                .map_or_else(|| found.as_str().into(), ImmutableString::from),
        )
    }

    /// The canonical spelling of a path through a facade re-export:
    /// `iced::event::Event::Keyboard` is `iced::Event::Keyboard`.
    pub fn canonical(&self, path: &path::Path) -> Option<path::Path> {
        self.ask(
            || path.clone(),
            |registry, path| reads::digest(&registry.canonical(path)),
        );
        #[cfg(feature = "rust-import")]
        let found = self
            .canonicals
            .answer(path, || self.canonical_unremembered(path));
        #[cfg(not(feature = "rust-import"))]
        let found = self.canonical_unremembered(path);
        found
    }

    /// [`Self::canonical`], read again.
    fn canonical_unremembered(&self, path: &path::Path) -> Option<path::Path> {
        let found = self.rebased(path);
        // An associated item named through another path of its owner type,
        // when the path found so far holds nothing.
        #[cfg(feature = "rust-import")]
        if found.as_ref().is_none_or(|found| !self.holds(found)) {
            return self.through_owner(path).or(found);
        }
        found
    }

    /// `path` through the re-exported modules above it and the facades'
    /// aliases: [`Self::canonical`] short of its owner type's other paths.
    fn rebased(&self, path: &path::Path) -> Option<path::Path> {
        let through = self.through_reexports(path);
        let path = through.as_ref().unwrap_or(path);
        let found = through_alias(&self.aliases, path, |target| {
            !is_builtin_alias_target(target)
        });
        #[cfg(feature = "rust-import")]
        let found = found.or_else(|| {
            self.held(path)?
                .through_alias(path, &|kind| kind != source::Kind::Builtin)
        });
        found.or(through)
    }

    /// The associated item `path` names, a const, function or type of an
    /// inherent impl, at another path of its owner type that holds it, as
    /// `iced_core::Size::ZERO` is `iced_core::size::Size::ZERO`. A crate's
    /// re-export of a type is a type of its own at that path with the same
    /// identity, and the type's members are bound once, below the path
    /// that defines it (D1158.1), so no re-export rebases what lies below
    /// the type. A trait impl's member is found by its trait, as Rust
    /// selects it, never here: `Theme::default()` under a `Catalog` bound
    /// is that catalog's `default`, not another trait's at the type.
    #[cfg(feature = "rust-import")]
    fn through_owner(&self, path: &path::Path) -> Option<path::Path> {
        let owner = path.parent()?;
        let identity = *self
            .type_at(&owner)
            .or_else(|| self.type_at(&self.rebased(&owner)?))?
            .identity()
            .imported()?;
        let member = path.name_owned();
        let holding = self.owner_members.answer(&(identity, member.clone()), || {
            self.bound_paths(&identity)
                .iter()
                .filter(|other| {
                    let candidate = other.child(&member);
                    self.item_slice(&candidate)
                        .is_some_and(|items| items.iter().any(|item| item.trait_of().is_none()))
                        || self.type_at(&candidate).is_some()
                        || self.type_alias_at(&candidate).is_some()
                })
                .cloned()
                .collect()
        });
        holding
            .iter()
            .filter(|other| **other != owner)
            .find_map(|other| path.rebase(&owner, other))
    }

    /// Whether an item, a type or a type alias is at `path`.
    #[cfg(feature = "rust-import")]
    fn holds(&self, path: &path::Path) -> bool {
        self.item_slice(path).is_some()
            || self.type_at(path).is_some()
            || self.type_alias_at(path).is_some()
    }

    /// `path` below the module each re-exported module above it names, as
    /// `iced_renderer::wgpu::Engine` is `iced_wgpu::Engine` where a facade
    /// holds iced_wgpu's entries once (`facade::Builder::
    /// imported_reexport`), or `None` when no re-exported module is above
    /// it.
    fn through_reexports(&self, path: &path::Path) -> Option<path::Path> {
        through_reexports(&self.reexports, path).or_else(|| {
            // A module the program names by another path than the one its
            // items are bound at (D1123.1): what lies below the bound one.
            let respelled = through_reexports(self.respelled.get()?, path)?;
            Some(through_reexports(&self.reexports, &respelled).unwrap_or(respelled))
        })
    }

    /// Take `spellings`, each other path a program names a module by with
    /// the path its runner binds the module's items at (D1123.1), so an
    /// entry below the one is found below the other: the save that names
    /// `iced::widget::container::rounded_box` finds the function the runner
    /// binds as `__rawr_source_iced_widget::container::rounded_box`. They
    /// are the configuration's, as the facades are, so only the first
    /// program a registry resolves sets them.
    #[cfg(feature = "rust-import")]
    pub fn respell(&self, spellings: &[(Box<str>, Box<str>)]) {
        if spellings.is_empty() || self.respelled.get().is_some() {
            return;
        }
        let mut respelled = spellings
            .iter()
            .filter_map(|(spelled, bound)| {
                Some((
                    path::Path::parse(&**spelled).ok()?,
                    path::Path::parse(&**bound).ok()?,
                ))
            })
            .collect::<Vec<_>>();
        respelled.sort();
        let _ = self.respelled.set(respelled.into_boxed_slice());
        self.forget_paths();
    }

    /// Whether another path names what `path` names through a re-exported
    /// module above it: whether [`Self::reexported`] finds one, found with
    /// no path built.
    #[cfg(feature = "rust-import")]
    fn is_reexported(&self, path: &path::Path) -> bool {
        let segments = path.segments();
        (1..=segments.len()).any(|length| {
            let module = &segments[..length];
            let start = self
                .reexported
                .partition_point(|(target, _)| target.segments() < module);
            self.reexported
                .get(start)
                .is_some_and(|(target, _)| target.segments() == module)
        })
    }

    /// Each other path that names what `path` names through a re-exported
    /// module above it, as `iced_renderer::wgpu::Engine` names
    /// `iced_wgpu::Engine`: the paths the facade would hold had it held a
    /// re-exported module's entries at each of its paths. Those `spelling`
    /// takes. A re-export rewrites the module it names, which lies before
    /// every hidden segment of the path when no module a re-export names
    /// has one, so a hidden path then leads to hidden paths alone, and a
    /// search for public ones passes none.
    fn reexported(&self, path: &path::Path, spelling: Spelling) -> Vec<path::Path> {
        let past = spelling == Spelling::Public
            && !self
                .reexported
                .iter()
                .any(|(target, _)| Spelling::Hidden.takes(target));
        if past && Spelling::Hidden.takes(path) {
            return Vec::new();
        }
        let mut found = Vec::new();
        let mut next = 0;
        let mut current = path.clone();
        loop {
            let segments = current.segments();
            for length in 1..=segments.len() {
                let module = &segments[..length];
                let start = self
                    .reexported
                    .partition_point(|(target, _)| target.segments() < module);
                for (target, alias) in self.reexported[start..]
                    .iter()
                    .take_while(|(target, _)| target.segments() == module)
                {
                    if let Some(other) = current.rebase(target, alias)
                        && !(past && Spelling::Hidden.takes(&other))
                    {
                        found.push(other);
                    }
                }
            }
            let Some(other) = found.get(next) else {
                found.retain(|path| spelling.takes(path));
                return found;
            };
            current = other.clone();
            next += 1;
        }
    }

    /// [`Self::canonical`] of a written path, or the path itself.
    pub fn canonical_str(&self, qualified: &str) -> ImmutableString {
        self.ask(
            || qualified.to_owned(),
            |registry, qualified| reads::digest(&registry.canonical_str(qualified)),
        );
        path::Path::parse(qualified)
            .ok()
            .and_then(|path| self.canonical(&path))
            .map_or_else(|| qualified.into(), |path| path.to_string().into())
    }

    fn item_slice(&self, path: &path::Path) -> Option<&[item::Definition]> {
        // A family merged across tables holds the items at its path
        // (`Self::merge_extensions`).
        #[cfg(feature = "rust-import")]
        if let Some(items) = self.merged.get(path) {
            return Some(items);
        }
        #[cfg(feature = "rust-import")]
        if self.superseded.contains(path) {
            return None;
        }
        let found = item_group(&self.items, path);
        #[cfg(feature = "rust-import")]
        let found = found.or_else(|| self.held(path)?.items(path));
        found
    }

    fn owner_for_path(&self, path: &path::Path) -> Option<&facade::Dependency> {
        // What another crate's impl for the owner type holds there is its
        // table's (D1209.3).
        #[cfg(feature = "rust-import")]
        if self.item_slice(path).is_none()
            && let Some([item, ..]) = self.extended(path)
        {
            return self.facade(item.path_ref().segments().first()?);
        }
        let exact_facade_entry = self.has_module(path)
            // A module below a re-exported one is the one below the module
            // it names.
            || self
                .through_reexports(path)
                .is_some_and(|through| self.has_module(&through))
            || self
                .type_by_path(path)
                .is_some_and(type_def::Definition::exact_arity)
            || self.item_slice(path).is_some()
            || self.type_alias(path).is_some()
            || self
                .canonical(path)
                .is_some_and(|canonical| self.item_slice(&canonical).is_some());
        #[cfg(feature = "rust-import")]
        let exact_facade_entry =
            exact_facade_entry || self.pending_family(&path.to_string()).is_some();
        if !exact_facade_entry {
            return None;
        }
        let root = path.segments().first()?;
        self.facades
            .binary_search_by(|facade| facade.root().cmp(root))
            .ok()
            .map(|index| &self.facades[index])
    }

    fn facade_fingerprint_path(&self, root: &path::Path) -> Option<&facade::Fingerprint> {
        self.facades
            .binary_search_by(|facade| facade.root().cmp(root.name()))
            .ok()
            .map(|index| self.facades[index].fingerprint())
    }

    /// The registered type with `identity`: an imported one's in the table
    /// that holds it (D1212.2), else the first in path order. An imported
    /// identity is looked up in the imported index; scanning every type
    /// for each incoming one was quadratic in a facade's types.
    fn type_with_identity(&self, identity: &type_def::Identity) -> Option<&type_def::Definition> {
        #[cfg(feature = "rust-import")]
        if let Some(imported) = identity.imported() {
            if let Some(home) = self
                .home(imported)
                .and_then(|home| self.imported_type(imported, home, None))
            {
                return Some(home.definition);
            }
            let first = self
                .imported
                .partition_point(|entry| entry.identity < *imported);
            let eager = self.imported[first..]
                .iter()
                .take_while(|entry| entry.identity == *imported)
                .map(|entry| self.imported_aliases[entry.aliases.start])
                .min()
                .map(|index| &self.types[index]);
            // The first in path order, among the held facades' too.
            return eager
                .into_iter()
                .chain(self.held.iter().filter_map(|(held, _)| {
                    let first = held.identity_types(imported).into_iter().min()?;
                    Some(held.type_at(first))
                }))
                .min_by(|left, right| left.path_ref().cmp(right.path_ref()));
        }
        self.types
            .iter()
            .find(|existing| existing.identity() == identity)
    }

    /// Index the imported types an install placed at `types` (the
    /// merge's places, `merge::merge`) and its facade at `facade`: each
    /// type already indexed keeps its run, at the indices the install
    /// moved it and its facade to, and the new facade's types make runs
    /// of their own, as [`Self::rebuild_imported_index`] would order them.
    /// Rebuilding the whole index sorted every imported type again at each
    /// of a thousand installs (#1755).
    #[cfg(feature = "rust-import")]
    fn index_installed(&mut self, types: &[usize], facade: usize) {
        let mut keyed = Vec::new();
        for (order, place) in types.iter().enumerate() {
            let index = place + order;
            let definition = &self.types[index];
            let Some(identity) = definition.identity().imported() else {
                continue;
            };
            let path = definition.path_ref();
            let root = path.segments().first();
            // A type below another facade's root joins that facade's runs,
            // which only a whole rebuild orders.
            if root.is_none_or(|root| self.facades[facade].root() != root.as_str()) {
                self.rebuild_imported_index();
                return;
            }
            let hidden = path
                .segments()
                .iter()
                .any(|segment| path::is_hidden(segment));
            keyed.push((*identity, hidden, index));
        }
        for alias in &mut self.imported_aliases {
            *alias = merge::moved(types, *alias);
        }
        for entry in &mut self.imported {
            if entry.facade >= facade {
                entry.facade += 1;
            }
        }
        keyed.sort_unstable();
        let mut runs = Vec::<ImportedIndex>::new();
        for (identity, _, index) in keyed {
            let alias = self.imported_aliases.len();
            self.imported_aliases.push(index);
            match runs.last_mut() {
                Some(last) if last.identity == identity => last.aliases.end = alias + 1,
                _ => runs.push(ImportedIndex {
                    identity,
                    facade,
                    aliases: alias..alias + 1,
                }),
            }
        }
        merge::merge(&mut self.imported, runs, |left, right| {
            (left.identity, left.facade).cmp(&(right.identity, right.facade))
        });
    }

    #[cfg(feature = "rust-import")]
    fn rebuild_imported_index(&mut self) {
        // One sort of every imported type's (identity, facade, type index)
        // gives one run per identity and facade, its aliases in type order.
        // Inserting each type in place shifted every later range: quadratic
        // in the types, and run at each facade's install.
        // A path through a crate's hidden segment goes after the type's
        // public ones, so a type's first alias, the one its signatures
        // name it by, is the path rustc gives it whichever macros some
        // program reached the crate through (#893).
        let mut keyed = self
            .types
            .iter()
            .enumerate()
            .filter_map(|(type_index, definition)| {
                let identity = definition.identity().imported()?;
                let path = definition.path_ref();
                let root = path.segments().first()?;
                let facade = self
                    .facades
                    .binary_search_by(|candidate| candidate.root().cmp(root))
                    .expect("imported types retain their owner root");
                let hidden = path
                    .segments()
                    .iter()
                    .any(|segment| path::is_hidden(segment));
                Some((identity, facade, hidden, type_index))
            })
            .collect::<Vec<_>>();
        keyed.sort_unstable();
        self.imported.clear();
        self.imported_aliases.clear();
        for (identity, facade, _, type_index) in keyed {
            let alias = self.imported_aliases.len();
            self.imported_aliases.push(type_index);
            match self.imported.last_mut() {
                Some(last) if last.identity == *identity && last.facade == facade => {
                    last.aliases.end = alias + 1;
                }
                _ => self.imported.push(ImportedIndex {
                    identity: *identity,
                    facade,
                    aliases: alias..alias + 1,
                }),
            }
        }
    }
}

/// `path` below the module each of `reexports` above it names
/// ([`Registry::canonical`]), or `None` when none is above it. The module a
/// re-export names lies below none (`facade::Plan` checks it), so each
/// step leaves fewer segments to rebase and the walk ends.
pub(crate) fn through_reexports(
    reexports: &[(path::Path, path::Path)],
    path: &path::Path,
) -> Option<path::Path> {
    let mut through: Option<path::Path> = None;
    loop {
        let current = through.as_ref().unwrap_or(path);
        let segments = current.segments();
        let found = (1..=segments.len()).rev().find_map(|length| {
            reexports
                .binary_search_by(|(alias, _)| alias.segments().cmp(&segments[..length]))
                .ok()
        });
        let Some(index) = found else {
            return through;
        };
        let (alias, module) = &reexports[index];
        through = current.rebase(alias, module);
    }
}

/// The run of `aliases`, sorted, whose alias is `path`.
fn named<'a>(
    aliases: &'a [(path::Path, path::Path)],
    path: &path::Path,
) -> &'a [(path::Path, path::Path)] {
    let start = aliases.partition_point(|(alias, _)| alias < path);
    let end = aliases.partition_point(|(alias, _)| alias <= path);
    &aliases[start..end]
}

/// `path` through the first of `aliases`, sorted, above it whose target
/// `admits` holds for. A prefix sorts before the paths below it, so the
/// first in order is at the shortest prefix: each prefix is looked up,
/// shortest first, and nothing else is read.
fn through_alias(
    aliases: &[(path::Path, path::Path)],
    path: &path::Path,
    admits: impl Fn(&path::Path) -> bool,
) -> Option<path::Path> {
    let segments = path.segments();
    (1..=segments.len()).find_map(|length| {
        let prefix = &segments[..length];
        let start = aliases.partition_point(|(alias, _)| alias.segments() < prefix);
        aliases[start..]
            .iter()
            .take_while(|(alias, _)| alias.segments() == prefix)
            .filter(|(_, target)| admits(target))
            .find_map(|(alias, target)| path.rebase(alias, target))
    })
}

/// The run of `sorted`, a table sorted by each entry's `path`, whose paths
/// are below `module`: a path's descendants sort together after it.
fn below<'a, T>(sorted: &'a [T], path: impl Fn(&T) -> &path::Path, module: &path::Path) -> &'a [T] {
    let start = sorted.partition_point(|entry| path(entry) <= module);
    let rest = &sorted[start..];
    let end = rest.partition_point(|entry| path(entry).segments().starts_with(module.segments()));
    &rest[..end]
}

fn item_group<'a>(
    items: &'a [item::Definition],
    path: &path::Path,
) -> Option<&'a [item::Definition]> {
    let start = items.partition_point(|item| item.path_ref() < path);
    let end = items.partition_point(|item| item.path_ref() <= path);
    (start != end).then(|| facade::named(&items[start..end]))
}

/// Which spellings of a path a search for them takes, by whether one has a
/// crate's hidden segment.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Spelling {
    /// Those with none.
    Public,
    /// Those with one.
    Hidden,
    /// All of them.
    Every,
}

impl Spelling {
    /// Whether this takes `path`.
    fn takes(self, path: &path::Path) -> bool {
        let hidden = || {
            path.segments()
                .iter()
                .any(|segment| path::is_hidden(segment))
        };
        match self {
            Self::Public => !hidden(),
            Self::Hidden => hidden(),
            Self::Every => true,
        }
    }
}

/// `paths` in the order a type's paths take: a crate's hidden segment
/// after its public paths, then path order. Whether a path is hidden is
/// read once for each.
#[cfg(feature = "rust-import")]
fn ranked(paths: Vec<path::Path>) -> Vec<path::Path> {
    let mut ranked = paths
        .into_iter()
        .map(|path| (Spelling::Hidden.takes(&path), path))
        .collect::<Vec<_>>();
    ranked.sort();
    ranked.into_iter().map(|(_, path)| path).collect()
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "rust-import")]
    use super::facade;
    use super::{type_def, Error, Registry};

    /// What the registry's digest writes of `value` (`Registry::declare`).
    #[cfg(feature = "rust-import")]
    fn declared(value: &impl std::hash::Hash) -> [u8; 32] {
        use sha2::Digest as _;
        let mut digest = sha2::Sha256::new();
        value.hash(&mut super::Hashing(&mut digest));
        digest.finalize().into()
    }

    /// A signature that names a facade has the registry's digest read the
    /// facade as its proof's digest, never its contract written out: a
    /// proof with the contract and one carried by its digest alone write
    /// the same (#2698).
    #[cfg(feature = "rust-import")]
    #[test]
    fn the_registry_digest_reads_a_facade_by_its_proof_s_digest_not_its_contract() {
        let abi = facade::Abi::new(1).unwrap();
        let mut builder = facade::Builder::new("contract", abi).unwrap();
        builder.module("widget").unwrap();
        let definition = builder.finish().unwrap();
        let full = definition.fingerprint();
        let carried = facade::Fingerprint::carried(
            &super::path::Path::parse("contract").unwrap(),
            abi,
            *full.content(),
        );
        assert_ne!(format!("{full:?}"), format!("{carried:?}"));
        assert_eq!(declared(full), declared(&carried));
    }

    #[test]
    fn registration_accepts_qualified_type_paths() {
        let mut registry = Registry::new();
        registry
            .register_type::<Column>("iced::widget::Column")
            .unwrap();

        assert_eq!(
            registry
                .type_("iced::widget::Column")
                .and_then(type_def::Definition::native_identity),
            Some(std::any::TypeId::of::<Column>())
        );
    }

    /// A crate's re-export of a std item by its definition, whose module is
    /// private, names the item's public path, as rustc writes it; one by a
    /// public path stays that path.
    #[test]
    fn a_std_reexport_by_its_definition_names_its_public_path() {
        let mut builder =
            super::facade::Builder::new("tasks", super::facade::Abi::new(1).unwrap()).unwrap();
        builder.module("task").unwrap();
        builder
            .std_alias("task::Context", "std::task::wake::Context")
            .unwrap();
        builder
            .std_alias("task::Duration", "std::time::Duration")
            .unwrap();
        let mut registry = Registry::new();
        registry.install(builder.finish().unwrap()).unwrap();
        assert_eq!(
            registry.std_alias("tasks::task::Context").as_deref(),
            Some("std::task::Context")
        );
        assert_eq!(
            registry.std_alias("tasks::task::Duration").as_deref(),
            Some("std::time::Duration")
        );
    }

    #[test]
    fn registration_rejects_invalid_type_paths() {
        let mut registry = Registry::new();

        assert!(matches!(
            registry.register_type::<Column>("iced::::Column"),
            Err(Error::InvalidTypePath(path)) if path == "iced::::Column"
        ));
    }

    #[cfg(feature = "rust-import")]
    #[test]
    fn registry_clone_matches_independent_exact_and_one_short_oracle() {
        fn path_bytes(path: &str) -> usize {
            std::mem::size_of::<super::path::Path>()
                + path.split("::").count() * std::mem::size_of::<crate::ImmutableString>()
                + path.split("::").map(str::len).sum::<usize>()
        }

        let mut builder = facade::Builder::new("oracle", facade::Abi::new(1).unwrap()).unwrap();
        builder.module("nested").unwrap();
        let definition = builder.finish().unwrap();
        let mut registry = Registry::new();
        registry.install(definition).unwrap();

        let fingerprint_bytes = std::mem::size_of::<facade::Fingerprint>()
            + facade::Fingerprint::COLLECTION_OVERHEAD
            + "oracle".len()
            + std::mem::size_of::<crate::ImmutableString>()
            + "oracle::nested".len();
        let dependency_bytes =
            std::mem::size_of::<facade::Dependency>() + "oracle".len() + fingerprint_bytes
                - std::mem::size_of::<facade::Fingerprint>();
        let oracle_items = 1 + 2 + 1;
        let oracle_bytes = std::mem::size_of::<Registry>()
            + path_bytes("oracle")
            + path_bytes("oracle::nested")
            + dependency_bytes;

        let mut exact = super::TestImportAllocation::new(oracle_items, oracle_bytes);
        registry.clone_for_import(&mut exact).unwrap();
        assert_eq!(exact.usage(), (oracle_items, oracle_bytes));

        let mut item_short = super::TestImportAllocation::new(oracle_items - 1, usize::MAX);
        assert!(registry.clone_for_import(&mut item_short).is_err());
        assert_eq!(item_short.usage(), (0, 0));

        let mut byte_short = super::TestImportAllocation::new(usize::MAX, oracle_bytes - 1);
        assert!(registry.clone_for_import(&mut byte_short).is_err());
        assert_eq!(byte_short.usage(), (0, 0));
    }

    /// What the crate traits' headers answer is remembered while the
    /// registry is unchanged, each query still noted for a recording, and
    /// read again once a facade joins.
    #[cfg(feature = "rust-import")]
    #[test]
    fn what_the_trait_headers_answer_is_remembered_until_a_facade_joins() {
        let facade = |root: &str, identity: [u8; 32]| {
            // An imported facade keeps its trait headers.
            let mut allocation = super::TestImportAllocation::default();
            let abi = facade::Abi::new(1).unwrap();
            let mut builder = facade::Builder::new_imported(root, abi, &mut allocation).unwrap();
            builder
                .trait_header(
                    "Shape",
                    identity,
                    Box::default(),
                    Box::default(),
                    None,
                    None,
                    Box::from(["Output".into()]),
                    Box::default(),
                )
                .unwrap()
                .trait_methods(Some(&["area".into()]));
            let (definition, _) = builder
                .finish_imported(Box::default(), &mut allocation)
                .unwrap();
            definition
        };
        let (shape, other) = ([7; 32], [9; 32]);
        let asked = |registry: &Registry| {
            (
                registry.trait_name(&shape).map(|name| name.to_string()),
                registry
                    .trait_paths(&shape)
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>(),
                registry.traits_declaring("Output"),
                registry.traits_with_method("area"),
            )
        };
        let mut registry = Registry::new();
        registry.install(facade("shapes", shape)).unwrap();
        let first = (
            Some("shapes::Shape".to_owned()),
            vec!["shapes::Shape".to_owned()],
            vec![shape],
            vec![shape],
        );
        assert_eq!(asked(&registry), first);
        let remembered = |registry: &Registry| {
            let held = |answers: usize| assert_eq!(answers, 1);
            held(registry.traits.names.len());
            held(registry.traits.paths.len());
            held(registry.traits.declaring.len());
            held(registry.traits.with_method.len());
        };
        remembered(&registry);
        // A remembered answer is a recording's query as a found one is.
        let (again, reads) = Registry::recording(|| asked(&registry));
        assert_eq!(again, first);
        assert_eq!(format!("{reads:?}"), "Reads(4, 0 nested)");
        remembered(&registry);

        let mut earlier = Registry::new();
        earlier.install(facade("shapes", shape)).unwrap();
        registry.install(facade("alpha", shape)).unwrap();
        registry.install(facade("other", other)).unwrap();
        assert_eq!(registry.traits.names.len(), 0);
        assert_eq!(
            asked(&registry),
            (
                Some("alpha::Shape".to_owned()),
                vec!["alpha::Shape".to_owned(), "shapes::Shape".to_owned()],
                vec![shape, other],
                vec![shape, other],
            )
        );
        assert_eq!(asked(&earlier), first);
        assert!(!earlier.answers_same(&registry, &reads));
    }

    /// A function the runner binds at its crate's hidden path is found
    /// through every other path a program names its module by, and the
    /// path's own entries stay its own (D1123.1).
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_module_named_by_another_path_finds_the_items_bound_at_its_own() {
        let function = |path: &str| {
            super::item::Definition::function(path, super::signature::Builder::new().finish())
                .unwrap()
        };
        let abi = facade::Abi::new(1).unwrap();
        let mut hidden = facade::Builder::new("__rawr_source_widgets", abi).unwrap();
        hidden.module("container").unwrap();
        hidden.item(function("container::rounded_box")).unwrap();
        let mut outer = facade::Builder::new("outer", abi).unwrap();
        outer.module("widget").unwrap();
        outer.module("widget::container").unwrap();
        outer.item(function("widget::container")).unwrap();
        let mut registry = Registry::new();
        registry.install(hidden.finish().unwrap()).unwrap();
        registry.install(outer.finish().unwrap()).unwrap();
        assert!(registry
            .overloads("outer::widget::container::rounded_box")
            .is_none());

        registry.respell(&[(
            "outer::widget::container".into(),
            "__rawr_source_widgets::container".into(),
        )]);
        let found = registry
            .overloads("outer::widget::container::rounded_box")
            .unwrap();
        assert_eq!(
            found[0].path(),
            "__rawr_source_widgets::container::rounded_box"
        );
        assert!(matches!(
            registry.entry("outer::widget::container::rounded_box"),
            Some(super::Entry::Item(_))
        ));
        assert!(matches!(
            registry.entry("outer::widget::container"),
            Some(super::Entry::ModuleItem(_))
        ));
        assert!(registry.overloads("outer::widget::rounded_box").is_none());
    }

    /// A type named below another facade's module that names its own is
    /// owned by the facade that declares it, whose runtime attests it, as
    /// `iced_widget::core::Layout` is iced_core's `Layout`.
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_type_named_through_another_facades_module_is_its_own_facades() {
        let abi = facade::Abi::new(1).unwrap();
        let mut allocation = super::TestImportAllocation::default();
        let mut own = facade::Builder::new("core", abi).unwrap();
        own.imported_type(
            "Layout",
            type_def::import::Identity::new([0x52; 32]),
            &[],
            Box::default(),
            Box::default(),
            type_def::Shape::Opaque.into(),
            &mut allocation,
        )
        .unwrap();
        let mut outer = facade::Builder::new("widget", abi).unwrap();
        outer.module("core").unwrap();
        let mut registry = Registry::new();
        registry.install(own.finish().unwrap()).unwrap();
        registry.install(outer.finish().unwrap()).unwrap();
        registry.respell(&[("widget::core".into(), "core".into())]);

        let definition = registry.type_("widget::core::Layout").unwrap();
        assert_eq!(definition.path(), "core::Layout");
        let owner = registry.type_owner("widget::core::Layout").unwrap();
        assert_eq!(owner.root(), "core");
    }

    /// A macro's `$crate::name!`, a path through its crate's hidden
    /// segment, names the macro the facade holds at its public path when
    /// the macro's `$crate` reads as that segment, and no other (#2173).
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_crate_macro_resolves_through_its_hidden_segment() {
        const OWN: &str = "tasks::__rawr_crate_tasks_00000000000000ab";
        const OTHER: &str = "tasks::__rawr_crate_other_00000000000000cd";
        let mut builder = facade::Builder::new("tasks", facade::Abi::new(1).unwrap()).unwrap();
        builder
            .item(
                super::item::Definition::macro_rules(
                    "select",
                    "macro_rules! select { () => { () }; }",
                    OWN,
                )
                .unwrap(),
            )
            .unwrap();
        let mut registry = Registry::new();
        registry.install(builder.finish().unwrap()).unwrap();

        let found = registry.overloads(&format!("{OWN}::select")).unwrap();
        assert!(found.iter().all(|item| item.kind().is_macro()));
        assert!(registry.overloads(&format!("{OTHER}::select")).is_none());
    }

    /// A module re-export declares the modules above it that no item of
    /// the table is below, as nom's own `lib::std::prelude` above `pub use
    /// std::prelude as v1;`, and one below a type is reached through the
    /// type (#2904).
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_module_reexport_declares_the_modules_above_it() {
        let mut builder = facade::Builder::new("parts", facade::Abi::new(1).unwrap()).unwrap();
        let mut allocation = super::TestImportAllocation::default();
        builder
            .imported_type(
                "Slot",
                type_def::import::Identity::new([0x52; 32]),
                &[],
                Box::default(),
                Box::default(),
                type_def::Shape::Opaque.into(),
                &mut allocation,
            )
            .unwrap();
        builder
            .imported_reexport(
                "lib::std::prelude::v1",
                "::natives::lib::std::prelude::v1",
                &mut allocation,
            )
            .unwrap()
            .imported_reexport("Slot::inner", "::natives::inner", &mut allocation)
            .unwrap();
        let definition = builder.finish().unwrap();
        let modules = definition
            .modules()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        assert!(
            modules.contains(&"parts::lib::std::prelude".to_owned()),
            "{modules:?}"
        );
        assert!(
            !modules
                .iter()
                .any(|module| module.starts_with("parts::Slot")),
            "{modules:?}"
        );
    }

    /// A table's `pub use` of another table's enum variant, as hyozu's
    /// `pub use crate::core::font::Weight::Black;` of iced_core's unit
    /// variant, is a re-export the other table answers for, beside its
    /// own enum's (`pub use Position::Above;`); a variant of an enum the
    /// table itself doesn't declare stays an error (D1207.2).
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_variant_of_another_tables_enum_is_a_reexport() {
        let mut builder = facade::Builder::new("hyozu", facade::Abi::new(1).unwrap()).unwrap();
        let mut allocation = super::TestImportAllocation::default();
        builder.imported_module("bar", &mut allocation).unwrap();
        builder
            .imported_type(
                "bar::Position",
                type_def::import::Identity::new([0x51; 32]),
                &[],
                Box::default(),
                Box::default(),
                type_def::Shape::Opaque.into(),
                &mut allocation,
            )
            .unwrap();
        builder
            .variant_alias("bar::Above", "bar::Position::Above")
            .unwrap()
            .variant_alias("bar::Black", "::iced_core::font::Weight::Black")
            .unwrap();
        assert!(builder.finish().is_ok());

        let mut unknown = facade::Builder::new("hyozu", facade::Abi::new(1).unwrap()).unwrap();
        unknown.imported_module("bar", &mut allocation).unwrap();
        unknown
            .variant_alias("bar::Black", "bar::Weight::Black")
            .unwrap();
        assert!(matches!(
            unknown.finish(),
            Err(Error::DuplicateFacadeEntry { .. })
        ));
    }

    /// A facade installed among others keeps each imported type's paths
    /// in the runs a whole rebuild of the index gives them, and each type
    /// at its place among the others' (#1755).
    #[cfg(feature = "rust-import")]
    #[test]
    fn an_install_indexes_its_types_as_a_whole_rebuild_does() {
        const HIDDEN: &str = "__rawr_crate_things_00000000000000ab";
        let shared = type_def::import::Identity::new([0x41; 32]);
        let own = type_def::import::Identity::new([0x42; 32]);
        let mut registry = Registry::new();
        for root in ["middle", "alpha", "omega"] {
            let mut builder = facade::Builder::new(root, facade::Abi::new(1).unwrap()).unwrap();
            let mut allocation = super::TestImportAllocation::default();
            builder.imported_module(HIDDEN, &mut allocation).unwrap();
            for (path, identity) in [("Thing", shared), (HIDDEN, shared), ("Other", own)] {
                let path = if path == HIDDEN {
                    format!("{path}::Thing")
                } else {
                    path.to_owned()
                };
                builder
                    .imported_type(
                        &path,
                        identity,
                        &[],
                        Box::default(),
                        Box::default(),
                        type_def::Shape::Opaque.into(),
                        &mut allocation,
                    )
                    .unwrap();
            }
            registry.install(builder.finish().unwrap()).unwrap();
        }
        let lookups = |registry: &Registry| {
            registry
                .imported
                .iter()
                .map(|entry| {
                    let paths = registry.imported_aliases[entry.aliases.clone()]
                        .iter()
                        .map(|alias| registry.types[*alias].path_ref().to_string())
                        .collect::<Vec<_>>();
                    (
                        entry.identity,
                        registry.facades[entry.facade].root().to_owned(),
                        paths,
                    )
                })
                .collect::<Vec<_>>()
        };
        let installed = lookups(&registry);
        let mut rebuilt = registry.clone();
        rebuilt.rebuild_imported_index();
        assert_eq!(installed, lookups(&rebuilt));
        assert_eq!(installed.len(), 6, "{installed:?}");
        let paths = registry
            .types
            .iter()
            .map(|definition| definition.path_ref().to_string())
            .collect::<Vec<_>>();
        let mut sorted = paths.clone();
        sorted.sort();
        assert_eq!(paths, sorted);
    }

    /// A chain of module re-exports, as `pub mod widget { pub use
    /// crate::core; }` and `pub use widget as zeta;` give, holds its item
    /// once, at the path its module is kept at, and a deep path through
    /// either re-export resolves to it segment by segment (D1206).
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_deep_path_through_module_reexports_resolves_to_the_item_held_once() {
        let mut builder = facade::Builder::new("chain", facade::Abi::new(1).unwrap()).unwrap();
        let mut allocation = super::TestImportAllocation::default();
        for module in ["core", "core::deep", "widget"] {
            builder.imported_module(module, &mut allocation).unwrap();
        }
        builder
            .item(
                super::item::Definition::function(
                    "core::deep::make",
                    super::signature::Builder::new().finish(),
                )
                .unwrap(),
            )
            .unwrap();
        builder
            .imported_reexport("widget::core", "core", &mut allocation)
            .unwrap()
            .imported_reexport("zeta", "widget", &mut allocation)
            .unwrap()
            .imported_reexport("__rawr_crate_chain_00000000000000ab", "", &mut allocation)
            .unwrap();
        let mut registry = Registry::new();
        registry.install(builder.finish().unwrap()).unwrap();
        assert_eq!(registry.items.len(), 1);
        for path in [
            "chain::core::deep::make",
            "chain::widget::core::deep::make",
            "chain::zeta::core::deep::make",
            "chain::__rawr_crate_chain_00000000000000ab::zeta::core::deep::make",
        ] {
            let found = registry.overloads(path).unwrap();
            assert_eq!(found[0].path(), "chain::core::deep::make", "{path}");
        }
        assert!(registry.overloads("chain::zeta::deep::make").is_none());
    }

    /// A type's paths through module re-exports are read public first, by
    /// a search that passes no hidden path, and the hidden ones after them,
    /// as one list ranks them all: a crate's root re-exported under another
    /// crate's hidden segment, and a module of it under a public name.
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_types_public_spellings_are_read_before_its_hidden_ones() {
        let identity = type_def::import::Identity::new([0x55; 32]);
        let abi = || facade::Abi::new(1).unwrap();
        let mut allocation = super::TestImportAllocation::default();
        let mut chain = facade::Builder::new("chain", abi()).unwrap();
        for module in ["core", "widget"] {
            chain.imported_module(module, &mut allocation).unwrap();
        }
        chain
            .imported_type(
                "core::Thing",
                identity,
                &[],
                Box::default(),
                Box::default(),
                type_def::Shape::Opaque.into(),
                &mut allocation,
            )
            .unwrap();
        chain
            .imported_reexport("widget::core", "core", &mut allocation)
            .unwrap();
        let mut app = facade::Builder::new("app", abi()).unwrap();
        app.imported_reexport(
            "__rawr_crate_chain_00000000000000ab",
            "::chain",
            &mut allocation,
        )
        .unwrap()
        .imported_reexport("kit", "::chain::widget", &mut allocation)
        .unwrap();
        let mut registry = Registry::new();
        registry.install(chain.finish().unwrap()).unwrap();
        registry.install(app.finish().unwrap()).unwrap();
        let read = |reach| {
            registry
                .imported_type_paths_anywhere(&identity, reach)
                .collect::<Vec<_>>()
        };
        let public = [
            "app::kit::core::Thing",
            "chain::core::Thing",
            "chain::widget::core::Thing",
        ];
        assert_eq!(read(super::Reach::Public), public);
        assert_eq!(
            read(super::Reach::Every),
            [
                &public[..],
                &[
                    "app::__rawr_crate_chain_00000000000000ab::core::Thing",
                    "app::__rawr_crate_chain_00000000000000ab::widget::core::Thing",
                ],
            ]
            .concat()
        );
    }

    /// A facade installed after a read of an imported type's paths in
    /// every facade adds its own, and a hidden path ranks after the
    /// public ones of its facade.
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_types_paths_anywhere_are_read_again_after_an_install() {
        let identity = type_def::import::Identity::new([0x53; 32]);
        let facade = |root: &str, paths: &[&str]| {
            let mut builder = facade::Builder::new(root, facade::Abi::new(1).unwrap()).unwrap();
            let mut allocation = super::TestImportAllocation::default();
            for path in paths {
                if let Some((module, _)) = path.rsplit_once("::") {
                    builder.module(module).unwrap();
                }
                builder
                    .imported_type(
                        path,
                        identity,
                        &[],
                        Box::default(),
                        Box::default(),
                        type_def::Shape::Opaque.into(),
                        &mut allocation,
                    )
                    .unwrap();
            }
            builder.finish().unwrap()
        };
        let anywhere = |registry: &Registry| {
            registry
                .imported_type_paths_anywhere(&identity, super::Reach::Every)
                .collect::<Vec<_>>()
        };
        let mut registry = Registry::new();
        registry
            .install(facade(
                "shapes",
                &["__rawr_crate_shapes_0123456789abcdef::Size", "Size"],
            ))
            .unwrap();
        assert_eq!(
            anywhere(&registry),
            [
                "shapes::Size",
                "shapes::__rawr_crate_shapes_0123456789abcdef::Size",
            ]
        );
        registry.install(facade("layout", &["Size"])).unwrap();
        assert_eq!(
            anywhere(&registry),
            [
                "layout::Size",
                "shapes::Size",
                "shapes::__rawr_crate_shapes_0123456789abcdef::Size",
            ]
        );
    }

    /// A type a crate defines in a private module and re-exports at its
    /// root has its associated items bound below the defining path alone
    /// (D1158.1). An inherent const and function named through the root's
    /// path are found there, by the owner type's identity, and a trait
    /// impl's member is not (#2698).
    #[cfg(feature = "rust-import")]
    #[test]
    fn an_associated_item_named_through_a_types_reexport_is_found_at_its_owner() {
        let identity = type_def::import::Identity::new([0x51; 32]);
        let mut builder = facade::Builder::new("shapes", facade::Abi::new(1).unwrap()).unwrap();
        let mut allocation = super::TestImportAllocation::default();
        builder.module("size").unwrap();
        for path in ["size::Size", "Size"] {
            builder
                .imported_type(
                    path,
                    identity,
                    &[],
                    Box::default(),
                    Box::default(),
                    type_def::Shape::Opaque.into(),
                    &mut allocation,
                )
                .unwrap();
        }
        let float = super::type_ref::Type::unit();
        builder
            .item(super::item::Definition::associated_value("size::Size::ZERO", float).unwrap())
            .unwrap();
        builder
            .item(
                super::item::Definition::associated_function(
                    "size::Size::new",
                    super::signature::Builder::new().finish(),
                )
                .unwrap(),
            )
            .unwrap();
        builder
            .item(
                super::item::Definition::associated_function(
                    "size::Size::default",
                    super::signature::Builder::new().finish(),
                )
                .unwrap()
                .implementing(Some([0x52; 32])),
            )
            .unwrap();
        let mut registry = Registry::new();
        registry.install(builder.finish().unwrap()).unwrap();

        for name in ["ZERO", "new"] {
            let found = registry
                .overloads(&format!("shapes::Size::{name}"))
                .unwrap();
            assert_eq!(found[0].path(), format!("shapes::size::Size::{name}"));
            assert!(matches!(
                registry.entry(&format!("shapes::Size::{name}")),
                Some(super::Entry::Item(_))
            ));
        }
        // A trait impl's member is found by its trait, never by its type.
        for name in ["ONE", "default"] {
            assert!(registry
                .overloads(&format!("shapes::Size::{name}"))
                .is_none());
            assert!(registry.entry(&format!("shapes::Size::{name}")).is_none());
        }
    }

    /// A type's own method shadows a trait impl's member of the same name,
    /// as iced's builder `Application::theme(self, f)` does `Program::
    /// theme(&self)` of `impl<P: Program> Program for Application<P>`:
    /// the two are no overloads of each other, a lookup of the type's path
    /// finds the type's own alone, and the trait's member stays among the
    /// type's members, where a binding of the trait's impl reads it.
    #[cfg(feature = "rust-import")]
    #[test]
    fn a_types_own_method_shadows_a_trait_members_of_its_name() {
        let method = |mode, theme: bool| {
            let mut signature = super::signature::Builder::new();
            if theme {
                signature.parameter(super::type_ref::Type::unit());
            }
            super::item::Definition::method("Application::theme", mode, signature.finish()).unwrap()
        };
        let program = [0x71; 32];
        let typed = |root: &str| {
            let mut builder = facade::Builder::new(root, facade::Abi::new(1).unwrap()).unwrap();
            builder
                .imported_type(
                    "Application",
                    type_def::import::Identity::new([0x72; 32]),
                    &[],
                    Box::default(),
                    Box::default(),
                    type_def::Shape::Opaque.into(),
                    &mut super::TestImportAllocation::default(),
                )
                .unwrap();
            builder
        };
        let mut builder = typed("app");
        builder
            .item(method(crate::receiver::Mode::Shared, false).implementing(Some(program)))
            .unwrap();
        // Another trait's member of the name, which the type's own shadows
        // as well, so the two contend with nothing.
        builder
            .item(method(crate::receiver::Mode::Shared, false).implementing(Some([0x73; 32])))
            .unwrap();
        builder
            .item(method(crate::receiver::Mode::Owned, true))
            .unwrap();
        let mut registry = Registry::new();
        registry.install(builder.finish().unwrap()).unwrap();

        let found = registry.overloads("app::Application::theme").unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].receiver(), Some(crate::receiver::Mode::Owned));
        assert!(found[0].trait_of().is_none());
        let members = registry
            .members("app::Application")
            .filter(|member| member.trait_of() == Some(&program))
            .collect::<Vec<_>>();
        assert_eq!(members.len(), 1);
        assert_eq!(registry.members("app::Application").count(), 3);
        assert_eq!(members[0].receiver(), Some(crate::receiver::Mode::Shared));

        // With no method of its own of that name, the trait's member is
        // what the type's path finds.
        let mut builder = typed("lone");
        builder
            .item(
                super::item::Definition::method(
                    "Application::theme",
                    crate::receiver::Mode::Shared,
                    super::signature::Builder::new().finish(),
                )
                .unwrap()
                .implementing(Some(program)),
            )
            .unwrap();
        registry.install(builder.finish().unwrap()).unwrap();
        let found = registry.overloads("lone::Application::theme").unwrap();
        assert_eq!(found[0].trait_of(), Some(&program));
    }

    /// A trait impl another crate writes for a type is held in that
    /// crate's table under its own segment: the type's path finds its
    /// members, its items and its family beside the type's own, each
    /// member keeping the path of its table (D1209.3). An impl that names
    /// the type only as an argument gives it no member, and an operator
    /// finds its items by the type's Argument keys (D1210.2).
    #[test]
    fn another_tables_impl_of_a_type_is_found_at_the_types_paths() {
        let slot = [0x81; 32];
        let input = |path: &str, item: u8, input: super::type_ref::Type| {
            let mut signature = super::signature::Builder::new();
            signature.parameter(input);
            super::item::Definition::associated_function(path, signature.finish())
                .unwrap()
                .imported(rawr_identity::Selector::AssociatedFunction {
                    item: rawr_identity::Definition::authenticated([item; 32]),
                })
        };
        let from = |path: &str, item: u8| input(path, item, super::type_ref::Type::unit());
        let make = |path: &str, item: u8, builtin| {
            input(path, item, super::type_ref::Type::builtin(builtin))
        };
        let mut allocation = super::TestImportAllocation::default();
        let mut parts =
            facade::Builder::new_imported("parts", facade::Abi::new(1).unwrap(), &mut allocation)
                .unwrap();
        parts
            .imported_type(
                "Slot",
                type_def::import::Identity::new(slot),
                &[],
                Box::default(),
                Box::default(),
                type_def::Shape::Opaque.into(),
                &mut allocation,
            )
            .unwrap();
        parts.imported_item(from("Slot::from", 1)).unwrap();
        parts.imported_item(from("Slot::from", 2)).unwrap();
        parts
            .imported_item(make("Slot::make", 5, super::type_ref::Builtin::I64))
            .unwrap();
        let (parts, families) = parts
            .finish_imported(Box::default(), &mut allocation)
            .unwrap();
        let mut registry = Registry::new();
        registry.install(parts).unwrap();
        registry.link_imported([], families).unwrap();

        let mut natives =
            facade::Builder::new_imported("natives", facade::Abi::new(1).unwrap(), &mut allocation)
                .unwrap();
        natives
            .extension("__rawr_impl_ab", slot, rawr_identity::Role::SelfType)
            .unwrap();
        natives
            .extension("__rawr_impl_cd", slot, rawr_identity::Role::Argument)
            .unwrap();
        natives
            .imported_item(from("__rawr_impl_cd::eq", 7))
            .unwrap();
        natives
            .imported_item(from("__rawr_impl_cd::label", 8))
            .unwrap();
        natives
            .imported_item(from("__rawr_impl_ab::from", 3))
            .unwrap();
        natives
            .imported_item(from("__rawr_impl_ab::label", 4))
            .unwrap();
        natives
            .imported_item(make(
                "__rawr_impl_ab::make",
                6,
                super::type_ref::Builtin::Bool,
            ))
            .unwrap();
        let (natives, families) = natives
            .finish_imported(Box::default(), &mut allocation)
            .unwrap();
        registry.install(natives).unwrap();
        registry.link_imported([], families).unwrap();

        let family = registry.pending_family("parts::Slot::from").unwrap();
        assert_eq!(family.len(), 3);
        assert_eq!(
            family.methods()[2].path().to_string(),
            "natives::__rawr_impl_ab::from"
        );
        let label = registry.item("parts::Slot::label").unwrap();
        assert_eq!(label.path().to_string(), "natives::__rawr_impl_ab::label");
        assert_eq!(registry.overloads("parts::Slot::label").unwrap().len(), 1);
        // Members whose inputs differ stay ordinary overloads together.
        assert!(registry.pending_family("parts::Slot::make").is_none());
        assert_eq!(registry.overloads("parts::Slot::make").unwrap().len(), 2);
        assert_eq!(registry.members("parts::Slot").count(), 4);
        assert!(registry.item("parts::Slot::eq").is_none());
        // An operator reads it by the type's Argument keys.
        assert_eq!(
            registry.argument_path("parts::Slot::eq").as_deref(),
            Some("natives::__rawr_impl_cd::eq")
        );
        assert!(registry.argument_path("parts::Slot::from").is_none());
    }

    /// A table that writes an impl of another table's type merges it
    /// beside the type's own members whichever table installs first: a
    /// link merges them once both are in (D1212.2).
    #[test]
    fn tables_link_their_impls_in_any_install_order() {
        let slot = [0x82; 32];
        let from = |path: &str, item: u8| {
            let mut signature = super::signature::Builder::new();
            signature.parameter(super::type_ref::Type::unit());
            super::item::Definition::associated_function(path, signature.finish())
                .unwrap()
                .imported(rawr_identity::Selector::AssociatedFunction {
                    item: rawr_identity::Definition::authenticated([item; 32]),
                })
        };
        let mut allocation = super::TestImportAllocation::default();
        let mut natives =
            facade::Builder::new_imported("natives", facade::Abi::new(1).unwrap(), &mut allocation)
                .unwrap();
        natives
            .extension("__rawr_impl_ab", slot, rawr_identity::Role::SelfType)
            .unwrap();
        natives
            .imported_item(from("__rawr_impl_ab::from", 3))
            .unwrap();
        natives
            .imported_item(from("__rawr_impl_ab::label", 4))
            .unwrap();
        let (natives, mut families) = natives
            .finish_imported(Box::default(), &mut allocation)
            .unwrap();
        let mut parts =
            facade::Builder::new_imported("parts", facade::Abi::new(1).unwrap(), &mut allocation)
                .unwrap();
        parts
            .imported_type(
                "Slot",
                type_def::import::Identity::new(slot),
                &[],
                Box::default(),
                Box::default(),
                type_def::Shape::Opaque.into(),
                &mut allocation,
            )
            .unwrap();
        parts.imported_item(from("Slot::from", 1)).unwrap();
        parts.imported_item(from("Slot::from", 2)).unwrap();
        parts.imported_item(from("Slot::label", 5)).unwrap();
        let (parts, pending) = parts
            .finish_imported(Box::default(), &mut allocation)
            .unwrap();
        families.extend(pending);
        let mut registry = Registry::new();
        registry.install(natives).unwrap();
        registry.install(parts).unwrap();
        registry
            .link_imported(
                [(type_def::import::Identity::new(slot), "parts".into())],
                families,
            )
            .unwrap();

        let family = registry.pending_family("parts::Slot::from").unwrap();
        assert_eq!(family.len(), 3);
        let family = registry.pending_family("parts::Slot::label").unwrap();
        assert_eq!(family.len(), 2);
    }

    /// A table's items name a type another table holds by its identity,
    /// which binds to the one table that holds it, never to a table that
    /// holds a copy of it at a path into that crate (D1212.2). A link
    /// refuses a type no table holds, a home that holds no type of it,
    /// and a use with other parameters than its home declares.
    #[test]
    fn an_imported_identity_binds_to_its_home_table() {
        let theme = type_def::import::Identity::new([0x83; 32]);
        let mut allocation = super::TestImportAllocation::default();
        let table =
            |root: &str, parameters: &[&str], allocation: &mut super::TestImportAllocation| {
                let mut builder =
                    facade::Builder::new_imported(root, facade::Abi::new(1).unwrap(), allocation)
                        .unwrap();
                builder
                    .imported_type(
                        "Theme",
                        theme,
                        &[],
                        parameters.iter().map(|&name| name.into()).collect(),
                        parameters.iter().map(|_| None).collect(),
                        type_def::Shape::Opaque.into(),
                        allocation,
                    )
                    .unwrap();
                builder
                    .finish_imported(Box::default(), allocation)
                    .unwrap()
                    .0
            };
        let user = |allocation: &mut super::TestImportAllocation| {
            let mut builder =
                facade::Builder::new_imported("user", facade::Abi::new(1).unwrap(), allocation)
                    .unwrap();
            let mut signature = super::signature::Builder::new();
            signature.parameter(super::type_ref::Type::imported(theme, []));
            builder
                .imported_item(
                    super::item::Definition::function("styled", signature.finish())
                        .unwrap()
                        .imported(rawr_identity::Selector::Function {
                            item: rawr_identity::Definition::authenticated([0x84; 32]),
                        }),
                )
                .unwrap();
            builder
                .finish_imported(Box::from([(theme, 0)]), allocation)
                .unwrap()
                .0
        };
        // The home declares `parameters`, which the user names none of.
        let installed = |parameters: &[&str], allocation: &mut super::TestImportAllocation| {
            let mut registry = Registry::new();
            registry
                .install(table("copy", parameters, allocation))
                .unwrap();
            registry
                .install(table("ui", parameters, allocation))
                .unwrap();
            registry.install(user(allocation)).unwrap();
            registry
        };

        let mut registry = installed(&[], &mut allocation);
        registry
            .link_imported([(theme, "ui".into())], Vec::new())
            .unwrap();
        let user_table = registry.facade("user").unwrap().clone();
        let held = registry
            .imported_type_held(&theme, Some(&user_table), None)
            .unwrap();
        assert_eq!(held.definition().path(), "ui::Theme");
        assert_eq!(held.owner().map(facade::Dependency::root), Some("ui"));
        assert_eq!(
            registry
                .type_with_identity(&type_def::Identity::Imported(theme))
                .map(type_def::Definition::path)
                .as_deref(),
            Some("ui::Theme")
        );

        let unowned = installed(&[], &mut allocation).link_imported([], Vec::new());
        assert!(
            matches!(unowned, Err(Error::UnownedImportedType { facade, .. }) if &*facade == "user")
        );
        let misplaced =
            installed(&[], &mut allocation).link_imported([(theme, "user".into())], Vec::new());
        assert!(
            matches!(misplaced, Err(Error::MisplacedImportedType { home, .. }) if &*home == "user")
        );
        let stale =
            installed(&["T"], &mut allocation).link_imported([(theme, "ui".into())], Vec::new());
        assert!(matches!(
            stale,
            Err(Error::StaleImportedType {
                expected: 0,
                actual: 1,
                ..
            })
        ));
    }

    #[derive(Clone)]
    struct Column;
}
