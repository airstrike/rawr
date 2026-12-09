//! What declaring a unit does, kept from one compile to the next
//! (D1152.2, D1167.2, D1167.4, #2698).
//!
//! Declaring a unit reads only the unit: its module, its package and its
//! items. What it does is kept as the operations it made on the tables, by
//! the unit's source identity and module ([`super::kept`]), with the
//! numbers it gave the unit's items counted from its first, and the
//! unit's own source left to the compile that declares it again. A
//! compile whose unit is the same module of the same package with the
//! same items replays them, with its own source and its own first number,
//! and declares the unit as declaring it afresh would.
//!
//! Declaring afresh reads the tables only to report a duplicate, and the
//! type ids taken only to probe past a taken one. A replay that would meet
//! a declaration or re-export an earlier unit made at one of its
//! addresses, or a type id taken, declares the unit afresh instead, which
//! reports or probes as it does; so does a unit whose declaring probed.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{Address, BlockItems, BlockModules, Declaration, Export, Resolver, Slot, Target, Unit};
use crate::graph;
use rawr_resolve::Namespace;
use rawr_runtime::{type_def, ImmutableString};

/// A unit's items, shared by what keeps them.
pub(super) type Items = Arc<[rawr_runtime::item::Parsed]>;

/// A unit's items as a compile keeps them: the items, with their digest
/// once one is made, or their digest alone, as a file keeps them, which a
/// compile in another process reads (#2736). A unit's items are the same
/// while their digest is.
#[derive(Clone)]
#[cfg_attr(
    not(feature = "rust-import"),
    allow(dead_code, reason = "only a check with rust-import keeps a file")
)]
pub(super) enum Held {
    Items(Items, Arc<std::sync::OnceLock<[u8; 32]>>),
    Digest([u8; 32]),
}

impl Held {
    /// `items`, whose digest is made when one is asked for.
    pub(super) fn new(items: Items) -> Self {
        Self::Items(items, Arc::default())
    }

    /// The items, when it holds them rather than their digest.
    pub(super) fn items(&self) -> Option<&Items> {
        match self {
            Self::Items(items, _) => Some(items),
            Self::Digest(_) => None,
        }
    }

    /// Whether these are `items`: by their digest, when it holds that
    /// alone.
    pub(super) fn holds(&self, items: &[rawr_runtime::item::Parsed]) -> bool {
        match self {
            Self::Items(held, _) => **held == *items,
            Self::Digest(digest) => *digest == digest_of(items),
        }
    }

    /// Whether it and `other` hold one list of items: the same list, or
    /// its digest alone where `other` holds a list of that digest.
    pub(super) fn shares(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Items(held, _), Self::Items(other, _)) => Arc::ptr_eq(held, other),
            (Self::Digest(digest), Self::Items(_, other)) => other.get() == Some(digest),
            (_, Self::Digest(_)) => false,
        }
    }

    /// It, holding `items`, which [`Self::holds`] found it holds: a file's
    /// digest alone holds them from now on with that digest, so no compile
    /// of this process digests them again (#2736).
    fn holding(self, items: Items) -> Self {
        match self {
            Self::Digest(digest) => Self::Items(items, Arc::new(digest.into())),
            held @ Self::Items(..) => held,
        }
    }

    #[cfg(feature = "rust-import")]
    fn digest(&self) -> [u8; 32] {
        match self {
            Self::Items(items, digest) => *digest.get_or_init(|| digest_of(items)),
            Self::Digest(digest) => *digest,
        }
    }
}

/// The digest of `items`: of every place and body in them, as a parse
/// cell encodes them (`cell::items_digest`), which grows with their text
/// (#2736).
fn digest_of(items: &[rawr_runtime::item::Parsed]) -> [u8; 32] {
    crate::cell::items_digest(items)
}

#[cfg(feature = "rust-import")]
impl serde::Serialize for Held {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.digest().serialize(serializer)
    }
}

#[cfg(feature = "rust-import")]
impl<'de> serde::Deserialize<'de> for Held {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        <[u8; 32]>::deserialize(deserializer).map(Self::Digest)
    }
}

/// One operation declaring a unit made, in the order it made them.
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(super) enum Op {
    Declare(Address, Declaration),
    Variants(type_def::Id, Box<[ImmutableString]>),
    /// A type's declaration, of the item numbered this many after the
    /// unit's first.
    Type(type_def::Declaration, usize),
    Alias(Address, Export),
    Export(Address, Export),
}

/// What declaring the unit being declared did so far.
pub(super) struct Recording {
    /// The number of the unit's first item, or `None` when the compile
    /// keeps nothing.
    first: Option<usize>,
    ops: Vec<Op>,
    definitions: Vec<type_def::Id>,
    /// Whether a type id was probed past a taken one.
    probed: bool,
}

/// What declaring one unit did: the unit it declared, the operations, and
/// what it gave the unit.
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(super) struct Declared {
    namespace: Namespace,
    package: graph::Id,
    items: Held,
    /// How many items it numbered.
    count: usize,
    ops: Vec<Op>,
    slots: Vec<Option<Slot>>,
    blocks: BlockItems,
    block_modules: Option<BlockModules>,
    definitions: Vec<type_def::Id>,
}

impl Recording {
    /// The recording of a unit whose first item is numbered `first`.
    pub(super) const fn new(first: usize) -> Self {
        Self {
            first: Some(first),
            ops: Vec::new(),
            definitions: Vec::new(),
            probed: false,
        }
    }

    /// A recording that keeps nothing: a compile that keeps no
    /// resolutions.
    pub(super) const fn off() -> Self {
        Self {
            first: None,
            ops: Vec::new(),
            definitions: Vec::new(),
            probed: false,
        }
    }

    pub(super) fn record(&mut self, op: Op) {
        if self.first.is_some() {
            self.ops.push(op);
        }
    }
}

impl Declared {
    /// The unit's items, as its declaring read them.
    pub(super) const fn items(&self) -> &Held {
        &self.items
    }

    /// Whether `unit` is the unit this declared: the same module of the
    /// same package, with the same items.
    fn fits(&self, unit: &Unit) -> bool {
        self.namespace == unit.context.namespace
            && self.package == unit.context.package
            && self.items.holds(unit.parsed.items())
    }
}

impl Resolver<'_> {
    /// The id of the type `key`, kept as one the unit declares.
    pub(super) fn define(&mut self, key: &type_def::Key) -> type_def::Id {
        let id = type_def::Id::keyed(key, &mut self.type_ids);
        if self.recording.first.is_some() {
            self.recording.probed |=
                id != type_def::Id::keyed(key, &mut std::collections::BTreeSet::new());
            self.recording.definitions.push(id);
        }
        id
    }

    pub(super) fn declare_variants(
        &mut self,
        definition: type_def::Id,
        variants: Box<[ImmutableString]>,
    ) {
        self.recording
            .record(Op::Variants(definition, variants.clone()));
        self.tables.declare_variants(definition, variants);
    }

    /// Declare the type `declaration` of the item numbered `item`.
    pub(super) fn declare_type(&mut self, declaration: type_def::Declaration, item: usize) {
        if let Some(first) = self.recording.first {
            self.recording
                .record(Op::Type(declaration.clone(), item - first));
        }
        self.type_declarations.push(declaration);
    }

    pub(super) fn alias_at(&mut self, address: Address, export: Export) {
        self.recording
            .record(Op::Alias(address.clone(), export.clone()));
        self.tables.alias_at(address, export);
    }

    pub(super) fn export_at(&mut self, address: Address, export: Export) -> Option<Export> {
        self.recording
            .record(Op::Export(address.clone(), export.clone()));
        self.tables.export_at(address, export)
    }

    /// What declaring `unit` afresh did, numbering `count` items, once it
    /// declared without probing a type id; `None` when the compile keeps
    /// nothing.
    pub(super) fn recorded(&mut self, unit: &Unit, count: usize) -> Option<Declared> {
        let recording = std::mem::replace(&mut self.recording, Recording::off());
        if recording.first.is_none() || recording.probed {
            return None;
        }
        Some(Declared {
            namespace: unit.context.namespace.clone(),
            package: unit.context.package,
            items: Held::new(unit.parsed.items().into()),
            count,
            ops: recording.ops,
            slots: unit.slots.clone(),
            blocks: unit.blocks.clone(),
            block_modules: self.block_modules.get(&unit.context.source).cloned(),
            definitions: recording.definitions,
        })
    }

    /// Declare `unit` as `kept` declared it, its items numbered from
    /// `next_item`, when `kept` declared the same unit and its operations
    /// meet nothing an earlier unit declared; `None` when the unit is
    /// declared afresh.
    pub(super) fn redeclare(
        &mut self,
        unit: &mut Unit,
        mut kept: Declared,
        next_item: &mut usize,
    ) -> Option<Declared> {
        if !kept.fits(unit) || !self.meets_nothing(&kept) {
            return None;
        }
        // A file's declaring holds its items' digest alone: it holds the
        // items from now on.
        if kept.items.items().is_none() {
            kept.items = kept.items.holding(unit.parsed.items().into());
        }
        let first = *next_item;
        let number = |item: usize| rawr_runtime::item::Id::from_index(first + item);
        let context = &unit.context;
        self.type_ids.extend(kept.definitions.iter().copied());
        for op in &kept.ops {
            match op {
                Op::Declare(address, declaration) => {
                    self.tables.declare(
                        address.clone(),
                        Declaration {
                            source: context.source,
                            ..declaration.clone()
                        },
                    );
                }
                Op::Variants(definition, variants) => {
                    self.tables.declare_variants(*definition, variants.clone());
                }
                Op::Type(declaration, item) => {
                    self.type_declarations
                        .push(declaration.clone().numbered(number(*item)));
                }
                Op::Alias(address, export) => self.tables.alias_at(
                    address.clone(),
                    Export {
                        source: context.source,
                        context: context.clone(),
                        ..export.clone()
                    },
                ),
                Op::Export(address, export) => {
                    self.tables.export_at(
                        address.clone(),
                        Export {
                            source: context.source,
                            context: context.clone(),
                            ..export.clone()
                        },
                    );
                }
            }
        }
        let mut item = 0;
        unit.slots = kept
            .slots
            .iter()
            .map(|slot| {
                slot.as_ref().map(|slot| {
                    let id = number(item);
                    item += 1;
                    Slot {
                        id,
                        key: slot.key.clone(),
                    }
                })
            })
            .collect();
        unit.blocks = kept.blocks.clone();
        if let Some(block_modules) = &kept.block_modules {
            self.block_modules
                .insert(context.source, block_modules.clone());
        }
        if !unit.parsed.expansions().is_empty() {
            self.expansions
                .insert(context.source, unit.parsed.expansions().into());
        }
        *next_item += kept.count;
        Some(kept)
    }

    /// Whether replaying `kept` meets no type id taken, no declaration at
    /// an address it declares, and no re-export, nor a declaration other
    /// than a module's, at an address it re-exports at: where declaring
    /// afresh reports a duplicate or probes, it declares afresh.
    fn meets_nothing(&self, kept: &Declared) -> bool {
        kept.definitions
            .iter()
            .all(|definition| !self.type_ids.contains(definition))
            && kept.ops.iter().all(|op| match op {
                Op::Declare(address, _) => self.tables.held(address).0.is_none(),
                Op::Export(address, _) => match self.tables.held(address) {
                    (_, true) => false,
                    (Some(declaration), false) => matches!(declaration.target, Target::Module),
                    (None, false) => true,
                },
                Op::Variants(..) | Op::Type(..) | Op::Alias(..) => true,
            })
    }
}

/// Each unit's kept declaring, by its source's identity.
pub(super) type Kept = BTreeMap<ImmutableString, Declared>;

#[cfg(test)]
mod tests {
    /// A unit's items digest the same across two parses of its text and
    /// otherwise once an edit changes them, so a file's digest alone holds
    /// the items a later process parses while its text is as it was
    /// (#2736).
    #[test]
    fn a_units_items_digest_the_same_till_an_edit_changes_them() {
        let engine = rawr_runtime::Engine::new();
        let items =
            |text: &str| -> super::Items { engine.parse_unit(text).unwrap().items().into() };
        let text = "pub struct Circle {\n    pub radius: f64,\n}\n\n\
                    pub fn area(circle: &Circle) -> f64 {\n    circle.radius * circle.radius\n}\n";
        let (first, again) = (items(text), items(text));
        assert_eq!(super::digest_of(&first), super::digest_of(&again));
        let edited = items(&text.replace("circle.radius * circle.radius", "circle.radius"));
        assert_ne!(super::digest_of(&first), super::digest_of(&edited));
        let stored = super::Held::Digest(super::digest_of(&first));
        assert!(stored.holds(&again));
        assert!(!stored.holds(&edited));
    }
}
