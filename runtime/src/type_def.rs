//! Stable nominal identities and generation-local type definitions.

use crate::{capability, item, program, ImmutableString, Span};
use std::fmt;

/// A stable package- and module-qualified script type key.
///
/// Keys survive recompilation while the declaration's package, module path,
/// and declared name remain unchanged.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Key(program::Path);

impl fmt::Display for Key {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl Key {
    pub fn new(
        package: ImmutableString,
        modules: Box<[ImmutableString]>,
        name: ImmutableString,
    ) -> Self {
        Self(program::Path::new(package, modules, name))
    }

    /// This key for the `block`th block type of its name in its module.
    pub fn in_block(self, block: Option<u32>) -> Self {
        Self(self.0.in_block(block))
    }

    /// For a type declared in a block, its place among its module's block
    /// items of its name.
    pub(crate) const fn block(&self) -> Option<u32> {
        self.0.block()
    }

    /// Return the canonical package component.
    #[must_use]
    pub fn package(&self) -> &str {
        self.0.package()
    }

    /// Return the canonical module-path components.
    #[must_use]
    pub fn modules(&self) -> &[ImmutableString] {
        self.0.modules()
    }

    /// Return the declared type name.
    #[must_use]
    pub fn name(&self) -> &str {
        self.0.name()
    }
}

/// Stable semantic identity for a host or script type.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Identity {
    /// A linked or symbolic imported type registered by the host.
    Host(crate::host::type_def::Identity),
    /// A package- and module-qualified script type.
    Script(Key),
}

/// A resolved type identifier, by the type's key.
///
/// IDs can only be allocated while resolving a complete compilation unit.
/// Stable runtime identity uses [`Identity`] instead.
///
/// ```compile_fail
/// let _ = rawr_runtime::type_def::Id(0);
/// ```
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Id(u64);

impl Id {
    /// The id of the script type `key`, put in `taken`, which holds the
    /// ids given so far: the first 62 bits of the key's digest. A type
    /// keeps its id however many types a save adds or removes before it,
    /// so a lowering that names it writes it the same (#1726). A type
    /// declared twice takes the next free id.
    pub fn keyed(key: &Key, taken: &mut std::collections::BTreeSet<Self>) -> Self {
        use sha2::Digest as _;
        let mut digest = sha2::Sha256::new();
        digest.update(key.to_string().as_bytes());
        digest.update(key.block().unwrap_or(0).to_le_bytes());
        let mut first = [0; 8];
        first.copy_from_slice(&digest.finalize()[..8]);
        let mut id = Self(u64::from_le_bytes(first) >> 2);
        while !taken.insert(id) {
            id = Self((id.0 + 1) & (u64::MAX >> 2));
        }
        id
    }

    /// The number a lowering writes for this type. A script type's is
    /// below `2^62`, so it is a witness no builtin's code is.
    pub const fn number(self) -> u64 {
        self.0
    }

    /// A builtin type as a trait impl owner (`impl Shape for i64`),
    /// by its witness code (`-2` for `i64`): an id no script type has.
    pub const fn builtin(code: i64) -> Self {
        Self(u64::MAX - code.unsigned_abs())
    }

    /// A facade type as a trait impl owner (`impl From<Shade> for
    /// iced::Color`), by the type it is at any of its paths
    /// (`host::defined`): an id no script or builtin type has.
    pub fn foreign(defined: &crate::host::defined::Defined) -> Self {
        // Folded below the builtin codes' 64 ids.
        Self(u64::MAX - 64 - defined.digest() % (1 << 40))
    }

    /// The witness code of a builtin impl owner's id.
    pub const fn builtin_code(self) -> Option<i64> {
        let distance = u64::MAX - self.0;
        if distance < 64 {
            Some(-(distance as i64))
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Kind {
    Struct,
    Enum,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Declaration {
    id: Id,
    item: item::Id,
    key: Key,
    name: ImmutableString,
    name_span: Span,
    kind: Kind,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Definition {
    id: Id,
    item: item::Id,
    key: Key,
    name: ImmutableString,
    name_span: Span,
    kind: Kind,
    schema: program::schema::Fingerprint,
    capabilities: capability::Set,
}

impl Declaration {
    pub fn new(
        id: Id,
        item: item::Id,
        key: Key,
        name: ImmutableString,
        name_span: Span,
        kind: Kind,
    ) -> Self {
        Self {
            id,
            item,
            key,
            name,
            name_span,
            kind,
        }
    }

    /// Whether it declares a struct or an enum.
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// The same declaration of the item numbered `item`, as a compile that
    /// numbers the program's items otherwise numbers it.
    #[must_use]
    pub fn numbered(self, item: item::Id) -> Self {
        Self { item, ..self }
    }

    pub const fn id(&self) -> Id {
        self.id
    }

    pub fn resolve(
        self,
        schema: program::schema::Fingerprint,
        capabilities: capability::Set,
    ) -> Definition {
        Definition {
            id: self.id,
            item: self.item,
            key: self.key,
            name: self.name,
            name_span: self.name_span,
            kind: self.kind,
            schema,
            capabilities,
        }
    }
}

impl Definition {
    /// The owner of trait impls for the builtin type `name`, which
    /// has no declaration: keyed `std::name`, with the witness `code`.
    pub fn builtin(code: i64, name: &str, item: item::Id, name_span: Span) -> Self {
        Self::outside(Id::builtin(code), name, item, name_span)
    }

    /// The owner of trait impls for the facade type `defined`, named
    /// `path` where the impl names it, which has no declaration in the
    /// crate: keyed `std::path`.
    pub fn foreign(
        defined: &crate::host::defined::Defined,
        path: &str,
        item: item::Id,
        name_span: Span,
    ) -> Self {
        Self::outside(Id::foreign(defined), path, item, name_span)
    }

    fn outside(id: Id, name: &str, item: item::Id, name_span: Span) -> Self {
        let key = Key::new("std".into(), Box::default(), name.into());
        let schema = program::schema::for_builtin(&key);
        Declaration::new(id, item, key, name.into(), name_span, Kind::Struct)
            .resolve(schema, capability::Set::new())
    }
}

#[allow(dead_code)]
impl Definition {
    pub const fn id(&self) -> Id {
        self.id
    }

    pub const fn item(&self) -> item::Id {
        self.item
    }

    pub fn key(&self) -> &Key {
        &self.key
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub(crate) const fn name_span(&self) -> Span {
        self.name_span
    }

    pub const fn kind(&self) -> Kind {
        self.kind
    }

    pub fn schema(&self) -> &program::schema::Fingerprint {
        &self.schema
    }

    /// Write it as `Debug` does, but for its schema, which each of its
    /// fields writes, private ones too.
    pub fn write_without_schema(&self, written: &mut impl fmt::Write) -> fmt::Result {
        write!(
            written,
            "{:?}|{:?}|{:?}|{}|{:?}|{:?}|{:?}",
            self.id, self.item, self.key, self.name, self.name_span, self.kind, self.capabilities,
        )
    }

    pub const fn capabilities(&self) -> capability::Set {
        self.capabilities
    }
}
