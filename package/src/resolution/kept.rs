//! What a compiler keeps of its resolutions from one compile to the next
//! (#1876).
//!
//! A unit's resolution is reused while the unit is as it was (its items,
//! its module, the item keys and block items it declares) and each read
//! it made of the crate's names ([`Tables`]) finds the same. Each one
//! reads too what every unit's does: what the registry declares, the
//! program's package and entry, whether misses against native code are
//! recorded, and the names of the traits two modules declare (`Every`).
//! Of the native roots it reads each it asked, with what it found
//! (D1167.2), so a root no unit asked keeps every unit's resolution. An
//! adapter or an application the registry admits declares no name, so it
//! keeps each unit's resolution (#2698). A reused
//! resolution does again what the resolution did besides its output: the
//! std traits it named by a path, the miss against native code it
//! recorded. What it gives is what resolving the unit again gives; a
//! reused item's shell is numbered as the program numbers its items now.
//!
//! A glob import's names are kept the same way, by its unit and prefix:
//! binding the globs reads again only those whose names could change,
//! a host module's children among them. A glob reads the names a module
//! binds, never what they bind, and a private import's names only from
//! inside the module (D1167.2). So is each re-export a compile found
//! valid, by its address.
//!
//! A unit's resolution is read per name its glob binds (D1167.2): one
//! whose only reads that find otherwise list a globbed module's names, or
//! were made binding its `use`s alone, binds its module's `use`s again,
//! and keeps the rest of what it gave while each name whose binding moved
//! is one its text never writes, and no trait or alias.
//!
//! A kept resolution holds the change stamp of each module of a table it
//! read. While each keeps its stamp, it reads the same of the tables
//! without reading them again: only what it read besides them is read
//! again (#2698).
//!
//! Under `RAWR_VERBOSE`, a compile says which unit resolutions it reused,
//! and for each that missed, the first input that differed: a field of
//! `Every`, what the unit is, or the first read of the tables that finds
//! otherwise (D1167.1).
//!
//! What a compile keeps is keyed by each source's identity, never its
//! place in the load order, and holds the ids the compile that resolved it
//! gave. A compile that reuses it reads it with its own ids first, so a
//! module opened before a unit's keeps the unit's resolution (D1167.4).
//!
//! Each unit holds a resolution stamp (`rawr_resolve::stamp`), which the
//! program carries (`Program::resolution`) and which moves when what the
//! program holds of the unit may have changed: when one of its
//! resolutions is made or bound again, and for every unit when what the
//! last passes read of the units another reads moved (`header`): a unit
//! resolved again whose items but for its functions' bodies, its traits
//! whole and its `use`s of std's paths aren't as they were, or a unit
//! gone. A unit that joins moves the root's stamp and those of the units
//! its items may reach (`Reach`): the types its impls are for, or every
//! unit's when it declares a trait, names one another declares, or binds
//! a std trait. So a save that edits one body moves its unit's stamp
//! alone, and one that opens a module the stamps of the units it may
//! reach (#2698).
//!
//! [`Tables`]: super::tables::Tables

use std::collections::BTreeMap;

use super::declared::{self, Declared, Held};
use super::rebase::{Identities, Rebase, Rebased, Sources};
use super::tables::{Changed, History, Reads, Stamped, Tables};
use super::{
    Address, BlockItems, Context, Export, Failure, PatternOwners, ResolvedQualifiedCalls, Resolver,
};
use crate::source;
use rawr_resolve::miss::{Family, Misses};
use rawr_resolve::stamp::Stamp;
use rawr_resolve::{item, std_trait};
use rawr_runtime::resolved;
use rawr_runtime::{program, ImmutableString, Span};

/// A compiler's kept resolutions.
pub(crate) struct Resolutions {
    /// What every kept resolution read besides the tables.
    every: Option<Every>,
    /// The current compile's sources by their identities.
    identities: Option<Identities>,
    /// Each unit, by its source's identity.
    units: BTreeMap<ImmutableString, Unit>,
    /// The names of each glob import this compile read, by its unit, its
    /// prefix, and whether misses against native code were recorded.
    globs: BTreeMap<Glob, Memo<Option<Vec<ImmutableString>>>>,
    /// Those the compile before it read, which this one reuses.
    earlier: BTreeMap<Glob, Memo<Option<Vec<ImmutableString>>>>,
    /// Each re-export this compile found valid, by its address.
    exports: BTreeMap<Address, Memo<Export>>,
    /// Those the compile before it found valid.
    valid: BTreeMap<Address, Memo<Export>>,
    /// Why this compile keeps no resolution of each unit it resolves
    /// afresh, by the unit: the first of its inputs that differed.
    fresh: BTreeMap<source::Id, &'static str>,
    /// What this compile reused and missed (D1167.1).
    misses: std::cell::RefCell<Misses>,
    /// What the tables held when a compile last resolved, and their
    /// stamps.
    history: History,
    /// What declaring each unit did, by its source's identity, which the
    /// next compile's declaring reuses while the unit's items are as they
    /// were (`declared`).
    declarations: declared::Kept,
    /// The units the last stamping stamped, by their sources' identities
    /// (`stamps`).
    stamped: Option<std::collections::BTreeSet<ImmutableString>>,
    /// What the last passes read of each unit this compile resolved again
    /// (`header`), by its source's identity, which its stamping compares,
    /// with what a unit the last stamping didn't stamp may move of the
    /// others' (`Reach`).
    headers: BTreeMap<ImmutableString, (Header, Reach)>,
    /// Where a check keeps them for a check in a later process, and
    /// whether this compiler read that file yet and wrote it since
    /// (#2736).
    #[cfg(feature = "rust-import")]
    stored: Option<Store>,
    /// How many resolutions this compile made rather than reused.
    #[cfg(test)]
    made: usize,
}

/// The file a compiler's kept resolutions are in, for a compiler in a
/// later process (#2736).
#[cfg(feature = "rust-import")]
struct Store {
    disk: rawr_lower::Disk,
    /// Whether the file was read yet.
    read: bool,
    /// Whether this compiler wrote it.
    written: bool,
    /// The root of each package of the current compile, at its id's index:
    /// a file is read only where each id names the package it named.
    packages: Box<[Box<str>]>,
}

/// What a file keeps of a compiler's resolutions (`Resolutions::save`):
/// each unit's resolutions and declaring, its items by their digest,
/// each glob's names and each valid re-export, without the change stamps
/// of the process that made them, so each is valid by its reads
/// (D1167.2, #2736).
#[cfg(feature = "rust-import")]
#[derive(serde::Serialize)]
struct Storing<'a> {
    packages: &'a [Box<str>],
    every: &'a Every,
    units: Without<'a, ImmutableString, Unit>,
    globs: Without<'a, Glob, Memo<Option<Vec<ImmutableString>>>>,
    exports: Without<'a, Address, Memo<Export>>,
    declarations: &'a declared::Kept,
}

/// A kept map as a file keeps it: without each entry `left_out` names.
#[cfg(feature = "rust-import")]
struct Without<'a, K, V> {
    map: &'a BTreeMap<K, V>,
    left_out: &'a dyn Fn(&K, &V) -> bool,
}

#[cfg(feature = "rust-import")]
impl<K: serde::Serialize, V: serde::Serialize> serde::Serialize for Without<'_, K, V> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            self.map
                .iter()
                .filter(|(key, value)| !(self.left_out)(key, value)),
        )
    }
}

/// The units a failed pass failed in, by their sources' identities, and
/// their modules, by package and module path: a file keeps no resolution
/// of them, nor one that read them.
#[cfg(feature = "rust-import")]
#[derive(Default)]
struct Failed {
    identities: std::collections::BTreeSet<ImmutableString>,
    modules: Vec<(ImmutableString, Box<[ImmutableString]>)>,
}

#[cfg(feature = "rust-import")]
impl Failed {
    fn is_empty(&self) -> bool {
        self.identities.is_empty()
    }

    /// Whether `reads` read anything of a module that failed.
    fn reached(&self, reads: &Reads) -> bool {
        self.modules
            .iter()
            .any(|(package, modules)| reads.reaches(package, modules))
    }
}

/// [`Storing`], read back.
#[cfg(feature = "rust-import")]
#[derive(serde::Deserialize)]
struct Stored {
    packages: Box<[Box<str>]>,
    every: Every,
    units: BTreeMap<ImmutableString, Unit>,
    globs: BTreeMap<Glob, Memo<Option<Vec<ImmutableString>>>>,
    exports: BTreeMap<Address, Memo<Export>>,
    declarations: declared::Kept,
}

/// The name of the file a compiler's resolutions are kept in.
#[cfg(feature = "rust-import")]
const STORED: &str = "resolutions";

/// A kept resolution's std trait names, each definition by its text, read
/// back as the std table's (`std_trait::Written`).
#[cfg(feature = "rust-import")]
mod written {
    use rawr_resolve::std_trait::Written;
    use rawr_runtime::ImmutableString;
    use serde::{Deserialize as _, Serialize as _};

    pub(super) fn serialize<S: serde::Serializer>(
        written: &[Written],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        written
            .iter()
            .map(|(name, definition)| (name, *definition))
            .collect::<Vec<_>>()
            .serialize(serializer)
    }

    pub(super) fn deserialize<'de, D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Written>, D::Error> {
        Vec::<(ImmutableString, String)>::deserialize(deserializer)?
            .into_iter()
            .map(|(name, definition)| {
                rawr_runtime::std_table::item(&definition)
                    .map(|item| (name, item.definition))
                    .ok_or_else(|| {
                        <D::Error as serde::de::Error>::custom("a std trait the table lacks")
                    })
            })
            .collect()
    }
}

/// What the last passes read of a unit that another unit's items may hold
/// once they are finished (`header`), with the types and the traits it
/// declares, which a unit that joins a compile may reach (`Reach`,
/// #2698).
#[derive(Clone, Default)]
struct Header {
    /// Its digest: `None` when it can't be written, which moves every
    /// unit's stamp.
    digest: Option<[u8; 32]>,
    /// The types its items declare.
    declares: Box<[rawr_runtime::type_def::Id]>,
    /// The names of the traits its items declare.
    traits: Box<[ImmutableString]>,
}

/// What a unit that joins a compile may move of what the program holds of
/// the other units as the last passes finish their items (#2698).
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
enum Reach {
    /// Any unit's: it declares a trait, a `use` of it binds a std trait,
    /// which the passes declare for the whole program by name, one of its
    /// facade traits has a std trait's name, or one of its impls is for a
    /// type the stamping can't place.
    Every,
    /// The units that declare a type one of its impls is for, `owners`,
    /// and every unit when a trait another declares is one of the names
    /// its text writes, `written`, as an impl of that trait, a bound or a
    /// trait object would.
    Units {
        owners: Box<[rawr_runtime::type_def::Id]>,
        written: std::collections::BTreeSet<Box<str>>,
    },
}

/// The units whose stamps a compile's stamping moves (`Resolutions::
/// moving`).
enum Moving {
    Every,
    /// These units', by their sources' identities.
    Units(std::collections::BTreeSet<ImmutableString>),
}

impl Moving {
    /// Whether the unit `identity` is one whose stamp moves.
    fn moves(&self, identity: &ImmutableString) -> bool {
        match self {
            Self::Every => true,
            Self::Units(units) => units.contains(identity),
        }
    }
}

/// A glob import of a unit, by its source's identity and its prefix, read
/// where misses against native code are recorded or not.
type Glob = (ImmutableString, Box<[ImmutableString]>, bool);

/// What every kept resolution reads besides the tables.
#[derive(PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
struct Every {
    /// What the registry declares (`host::Registry::declared`).
    registry: [u8; 32],
    package: ImmutableString,
    /// The entry source's identity.
    entry: ImmutableString,
    hosted: bool,
    /// Whether misses against native code are recorded.
    native: bool,
    trait_names: BTreeMap<Address, ImmutableString>,
}

impl Every {
    /// The first field of `self` that `now` holds otherwise, by what it
    /// is (D1167.1).
    fn first_difference(&self, now: &Self) -> Option<&'static str> {
        let fields = [
            (self.registry == now.registry, "what the registry declares"),
            (self.package == now.package, "the program's package"),
            (self.entry == now.entry, "the entry source"),
            (self.hosted == now.hosted, "whether the program is hosted"),
            (
                self.native == now.native,
                "whether misses against native code are recorded",
            ),
            (
                self.trait_names == now.trait_names,
                "the names of the traits two modules declare",
            ),
        ];
        fields
            .into_iter()
            .find_map(|(same, field)| (!same).then_some(field))
    }
}

/// One unit as it was resolved, and what its resolutions gave.
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(super) struct Unit {
    context: Context,
    items: declared::Held,
    /// Each item's key, `None` for an item with no slot.
    keys: Box<[Option<Option<rawr_runtime::item::Key>>]>,
    blocks: BlockItems,
    calls: Option<Memo<ResolvedQualifiedCalls>>,
    owners: Option<Memo<PatternOwners>>,
    resolved: Option<Memo<Resolved>>,
    /// Its resolution stamp: `None` once one of its resolutions is made or
    /// bound again, till the compile's stamping gives it another.
    #[cfg_attr(feature = "rust-import", serde(skip))]
    stamp: Option<Stamp>,
    /// What the last passes read of it when it was last stamped
    /// (`header`).
    #[cfg_attr(feature = "rust-import", serde(skip))]
    header: Header,
}

/// What a unit's own resolution gives (`Resolver::resolve_unit`).
#[derive(Clone)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(super) struct Resolved {
    /// The names the blocks around the unit's derive bind.
    pub(super) entering: BTreeMap<ImmutableString, resolved::Target>,
    /// Each derive of the unit's items, by its expansion's source.
    pub(super) sites: Vec<(source::Id, Span)>,
    pub(super) shells: Vec<item::Shell>,
    pub(super) aliases: BTreeMap<(program::source::Id, ImmutableString), resolved::Alias>,
    /// The names the blocks around each derive of the unit's items bind,
    /// by its expansion's source.
    pub(super) around: Vec<(source::Id, BTreeMap<ImmutableString, resolved::Target>)>,
    /// The names the crate root's items see, when the unit is the root.
    #[cfg_attr(
        not(all(feature = "rust-import", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(super) root: Option<BTreeMap<ImmutableString, resolved::Target>>,
    /// What the resolution read besides binding its module's `use`s, which
    /// binding them again never reads again (`Resolver::rebound`).
    pub(super) rest: std::sync::Arc<Reads>,
}

/// One resolution's output, and what it read and did, with the sources
/// of the compile whose ids they hold.
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(super) struct Memo<T> {
    trace: Trace,
    output: T,
    sources: Sources,
}

/// What one resolution read and did besides its output.
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(super) struct Trace {
    reads: Reads,
    /// The stamp of each part of the tables it read, when it read them
    /// once the tables were whole. A file keeps none: a stamp is one
    /// process's (#2736).
    #[cfg_attr(feature = "rust-import", serde(skip))]
    stamped: Option<Stamped>,
    #[cfg_attr(feature = "rust-import", serde(with = "written"))]
    written: Vec<std_trait::Written>,
    /// The native roots it asked whether the manifest declares, with what
    /// it found.
    #[cfg(feature = "rust-import")]
    roots: rawr_resolve::native::Roots,
    /// A check, whose resolutions a file keeps, records no miss.
    #[cfg(feature = "rust-import")]
    #[serde(skip)]
    miss: Option<rawr_resolve::native::Miss>,
}

impl Trace {
    /// Whether it recorded a miss against native code.
    pub(super) const fn missed(&self) -> bool {
        #[cfg(feature = "rust-import")]
        return self.miss.is_some();
        #[cfg(not(feature = "rust-import"))]
        false
    }
}

/// The first of what a kept resolution read that finds otherwise now
/// (D1167.1).
pub(super) enum Differs<'t> {
    Table(Changed<'t>),
    #[cfg(feature = "rust-import")]
    Root(&'t ImmutableString),
}

impl std::fmt::Display for Differs<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Table(changed) => changed.fmt(formatter),
            #[cfg(feature = "rust-import")]
            Self::Root(root) => write!(formatter, "the native root {root}"),
        }
    }
}

impl Resolutions {
    /// Nothing kept yet.
    pub(crate) const fn new() -> Self {
        Self {
            every: None,
            identities: None,
            units: BTreeMap::new(),
            globs: BTreeMap::new(),
            earlier: BTreeMap::new(),
            exports: BTreeMap::new(),
            valid: BTreeMap::new(),
            fresh: BTreeMap::new(),
            misses: std::cell::RefCell::new(Misses::new(Family::Resolution)),
            history: History::new(),
            declarations: BTreeMap::new(),
            stamped: None,
            headers: BTreeMap::new(),
            #[cfg(feature = "rust-import")]
            stored: None,
            #[cfg(test)]
            made: 0,
        }
    }

    /// Keep them in `disk` too, the project's, where a compiler in a later
    /// process reads them before its first compile (#2736).
    #[cfg(feature = "rust-import")]
    pub(crate) fn store_in(&mut self, disk: rawr_lower::Disk) {
        if self.stored.is_none() {
            self.stored = Some(Store {
                disk,
                read: false,
                written: false,
                packages: Box::default(),
            });
        }
    }

    /// Read what the file holds, before this compiler's first compile,
    /// whose packages are `packages` and whose registry is `host`: kept
    /// while each package id names the package it named, as the units'
    /// contexts and the reads hold them. Its units are then valid by what
    /// they hold and read, as any kept unit is.
    #[cfg(feature = "rust-import")]
    fn read_stored(&mut self, host: &rawr_runtime::host::Registry, packages: Box<[Box<str>]>) {
        let Some(store) = self.stored.as_mut() else {
            return;
        };
        store.packages = packages;
        if std::mem::replace(&mut store.read, true) || self.every.is_some() {
            return;
        }
        let stored = store.disk.read_named::<Stored>(host, STORED);
        super::rebase::read_sources_done();
        let Some(stored) = stored.filter(|stored| {
            stored.packages == store.packages && stored.every.registry == host.declared()
        }) else {
            return;
        };
        self.every = Some(stored.every);
        self.units = stored.units;
        self.globs = stored.globs;
        self.exports = stored.exports;
        self.declarations = stored.declarations;
    }

    /// Write what this compile kept to the file, against `host`, when it
    /// resolved a unit afresh or the file wasn't written whole yet: a check
    /// that records misses against native code, which a runner's compile
    /// is, writes nothing.
    #[cfg(feature = "rust-import")]
    pub(crate) fn save(&mut self, host: &rawr_runtime::host::Registry) {
        self.write(host, &Failed::default());
    }

    /// [`Self::save`] after a pass that failed in each of `failed`, the
    /// sources of its failures, those it went on past included: each unit
    /// it resolved cleanly is kept for a check in a later process, which
    /// resolves only the rest again (#2904). A unit that failed is left
    /// out, as its kept resolution may hold what the pass went past, and
    /// so is each one whose resolutions read anything of a unit that
    /// failed, as are the globs and re-exports that did. One that is kept
    /// is valid by its reads, as any kept unit is (D1167.2). A failure
    /// before the compile named its sources keeps nothing.
    #[cfg(feature = "rust-import")]
    pub(crate) fn save_clean(
        &mut self,
        host: &rawr_runtime::host::Registry,
        failed: &[source::Id],
    ) {
        let Some(identities) = self.identities.as_ref() else {
            return;
        };
        let mut kept = Failed::default();
        for source in failed {
            let identity = identities.identity(*source);
            if let Some(unit) = self.units.get(&identity) {
                let namespace = &unit.context.namespace;
                kept.modules
                    .push((namespace.package().clone(), Box::from(namespace.modules())));
                kept.identities.insert(identity);
            }
        }
        if kept.is_empty() {
            return;
        }
        self.write(host, &kept);
    }

    /// Write what this compile kept to the file, without what `failed`
    /// leaves out: a file written whole once is written again only when a
    /// compile resolved a unit afresh.
    #[cfg(feature = "rust-import")]
    fn write(&mut self, host: &rawr_runtime::host::Registry, failed: &Failed) {
        let (Some(store), Some(every)) = (self.stored.as_mut(), self.every.as_ref()) else {
            return;
        };
        if every.native || (failed.is_empty() && store.written && self.fresh.is_empty()) {
            return;
        }
        // Only a file written whole stands for every unit this compiler
        // kept.
        store.written = failed.is_empty();
        let unit = |identity: &ImmutableString, unit: &Unit| {
            failed.identities.contains(identity) || unit.reads().any(|reads| failed.reached(reads))
        };
        let glob = |(identity, ..): &Glob, memo: &Memo<Option<Vec<ImmutableString>>>| {
            failed.identities.contains(identity) || failed.reached(&memo.trace.reads)
        };
        let export = |address: &Address, memo: &Memo<Export>| {
            failed.modules.iter().any(|(package, modules)| {
                address.package == *package && address.modules == *modules
            }) || failed.reached(&memo.trace.reads)
        };
        store.disk.write_named(
            host,
            STORED,
            &Storing {
                packages: &store.packages,
                every,
                units: Without {
                    map: &self.units,
                    left_out: &unit,
                },
                globs: Without {
                    map: &self.globs,
                    left_out: &glob,
                },
                exports: Without {
                    map: &self.exports,
                    left_out: &export,
                },
                declarations: &self.declarations,
            },
        );
    }

    /// Stamp each module of `tables`, now whole, against what the last
    /// compile that resolved left.
    pub(super) fn stamp(&mut self, tables: &mut Tables) {
        let identities = self
            .identities
            .as_ref()
            .expect("refresh names the compile's sources before any resolution is kept");
        tables.stamp(&mut self.history, identities);
    }

    /// Keep what `tables` hold and their stamps, as a compile that
    /// resolved leaves them.
    pub(super) fn keep(&mut self, tables: &mut Tables) {
        let sources = self.identities().sources().clone();
        tables.keep(&mut self.history, sources);
    }

    /// The current compile's sources, which `refresh` names.
    fn identities(&self) -> &Identities {
        self.identities
            .as_ref()
            .expect("refresh names the compile's sources before any resolution is kept")
    }

    /// Say what this compile reused and missed, under `RAWR_VERBOSE`.
    #[cfg_attr(
        not(feature = "rust-import"),
        allow(
            dead_code,
            reason = "a compile keeps resolutions only with rust-import"
        )
    )]
    pub(crate) fn said(&self) {
        self.misses.borrow_mut().said();
    }

    /// Keep what `resolver` resolves: what every resolution reads, what
    /// the registry declares, `registry`, and whether misses against
    /// native code are recorded, `native`, and each unit. A unit that isn't
    /// as it was, and every unit when what every resolution reads isn't, is
    /// resolved again.
    pub(super) fn refresh(&mut self, resolver: &Resolver<'_>, registry: [u8; 32], native: bool) {
        let identities = self
            .identities
            .take()
            .expect("identify names the compile's sources before its units are declared");
        let every = Every {
            registry,
            package: resolver.package.clone(),
            entry: identities.identity(resolver.entry_source),
            hosted: resolver.hosted,
            native,
            trait_names: resolver.trait_names.clone(),
        };
        self.earlier = std::mem::take(&mut self.globs);
        self.valid = std::mem::take(&mut self.exports);
        self.fresh.clear();
        self.headers.clear();
        #[cfg(test)]
        {
            self.made = 0;
        }
        let mut changed = None;
        if self.every.as_ref() != Some(&every) {
            changed = self
                .every
                .as_ref()
                .and_then(|kept| kept.first_difference(&every));
            self.units.clear();
            self.earlier.clear();
            self.valid.clear();
            self.every = Some(every);
        }
        let mut units = std::mem::take(&mut self.units);
        for unit in &resolver.units {
            let source = unit.context.source;
            let identity = identities.identity(source);
            let keys = unit
                .slots
                .iter()
                .map(|slot| slot.as_ref().map(|slot| slot.key.clone()))
                .collect::<Box<[_]>>();
            // The unit's items as its declaring found them: a kept unit
            // that holds those very items needs no other look at them.
            let items = self
                .declarations
                .get(&identity)
                .map(Declared::items)
                .cloned();
            let kept = units.remove(&identity);
            if kept.as_ref().is_some_and(|kept| !kept.is(&unit.context)) {
                self.earlier.retain(|(at, ..), _| *at != identity);
            }
            let differs = match &kept {
                None => changed.or(Some("no unit kept of its source")),
                Some(kept) => kept.first_difference(unit, &keys, items.as_ref()),
            };
            let items = items.unwrap_or_else(|| Held::new(unit.parsed.items().into()));
            // What the last passes read of the unit when it was last
            // stamped, which its stamping compares, whether or not it is
            // kept.
            let header = kept
                .as_ref()
                .map(|kept| kept.header.clone())
                .unwrap_or_default();
            // A kept unit holds the current compile's id of its source.
            let kept = kept.filter(|_| differs.is_none()).map(|kept| Unit {
                context: unit.context.clone(),
                items: items.clone(),
                ..kept
            });
            if let Some(differs) = differs {
                self.fresh.insert(source, differs);
            }
            let kept = kept.unwrap_or_else(|| Unit {
                context: unit.context.clone(),
                items,
                keys,
                blocks: unit.blocks.clone(),
                calls: None,
                owners: None,
                resolved: None,
                stamp: None,
                header,
            });
            self.units.insert(identity, kept);
        }
        self.identities = Some(identities);
    }

    /// The identity of the current compile's `source`, which `identify`
    /// named.
    pub(super) fn identity(&self, source: source::Id) -> ImmutableString {
        self.identities().identity(source)
    }

    /// What the last compile's declaring of each unit did, which this
    /// compile's declaring takes.
    pub(super) fn take_declarations(&mut self) -> declared::Kept {
        std::mem::take(&mut self.declarations)
    }

    /// Keep what this compile's declaring of each unit did.
    pub(super) fn keep_declarations(&mut self, declared: declared::Kept) {
        self.declarations = declared;
    }

    /// Read what the last passes read of the unit `source`, whose
    /// resolution gave `shells`, when one of its resolutions was made or
    /// bound again this compile: its stamping compares it with what they
    /// read when it was last stamped. `names` holds the sources' names it
    /// is written with, which the first unit read of a pass names and the
    /// rest share.
    pub(super) fn read_header(
        &mut self,
        (source, text): (source::Id, &str),
        shells: &[item::Shell],
        names: &mut Option<std::rc::Rc<[Box<str>]>>,
    ) {
        let identity = self.identity(source);
        let unstamped = self
            .units
            .get(&identity)
            .is_none_or(|unit| unit.stamp.is_none());
        if unstamped {
            let names = names
                .get_or_insert_with(|| self.identities().sources().names())
                .clone();
            // What a unit the last stamping didn't stamp may move of the
            // others', read of it alone.
            let joins = self
                .stamped
                .as_ref()
                .is_some_and(|stamped| !stamped.contains(&identity));
            let reach = if joins {
                reach(shells, text)
            } else {
                Reach::Every
            };
            self.headers
                .insert(identity, (header(shells, names), reach));
        }
    }

    /// Each resolution stamp of the units of `sources`, the ones this
    /// compile resolved: the one a unit holds while none of its
    /// resolutions was made or bound again and what the last passes read
    /// of the units another reads is as it was when they were stamped,
    /// else a fresh one, which the unit then holds. A unit that joins
    /// moves only the stamps of the units it may reach (`moving`).
    pub(super) fn stamps(
        &mut self,
        sources: impl Iterator<Item = source::Id>,
    ) -> BTreeMap<program::source::Id, Stamp> {
        let identities = sources
            .map(|source| (source, self.identity(source)))
            .collect::<Vec<_>>();
        let stamped = identities
            .iter()
            .map(|(_, identity)| identity.clone())
            .collect::<std::collections::BTreeSet<_>>();
        let headers = std::mem::take(&mut self.headers);
        let moving = self.moving(&identities, &stamped, &headers);
        self.stamped = Some(stamped);
        let mut stamps = BTreeMap::new();
        for (source, identity) in identities {
            let Some(unit) = self.units.get_mut(&identity) else {
                continue;
            };
            if let Some((header, _)) = headers.get(&identity) {
                unit.header = header.clone();
            }
            let stamp = match unit.stamp {
                Some(stamp) if !moving.moves(&identity) => stamp,
                _ => Stamp::fresh(),
            };
            unit.stamp = Some(stamp);
            stamps.insert(program::source::Id::from_index(source.index()), stamp);
        }
        stamps
    }

    /// The units whose stamps this compile's stamping moves besides those
    /// resolved again, of `identities`, whose identities are `stamped`,
    /// with what the last passes read of those resolved again, `headers`.
    /// Every unit's when a unit is gone or what the last passes read of
    /// one the last stamping stamped moved. Else each unit that joins, the
    /// unit of the program's first source, which holds the facade traits
    /// and std's impls the passes declare for the whole program, and those
    /// each joining unit may reach (`Reach`), when none may reach every
    /// unit (#2698).
    fn moving(
        &self,
        identities: &[(source::Id, ImmutableString)],
        stamped: &std::collections::BTreeSet<ImmutableString>,
        headers: &BTreeMap<ImmutableString, (Header, Reach)>,
    ) -> Moving {
        let Some(was) = self.stamped.as_ref() else {
            return Moving::Every;
        };
        if !was.is_subset(stamped) {
            return Moving::Every;
        }
        let moved = headers.iter().any(|(identity, (header, _))| {
            was.contains(identity)
                && (header.digest.is_none()
                    || self
                        .units
                        .get(identity)
                        .is_none_or(|unit| unit.header.digest != header.digest))
        });
        if moved {
            return Moving::Every;
        }
        let joining = stamped.difference(was).collect::<Vec<_>>();
        let mut moving = std::collections::BTreeSet::new();
        if joining.is_empty() {
            return Moving::Units(moving);
        }
        let mut reaches = Vec::with_capacity(joining.len());
        for identity in &joining {
            // One that may reach every unit, or one whose header this
            // compile didn't read, as it held a stamp from before.
            let Some((header, Reach::Units { owners, written })) = headers.get(*identity) else {
                return Moving::Every;
            };
            if header.digest.is_none() {
                return Moving::Every;
            }
            reaches.push((header, owners, written));
            moving.insert((*identity).clone());
        }
        if let Some((_, root)) = identities.iter().find(|(source, _)| source.index() == 0) {
            moving.insert(root.clone());
        }
        let stayed = || {
            self.units
                .iter()
                .filter(|(identity, _)| was.contains(*identity))
        };
        let traits = stayed()
            .flat_map(|(_, unit)| unit.header.traits.iter())
            .map(ImmutableString::as_str)
            .collect::<std::collections::BTreeSet<_>>();
        let declared = reaches
            .iter()
            .flat_map(|(header, ..)| header.declares.iter())
            .collect::<std::collections::BTreeSet<_>>();
        for (_, owners, written) in reaches {
            if written.iter().any(|word| traits.contains(&**word)) {
                return Moving::Every;
            }
            for owner in owners.iter().filter(|owner| !declared.contains(owner)) {
                let declaring = stayed()
                    .filter(|(_, unit)| unit.header.declares.contains(owner))
                    .map(|(identity, _)| identity.clone())
                    .collect::<Vec<_>>();
                // A type no unit declares is no program unit's own.
                if declaring.is_empty() {
                    return Moving::Every;
                }
                moving.extend(declaring);
            }
        }
        Moving::Units(moving)
    }

    /// Name each source of `resolver`'s compile by its identity, with the
    /// module its unit is, before its units are declared.
    pub(super) fn identify(&mut self, resolver: &Resolver<'_>) {
        #[cfg(feature = "rust-import")]
        self.read_stored(resolver.host, resolver.tables.package_roots());
        let modules = resolver
            .units
            .iter()
            .map(|unit| {
                (
                    unit.context.source,
                    unit.context.namespace.modules().join("::"),
                )
            })
            .collect::<BTreeMap<_, _>>();
        let identities = Identities::new(
            &resolver.evidence,
            |source| modules.get(&source).cloned(),
            self.identities.as_ref().map(Identities::sources),
        );
        self.identities = Some(identities);
    }
}

impl Default for Resolutions {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
impl Resolutions {
    /// Bind `mark` in each kept resolution of a unit that binds an alias,
    /// as another alias it binds: how many it marked. A compile after
    /// shows which it reused ([`Self::marked`]).
    pub(crate) fn mark(&mut self, mark: &str) -> usize {
        let mut marked = 0;
        for unit in self.units.values_mut() {
            let Some(memo) = unit.resolved.as_mut() else {
                continue;
            };
            let found = memo
                .output
                .aliases
                .iter()
                .next()
                .map(|((source, _), alias)| (*source, alias.clone()));
            if let Some((source, alias)) = found {
                memo.output.aliases.insert((source, mark.into()), alias);
                marked += 1;
            }
        }
        marked
    }

    /// How many units' kept resolutions bind `mark` ([`Self::mark`]).
    pub(crate) fn marked(&self, mark: &str) -> usize {
        self.units
            .values()
            .filter_map(|unit| unit.resolved.as_ref())
            .filter(|memo| memo.output.aliases.keys().any(|(_, name)| name == mark))
            .count()
    }

    /// How many units the last compile resolved afresh, rather than
    /// reusing what an earlier compile kept of them.
    #[cfg(test)]
    pub(crate) fn afresh(&self) -> usize {
        self.fresh.len()
    }

    /// How many resolutions of its units the last compile made, rather
    /// than reusing what an earlier compile kept.
    #[cfg(test)]
    pub(crate) const fn made(&self) -> usize {
        self.made
    }

    /// How many units hold a kept resolution.
    pub(crate) fn kept(&self) -> usize {
        self.units
            .values()
            .filter(|unit| unit.resolved.is_some())
            .count()
    }
}

impl Unit {
    /// The first of what `unit`, whose items' keys are `keys`, is that the
    /// kept unit isn't, by what it is (D1167.1).
    fn first_difference(
        &self,
        unit: &super::Unit,
        keys: &[Option<Option<rawr_runtime::item::Key>>],
        declared: Option<&Held>,
    ) -> Option<&'static str> {
        let items = declared.is_some_and(|declared| self.items.shares(declared))
            || self.items.holds(unit.parsed.items());
        let context = &unit.context;
        let parts = [
            (
                self.context.namespace == context.namespace,
                "the module its source is",
            ),
            (self.context.package == context.package, "its package"),
            (*self.keys == *keys, "its items' keys"),
            (self.blocks == unit.blocks, "the items its blocks declare"),
            (items, "its items"),
        ];
        parts
            .into_iter()
            .find_map(|(same, part)| (!same).then_some(part))
    }

    /// Whether the kept unit is the unit `context` names: its module of
    /// its package, whatever id its source has.
    fn is(&self, context: &Context) -> bool {
        self.context.namespace == context.namespace && self.context.package == context.package
    }

    /// The module the unit is, written out.
    fn module(&self) -> String {
        let namespace = &self.context.namespace;
        std::iter::once(namespace.package().as_str())
            .chain(namespace.modules().iter().map(ImmutableString::as_str))
            .collect::<Vec<_>>()
            .join("::")
    }

    pub(super) fn calls(&mut self) -> &mut Option<Memo<ResolvedQualifiedCalls>> {
        &mut self.calls
    }

    pub(super) fn owners(&mut self) -> &mut Option<Memo<PatternOwners>> {
        &mut self.owners
    }

    pub(super) fn resolved(&mut self) -> &mut Option<Memo<Resolved>> {
        &mut self.resolved
    }

    /// What each of its kept resolutions read.
    #[cfg(feature = "rust-import")]
    fn reads(&self) -> impl Iterator<Item = &Reads> {
        let calls = self.calls.as_ref().map(|memo| &memo.trace.reads);
        let owners = self.owners.as_ref().map(|memo| &memo.trace.reads);
        let resolved = self.resolved.as_ref().map(|memo| &memo.trace.reads);
        [calls, owners, resolved].into_iter().flatten()
    }
}

impl Resolver<'_> {
    /// What `resolve` gives for the unit `source`: what it gave when the
    /// unit's kept resolution in `memo` reads as it did and `fits` it, or
    /// what `rebind` makes of one that reads otherwise and that it can
    /// bind again; else what it gives now, which the unit keeps.
    pub(super) fn reused<T: Clone + Rebased>(
        &self,
        source: source::Id,
        memo: fn(&mut Unit) -> &mut Option<Memo<T>>,
        fits: impl FnOnce(&T) -> bool,
        rebind: impl FnOnce(&Memo<T>) -> Option<Memo<T>>,
        resolve: impl FnOnce() -> Result<T, Failure>,
    ) -> Result<T, Failure> {
        let Some(kept) = self.kept else {
            return resolve();
        };
        let identity;
        let module;
        let mut stale = None;
        let input = {
            let mut kept = kept.borrow_mut();
            let Resolutions {
                identities,
                units,
                fresh,
                misses,
                ..
            } = &mut *kept;
            let identities = identities
                .as_ref()
                .expect("refresh names the compile's sources before any resolution is kept");
            identity = identities.identity(source);
            let unit = units.get_mut(&identity);
            module = unit.as_ref().map(|unit| unit.module()).unwrap_or_default();
            match unit.map(memo) {
                Some(slot) if slot.is_some() => {
                    match slot.take().and_then(|found| found.rebased(identities)) {
                        None => "a source it read is gone".to_owned(),
                        Some(found) if !fits(&found.output) => {
                            *slot = Some(found);
                            "the names the blocks around it bind".to_owned()
                        }
                        Some(found) => match self.replayed(&found.trace) {
                            Ok(()) => {
                                let output = found.output.clone();
                                *slot = Some(found);
                                misses.borrow_mut().reused();
                                return Ok(output);
                            }
                            Err(changed) => {
                                let input = changed.to_string();
                                stale = Some(found);
                                input
                            }
                        },
                    }
                }
                _ => fresh
                    .get(&source)
                    .copied()
                    .unwrap_or("no resolution kept")
                    .to_owned(),
            }
        };
        // One whose reads find otherwise, which `rebind` binds again.
        if let Some(rebound) = stale.as_ref().and_then(rebind)
            && self.replayed(&rebound.trace).is_ok()
        {
            let output = rebound.output.clone();
            let mut kept = kept.borrow_mut();
            if let Some(unit) = kept.units.get_mut(&identity) {
                *memo(unit) = Some(rebound);
                unit.stamp = None;
            }
            kept.misses.borrow_mut().reused();
            return Ok(output);
        }
        kept.borrow_mut()
            .misses
            .borrow_mut()
            .missed(&input, &module);
        #[cfg(test)]
        {
            kept.borrow_mut().made += 1;
        }
        let (resolved, trace) = self.traced(resolve);
        let output = resolved?;
        let mut kept = kept.borrow_mut();
        let sources = kept.identities().sources().clone();
        if let Some(unit) = kept.units.get_mut(&identity) {
            *memo(unit) = Some(Memo {
                trace,
                output: output.clone(),
                sources,
            });
            unit.stamp = None;
        }
        Ok(output)
    }

    /// `found`, the kept resolution of the unit `context`, whose items are
    /// `parsed_items` at `slots`, with its module's `use`s bound again
    /// (D1167.2): what resolving it again gives, when the only reads of it
    /// that find otherwise list the names a module its globs read binds,
    /// or are reads binding its `use`s alone made, and each name whose
    /// binding that moves is one its text never writes, and no trait or
    /// alias. A name a glob binds that the unit never asks so keeps its
    /// resolution. `None` when it isn't so: the unit is resolved again.
    pub(super) fn rebound(
        &self,
        context: &Context,
        parsed_items: &[rawr_runtime::item::Parsed],
        slots: &[Option<super::Slot>],
        found: &Memo<Resolved>,
    ) -> Option<Memo<Resolved>> {
        let trace = &found.trace;
        let rest = &found.output.rest;
        if !self
            .tables
            .listing(&trace.reads, trace.stamped.as_ref(), rest)
            .ok()?
        {
            return None;
        }
        #[cfg(feature = "rust-import")]
        if let Some(capture) = self.native.as_deref()
            && capture.holds(&trace.roots).is_err()
        {
            return None;
        }
        // A glob in a block binds in the blocks' pass, which this doesn't
        // run again.
        let in_block = parsed_items.iter().any(|parsed| {
            matches!(parsed, rawr_runtime::item::Parsed::Use(used)
                if used.header.scope.is_some()
                    && matches!(used.tree, rawr_runtime::item::UseTree::Glob { .. }))
        });
        if in_block {
            return None;
        }
        let (bound, again) = self.traced(|| {
            self.resolve_unit_bindings(context, parsed_items)
                .map(|(uses, mut types, _)| {
                    for (name, target) in &found.output.entering {
                        if self.tables.declaration(&context.address(name)).is_none() {
                            types.insert(name.clone(), target.clone());
                        }
                    }
                    (uses, types)
                })
        });
        let (uses, types) = bound.ok()?;
        #[cfg(feature = "rust-import")]
        if again.miss.is_some() {
            return None;
        }
        // A type alias a `use` binds holds its target, which its binding
        // doesn't: one whose target moved is resolved again.
        let source = program::source::Id::from_index(context.source.index());
        let moved_alias = rawr_resolve::source_aliases(source, &types)
            .iter()
            .any(|(key, alias)| found.output.aliases.get(key) != Some(alias));
        if moved_alias {
            return None;
        }
        let text = self.evidence.get(context.source.index())?.text();
        let mut output = found.output.clone();
        let mut shells = output.shells.iter_mut();
        for (index, parsed) in parsed_items.iter().enumerate() {
            if slots.get(index)?.is_none() {
                continue;
            }
            let shell = shells.next()?;
            let (rawr_runtime::item::Parsed::Use(parsed), Some(now)) = (parsed, &uses[index])
            else {
                continue;
            };
            if parsed.header.scope.is_some() {
                continue;
            }
            let item::Kind::Use(was) = &mut shell.kind else {
                return None;
            };
            if *was == *now {
                continue;
            }
            if was.traits != now.traits || was.header != now.header || was.span != now.span {
                return None;
            }
            let held = moved(&was.bindings, &now.bindings)
                .iter()
                .all(|(name, bindings)| {
                    !writes(text, name) && bindings.iter().all(|binding| inert(name, binding))
                });
            if !held {
                return None;
            }
            *was = now.clone();
        }
        if output.root.is_some() {
            output.root = Some(types);
        }
        // What it read besides binding its `use`s, and what binding them
        // again read, each as it finds now.
        let reads = Reads::clone(rest).merged(again.reads);
        self.tables.hold(&reads, None).ok()?;
        Some(Memo {
            trace: Trace {
                stamped: self.tables.stamped(&reads),
                reads,
                written: trace.written.iter().cloned().chain(again.written).collect(),
                #[cfg(feature = "rust-import")]
                roots: trace.roots.clone().merged(again.roots),
                #[cfg(feature = "rust-import")]
                miss: trace.miss,
            },
            output,
            sources: found.sources.clone(),
        })
    }

    /// Every name a glob import of `segments` reaches from `context`
    /// (`Resolver::names_of_glob`): what a kept glob's names were while
    /// what they read is as it was.
    pub(super) fn glob_names(
        &self,
        context: &Context,
        segments: &[ImmutableString],
    ) -> Option<Vec<ImmutableString>> {
        let Some(kept) = self.kept else {
            return self.names_of_glob(context, segments);
        };
        let subject = format_args!("the glob {}", segments.join("::"));
        let key;
        {
            let mut kept = kept.borrow_mut();
            let kept = &mut *kept;
            let identities = kept
                .identities
                .as_ref()
                .expect("refresh names the compile's sources before any resolution is kept");
            key = (
                identities.identity(context.source),
                Box::from(segments),
                self.records_misses(),
            );
            let found = kept
                .earlier
                .remove(&key)
                .or_else(|| kept.globs.remove(&key))
                .map(|found| found.rebased(identities));
            match found {
                Some(None) => kept
                    .misses
                    .borrow_mut()
                    .missed(&"a source it read is gone", &subject),
                Some(Some(found)) => {
                    let changed = self
                        .replayed(&found.trace)
                        .err()
                        .map(|changed| changed.to_string());
                    let output = found.output.clone();
                    kept.globs.insert(key.clone(), found);
                    match changed {
                        None => {
                            kept.misses.borrow_mut().reused();
                            return output;
                        }
                        Some(changed) => kept.misses.borrow_mut().missed(&changed, &subject),
                    }
                }
                None => {}
            }
        }
        let (names, trace) = self.traced(|| self.names_of_glob(context, segments));
        let mut kept = kept.borrow_mut();
        let sources = kept.identities().sources().clone();
        kept.globs.insert(
            key,
            Memo {
                trace,
                output: names.clone(),
                sources,
            },
        );
        names
    }

    /// What `validate` gives for the re-export `export` at `address`:
    /// nothing, when the last compile found it valid and it reads as it did.
    pub(super) fn validated(
        &self,
        address: &Address,
        export: &Export,
        validate: impl FnOnce() -> Result<(), Failure>,
    ) -> Result<(), Failure> {
        let Some(kept) = self.kept else {
            return validate();
        };
        {
            let mut kept = kept.borrow_mut();
            let kept = &mut *kept;
            if let Some(valid) = kept
                .valid
                .remove(address)
                .and_then(|valid| valid.rebased(kept.identities()))
                && valid.output.is(export)
                && self.replayed(&valid.trace).is_ok()
            {
                kept.exports.insert(address.clone(), valid);
                return Ok(());
            }
        }
        let (validated, trace) = self.traced(validate);
        validated?;
        let mut kept = kept.borrow_mut();
        let sources = kept.identities().sources().clone();
        kept.exports.insert(
            address.clone(),
            Memo {
                trace,
                output: export.clone(),
                sources,
            },
        );
        Ok(())
    }

    /// What `resolve` gives, with what it read and did.
    pub(super) fn traced<T>(&self, resolve: impl FnOnce() -> T) -> (T, Trace) {
        #[cfg(feature = "rust-import")]
        let recorded = self
            .native
            .as_deref()
            .map(rawr_resolve::native::Capture::recorded);
        #[cfg(feature = "rust-import")]
        let (((output, reads), roots), written) = std_trait::writing(|| {
            let recorded = || self.tables.recorded(resolve);
            match self.native.as_deref() {
                Some(capture) => capture.asking(recorded),
                None => (recorded(), rawr_resolve::native::Roots::default()),
            }
        });
        #[cfg(not(feature = "rust-import"))]
        let ((output, reads), written) = std_trait::writing(|| self.tables.recorded(resolve));
        let trace = Trace {
            stamped: self.tables.stamped(&reads),
            reads,
            written,
            #[cfg(feature = "rust-import")]
            roots,
            #[cfg(feature = "rust-import")]
            miss: self
                .native
                .as_deref()
                .zip(recorded)
                .and_then(|(capture, recorded)| capture.since(recorded)),
        };
        (output, trace)
    }

    /// Whether `trace` reads as it did; it does again what it did then.
    /// Else the first read that finds otherwise.
    pub(super) fn replayed<'t>(&self, trace: &'t Trace) -> Result<(), Differs<'t>> {
        self.tables
            .hold(&trace.reads, trace.stamped.as_ref())
            .map_err(Differs::Table)?;
        #[cfg(feature = "rust-import")]
        if let Some(capture) = self.native.as_deref() {
            capture.holds(&trace.roots).map_err(Differs::Root)?;
        }
        for (name, definition) in &trace.written {
            std_trait::written(name, definition);
        }
        #[cfg(feature = "rust-import")]
        if let Some((capture, miss)) = self.native.as_deref().zip(trace.miss.as_ref()) {
            capture.replay(miss);
        }
        Ok(())
    }

    /// Whether a lookup that misses native code records it.
    #[cfg(feature = "rust-import")]
    const fn records_misses(&self) -> bool {
        self.native.is_some()
    }

    #[cfg(not(feature = "rust-import"))]
    const fn records_misses(&self) -> bool {
        false
    }
}

/// Each name whose bindings `was` and `now` hold otherwise, with each of
/// its bindings in either.
/// What the last passes read of a unit whose resolution gave `shells`
/// that another unit's items may hold once they are finished (#2698):
/// each item but for its functions' and its impls' functions' bodies,
/// written where no position or item number moves it; each trait whole
/// and where it is, as an impl in another unit takes its provided
/// functions as they are written; and each binding of its `use`s of a
/// std path, by which the passes name the std traits they declare. Each
/// source is written by its identity at its index in `names` (D1167.4).
/// No digest when it can't be written, which moves every unit's stamp.
/// Beside it, the types and the traits its items declare.
fn header(shells: &[item::Shell], names: std::rc::Rc<[Box<str>]>) -> Header {
    let mut declares = Vec::new();
    let mut traits = Vec::new();
    for shell in shells {
        match &shell.kind {
            item::Kind::Struct(declared) => declares.push(declared.definition),
            item::Kind::Enum(declared) => declares.push(declared.definition),
            item::Kind::Trait(declared) => traits.push(declared.name.text.clone()),
            item::Kind::Use(_) | item::Kind::Impl(_) | item::Kind::Function(_) => {}
        }
    }
    Header {
        digest: digest(shells, names),
        declares: declares.into(),
        traits: traits.into(),
    }
}

/// The digest of what [`header`] reads.
#[cfg(feature = "rust-import")]
fn digest(shells: &[item::Shell], names: std::rc::Rc<[Box<str>]>) -> Option<[u8; 32]> {
    use sha2::Digest as _;
    use std::fmt::Write as _;

    struct Written(sha2::Sha256);

    impl std::fmt::Write for Written {
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0.update(text.as_bytes());
            Ok(())
        }
    }

    let std_path = |qualified: &str| {
        let first = qualified.trim_start_matches("::").split("::").next();
        matches!(first, Some("std" | "core" | "alloc"))
    };
    let unplaced = rawr_runtime::types::position::Places::new(Vec::new());
    let mut written = Written(sha2::Sha256::new());
    let write = || -> std::fmt::Result {
        for shell in shells {
            match &shell.kind {
                item::Kind::Use(used) => {
                    let bindings = used
                        .bindings
                        .iter()
                        .filter(|binding| std_path(&binding.qualified));
                    for binding in bindings {
                        write!(written, "use|{}|{}|", binding.name.text, binding.qualified)?;
                    }
                }
                item::Kind::Trait(_) => write!(
                    written,
                    "trait|{:?}|{:?}|{:?}|{:?}|",
                    shell.key, shell.span, shell.facades, shell.kind
                )?,
                kind => {
                    let kind = bodiless(kind);
                    unplaced.writing(|| {
                        write!(
                            written,
                            "item|{:?}|{:?}|{kind:?}|",
                            shell.key, shell.facades
                        )
                    })?;
                }
            }
        }
        Ok(())
    };
    // A crate type is written by its path and its identity, and the facade
    // that owns it by its root: their shapes and proofs are the registry's,
    // and a registry that declares otherwise moves every unit's stamp
    // (`Every`), so writing them whole at each use only made the text grow
    // past the program's (#2736).
    let wrote = program::source::named(names, || {
        rawr_runtime::host::facade::Fingerprint::rooted(|| {
            rawr_runtime::host::type_def::briefly(|| rawr_runtime::item::unnumbered(write))
        })
    });
    wrote.ok()?;
    Some(written.0.finalize().into())
}

/// [`digest`] without rawr-import's writing of positions and ids: none.
#[cfg(not(feature = "rust-import"))]
fn digest(_: &[item::Shell], _: std::rc::Rc<[Box<str>]>) -> Option<[u8; 32]> {
    None
}

/// What a unit whose resolution gave `shells`, of the text `text`, may
/// move of the other units' as it joins a compile (#2698): every unit's
/// when it declares a trait, when one of its `use`s binds a std trait,
/// which the passes declare for the whole program by the names any unit's
/// `use`s bind, or when one of its facade traits has a std trait's name,
/// which the passes would declare in its place; else the units that
/// declare the types its impls are for, but for an impl at one of its own
/// types, or one whose trait's arguments name one of them, as
/// `Program::append_piece` admits (D1187.4), and every unit when its text
/// writes the name of a trait another declares. An impl for a type
/// parameter or any type no unit declares reaches every unit.
#[cfg(feature = "rust-import")]
fn reach(shells: &[item::Shell], text: &str) -> Reach {
    use rawr_runtime::resolved;
    let own = shells
        .iter()
        .filter_map(|shell| match &shell.kind {
            item::Kind::Struct(declared) => Some(declared.definition),
            item::Kind::Enum(declared) => Some(declared.definition),
            _ => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    let script = |ty: &resolved::Type| {
        let mut ty = ty;
        while let resolved::Type::Reference { target, .. } = ty {
            ty = target;
        }
        match ty {
            resolved::Type::Path(path) => match &path.target {
                resolved::Target::Script { definition, .. } => Some(*definition),
                _ => None,
            },
            _ => None,
        }
    };
    let mut owners = Vec::new();
    for shell in shells {
        for facade in shell.facades.iter() {
            let named_std = rawr_runtime::parser::parse_trait(facade).is_none_or(|parsed| {
                rawr_resolve::std_trait::anywhere(&parsed.name.text).is_some()
            });
            if named_std {
                return Reach::Every;
            }
        }
        match &shell.kind {
            item::Kind::Trait(_) => return Reach::Every,
            item::Kind::Use(used) => {
                let std_trait = used.bindings.iter().any(|binding| {
                    rawr_runtime::std_table::stable_trait(&binding.qualified).is_some()
                });
                if std_trait {
                    return Reach::Every;
                }
            }
            item::Kind::Impl(implementation) => {
                let arguments = match &implementation.trait_ {
                    Some(
                        item::TraitImpl::User { arguments, .. }
                        | item::TraitImpl::Native { arguments, .. },
                    ) => &arguments[..],
                    None => &[],
                };
                match script(&implementation.owner) {
                    Some(owner) if own.contains(&owner) => {}
                    Some(owner) => owners.push(owner),
                    None if arguments.iter().any(|argument| names(argument, &own)) => {}
                    None => return Reach::Every,
                }
            }
            item::Kind::Struct(_) | item::Kind::Enum(_) | item::Kind::Function(_) => {}
        }
    }
    let identifier = |character: char| character == '_' || character.is_alphanumeric();
    Reach::Units {
        owners: owners.into(),
        written: text
            .split(|character: char| !identifier(character))
            .filter(|word| !word.is_empty())
            .map(Box::from)
            .collect(),
    }
}

/// [`reach`] without rawr-import's writing of items: every unit's.
#[cfg(not(feature = "rust-import"))]
fn reach(_: &[item::Shell], _: &str) -> Reach {
    Reach::Every
}

/// Whether `ty` names one of the types `own` anywhere in it.
#[cfg(feature = "rust-import")]
fn names(
    ty: &rawr_runtime::resolved::Type,
    own: &std::collections::BTreeSet<rawr_runtime::type_def::Id>,
) -> bool {
    use rawr_runtime::resolved::{Argument, Target, Type};
    match ty {
        Type::Unit(_) => false,
        Type::Tuple { members, .. } => members.iter().any(|member| names(member, own)),
        Type::Reference { target, .. } => names(target, own),
        Type::Path(path) => {
            matches!(path.target, Target::Script { definition, .. } if own.contains(&definition))
                || path
                    .arguments
                    .iter()
                    .any(|argument| matches!(argument, Argument::Type(ty) if names(ty, own)))
        }
    }
}

/// `kind` but for its function's or its impl's functions' bodies, which
/// no other unit's items read, a constant's aside.
#[cfg(feature = "rust-import")]
fn bodiless(kind: &item::Kind) -> item::Kind {
    let bodiless = |function: &mut item::Function| {
        if !function.body.constant {
            function.body.syntax = rawr_runtime::item::BodySyntax::default();
        }
    };
    let mut kind = kind.clone();
    match &mut kind {
        item::Kind::Function(function) => bodiless(function),
        item::Kind::Impl(implementation) => {
            implementation.functions.iter_mut().for_each(bodiless);
        }
        _ => {}
    }
    kind
}

fn moved<'b>(
    was: &'b [item::Binding],
    now: &'b [item::Binding],
) -> BTreeMap<&'b ImmutableString, Vec<&'b item::Binding>> {
    let by_name = |bindings: &'b [item::Binding]| {
        let mut by = BTreeMap::<&ImmutableString, Vec<&item::Binding>>::new();
        for binding in bindings {
            by.entry(&binding.name.text).or_default().push(binding);
        }
        by
    };
    let (was, now) = (by_name(was), by_name(now));
    let mut moved = BTreeMap::<&ImmutableString, Vec<&item::Binding>>::new();
    for name in was.keys().chain(now.keys()) {
        if was.get(name) != now.get(name) {
            let bindings = was.get(name).into_iter().chain(now.get(name)).flatten();
            moved.entry(name).or_default().extend(bindings.copied());
        }
    }
    moved
}

/// Whether `text` writes `name` as an identifier, in code, a string or a
/// comment alike: what a unit's items, its bodies and the macros they call
/// may ask of its scope.
fn writes(text: &str, name: &str) -> bool {
    let identifier = |character: char| character == '_' || character.is_alphanumeric();
    text.match_indices(name).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(identifier)
            && !text[at + name.len()..]
                .chars()
                .next()
                .is_some_and(identifier)
    })
}

/// Whether `binding`, which binds `name`, binds no type alias, as a module's
/// aliases list each (`rawr_resolve::source_aliases`).
fn inert(name: &str, binding: &item::Binding) -> bool {
    match &binding.target {
        item::Import::Alias => false,
        item::Import::Module => rawr_resolve::renamed_std_type(&binding.qualified, name).is_none(),
        _ => true,
    }
}

impl<T: Rebased> Memo<T> {
    /// The memo with the current compile's ids, when each source it holds
    /// is one the current compile has (D1167.4).
    fn rebased(self, identities: &Identities) -> Option<Self> {
        let Some(rebase) = identities.rebase(&self.sources) else {
            return Some(self);
        };
        Some(Self {
            trace: self.trace.rebased(&rebase)?,
            output: self.output.rebased(&rebase)?,
            sources: identities.sources().clone(),
        })
    }
}

impl Trace {
    fn rebased(self, rebase: &Rebase) -> Option<Self> {
        Some(Self {
            reads: self.reads.rebased(rebase)?,
            #[cfg(feature = "rust-import")]
            miss: match self.miss {
                Some(miss) => Some(miss.at(rebase.program(miss.source())?)),
                None => None,
            },
            ..self
        })
    }
}

impl Rebased for Resolved {
    fn rebased(self, rebase: &Rebase) -> Option<Self> {
        Some(Self {
            sites: self
                .sites
                .into_iter()
                .map(|(source, span)| Some((rebase.source(source)?, span)))
                .collect::<Option<_>>()?,
            shells: self
                .shells
                .into_iter()
                .map(|shell| {
                    Some(item::Shell {
                        source: rebase.program(shell.source)?,
                        ..shell
                    })
                })
                .collect::<Option<_>>()?,
            aliases: self
                .aliases
                .into_iter()
                .map(|((source, name), alias)| Some(((rebase.program(source)?, name), alias)))
                .collect::<Option<_>>()?,
            around: self
                .around
                .into_iter()
                .map(|(source, names)| Some((rebase.source(source)?, names)))
                .collect::<Option<_>>()?,
            rest: std::sync::Arc::new(std::sync::Arc::unwrap_or_clone(self.rest).rebased(rebase)?),
            ..self
        })
    }
}

impl Rebased for ResolvedQualifiedCalls {
    fn rebased(self, rebase: &Rebase) -> Option<Self> {
        Some(Self {
            functions: self.functions.rebased(rebase)?,
            owners: self.owners.rebased(rebase)?,
            aliases: self.aliases.rebased(rebase)?,
            rust: self.rust.rebased(rebase)?,
            traits: self.traits.rebased(rebase)?,
        })
    }
}

#[cfg(all(test, feature = "rust-import"))]
mod tests {
    use super::Resolutions;
    use crate::resolution;
    use rawr_resolve::Program;
    use rawr_runtime::Engine;

    const MAIN: &str = r#"// rawr
mod paint;
mod shapes;

use paint::*;
use shapes::{area, Named};

fn main() {
    let circle = shapes::circle(2.0);
    println!("{} {}", area(&circle), circle.name());
    let _ = shade(Shade::Light);
}
"#;

    const SHAPES: &str = r#"// rawr
pub struct Circle {
    pub radius: f64,
}

pub trait Named {
    fn name(&self) -> String;
}

impl Named for Circle {
    fn name(&self) -> String {
        "circle".to_string()
    }
}

pub fn circle(radius: f64) -> Circle {
    Circle { radius }
}

pub fn area(circle: &Circle) -> f64 {
    circle.radius * circle.radius
}
"#;

    const PAINT: &str = r#"// rawr
use super::shapes::Circle;
pub use super::shapes::circle;

pub enum Shade {
    Light,
    Dark,
}

pub fn shade(shade: Shade) -> Shade {
    shade
}

pub fn outline(circle: &Circle) -> f64 {
    circle.radius
}
"#;

    /// The program of the files `shapes` and `paint` beside `MAIN`'s
    /// text `main`, resolved with what `kept` holds, and resolved afresh.
    fn resolved(
        engine: &Engine,
        kept: &mut Resolutions,
        (main, shapes, paint): (&str, &str, &str),
    ) -> (String, String) {
        resolved_files(
            engine,
            kept,
            &[
                ("main.rs", main),
                ("shapes.rs", shapes),
                ("paint.rs", paint),
            ],
        )
    }

    /// The program of `files`, each by its name in `src` beside the root
    /// `main.rs`, resolved with what `kept` holds, and resolved afresh.
    fn resolved_files(
        engine: &Engine,
        kept: &mut Resolutions,
        files: &[(&str, &str)],
    ) -> (String, String) {
        let (reused, fresh) = outcomes(engine, kept, files);
        let fresh = fresh.unwrap_or_else(|error| panic!("fresh resolution: {error}"));
        let reused = reused.unwrap_or_else(|error| panic!("kept resolution: {error}"));
        (reused, fresh)
    }

    /// [`resolved_files`], each program or the error that fails it.
    fn outcomes(
        engine: &Engine,
        kept: &mut Resolutions,
        files: &[(&str, &str)],
    ) -> (Result<String, String>, Result<String, String>) {
        let manifest = "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = std::iter::once(("/shapes/Cargo.toml".into(), manifest.into()))
            .chain(
                files
                    .iter()
                    .map(|(name, text)| (format!("/shapes/src/{name}").into(), (*text).into())),
            )
            .collect();
        let snapshot = crate::snapshot::Snapshot::new("/shapes/src/main.rs".into(), files).unwrap();
        let load = || {
            crate::Graph::load_snapshot(
                engine,
                &snapshot,
                &mut rawr_resolve::project::cargo::Answers::new(),
            )
            .unwrap()
        };
        let written = |resolved: Result<Program, resolution::Failure>| {
            resolved
                .map(|program| Program::written(&program))
                .map_err(|failure| format!("{:?}", failure.error))
        };
        let fresh = written(resolution::resolve(load(), engine.host_registry()));
        let reused = written(resolution::resolve_kept(
            load(),
            engine.host_registry(),
            None,
            kept,
        ));
        (reused, fresh)
    }

    /// Each unit's kept declaring's items, by the file of its source.
    fn declared_items(kept: &Resolutions) -> Vec<(String, super::declared::Items)> {
        kept.declarations
            .iter()
            .filter_map(|(identity, declared)| {
                Some((identity.to_string(), declared.items().items()?.clone()))
            })
            .collect()
    }

    /// A unit whose items are as they were declares from what the compile
    /// before kept of its declaring, as declaring it afresh does (D1152.2,
    /// #2698): when a module opened before it moves its source and its
    /// items' numbers, and another unit's text changes, as a growth
    /// round's opened modules do.
    #[test]
    fn a_kept_declaring_declares_as_fresh_when_a_module_opens_and_another_changes() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let (reused, fresh) = resolved(&engine, &mut kept, (MAIN, SHAPES, PAINT));
        assert_eq!(reused, fresh, "the first compile");
        let before = declared_items(&kept);
        let main = MAIN.replace("mod paint;", "mod added;\nmod paint;");
        let added = "// rawr\npub enum Tone {\n    Warm,\n    Cool,\n}\n\n\
            pub use super::shapes::Circle as Round;\n";
        let paint = PAINT.replace(
            "pub fn shade",
            "pub fn tint(tone: super::added::Tone) -> super::added::Tone {\n    tone\n}\n\n\
             pub fn shade",
        );
        let (reused, fresh) = resolved_files(
            &engine,
            &mut kept,
            &[
                ("main.rs", &main),
                ("added.rs", added),
                ("paint.rs", &paint),
                ("shapes.rs", SHAPES),
            ],
        );
        assert_eq!(reused, fresh, "a module opened and another changed");
        let after = declared_items(&kept);
        let shapes = |items: &[(String, super::declared::Items)]| {
            items
                .iter()
                .find(|(identity, _)| identity.contains("shapes.rs"))
                .map(|(_, items)| items.clone())
                .expect("the module shapes is declared")
        };
        assert!(
            std::sync::Arc::ptr_eq(&shapes(&before), &shapes(&after)),
            "the unchanged module's kept declaring is replayed"
        );
        let paint = |items: &[(String, super::declared::Items)]| {
            items
                .iter()
                .find(|(identity, _)| identity.contains("paint.rs"))
                .map(|(_, items)| items.clone())
                .expect("the module paint is declared")
        };
        assert!(
            !std::sync::Arc::ptr_eq(&paint(&before), &paint(&after)),
            "the changed module is declared afresh"
        );
    }

    /// `SHAPES` with an alias, which a unit's resolution binds.
    fn aliased() -> String {
        SHAPES.replace(
            "pub struct Circle",
            "pub type Radius = f64;\n\npub struct Circle",
        )
    }

    /// The program `MAIN` beside `shapes` and `PAINT`, whose manifest names
    /// the native roots `roots`, resolved with what `kept` holds, and
    /// resolved afresh.
    fn resolved_natively(
        engine: &Engine,
        kept: &mut Resolutions,
        shapes: &str,
        roots: &[&str],
    ) -> (String, String) {
        let manifest = "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = vec![
            ("/shapes/Cargo.toml".into(), manifest.into()),
            ("/shapes/src/main.rs".into(), MAIN.into()),
            ("/shapes/src/shapes.rs".into(), shapes.into()),
            ("/shapes/src/paint.rs".into(), PAINT.into()),
        ];
        let snapshot = crate::snapshot::Snapshot::new("/shapes/src/main.rs".into(), files).unwrap();
        let load = || {
            crate::Graph::load_snapshot(
                engine,
                &snapshot,
                &mut rawr_resolve::project::cargo::Answers::new(),
            )
            .unwrap()
        };
        let roots = roots
            .iter()
            .map(|root| rawr_runtime::ImmutableString::from(*root))
            .collect::<Vec<_>>();
        let capture = || {
            rawr_resolve::native::Capture::new(
                roots.iter(),
                &mut rawr_runtime::host::TestImportAllocation::default(),
            )
            .unwrap()
        };
        let fresh = resolution::resolve_captured(load(), engine.host_registry(), capture())
            .unwrap_or_else(|failure| panic!("fresh resolution: {:?}", failure.error));
        let reused =
            resolution::resolve_kept(load(), engine.host_registry(), Some(capture()), kept)
                .unwrap_or_else(|failure| panic!("kept resolution: {:?}", failure.error));
        (Program::written(&reused), Program::written(&fresh))
    }

    /// A native root the manifest adds that no unit asked about keeps
    /// every unit's resolution, which is the fresh one (D1167.2, #2698).
    #[test]
    fn a_native_root_no_unit_asks_keeps_every_unit_resolution() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let shapes = aliased();
        let (reused, fresh) = resolved_natively(&engine, &mut kept, &shapes, &["first"]);
        assert_eq!(reused, fresh, "the first compile");
        let (reused, fresh) = resolved_natively(&engine, &mut kept, &shapes, &["first", "unasked"]);
        assert_eq!(reused, fresh, "a compile with a root no unit asks");
        let marked = mark(&mut kept);
        let (reused, _) =
            resolved_natively(&engine, &mut kept, &shapes, &["first", "other", "unasked"]);
        assert_eq!(
            reused.matches(MARK).count(),
            marked,
            "every unit's resolution is reused"
        );
    }

    /// A resolution that asked a root misses once the manifest answers it
    /// otherwise, and holds while it answers the same (D1167.2).
    #[test]
    fn an_asked_native_root_holds_while_its_answer_does() {
        use rawr_resolve::native::Capture;
        use rawr_runtime::ImmutableString;

        let capture = |roots: &[&str]| {
            let roots = roots
                .iter()
                .map(|root| ImmutableString::from(*root))
                .collect::<Vec<_>>();
            Capture::new(
                roots.iter(),
                &mut rawr_runtime::host::TestImportAllocation::default(),
            )
            .unwrap()
        };
        let source = rawr_runtime::program::source::Id::from_index(0);
        let first = capture(&["serde"]);
        let (declared, roots) = first.asking(|| first.at(source).declared_root("serde"));
        assert!(declared, "the manifest names serde");
        assert!(capture(&["serde", "other"]).holds(&roots).is_ok());
        assert_eq!(
            capture(&["other"])
                .holds(&roots)
                .err()
                .map(ImmutableString::as_str),
            Some("serde"),
            "a manifest without serde answers it otherwise"
        );
    }

    /// `MAIN`, `SHAPES` and `PAINT`, each unit with an alias its
    /// resolution binds, so `mark` marks each.
    fn each_aliased() -> (String, String, String) {
        let main = MAIN.replace("fn main()", "type Size = f64;\n\nfn main()");
        let paint = PAINT.replace("pub enum Shade", "pub type Tone = u8;\n\npub enum Shade");
        (main, aliased(), paint)
    }

    /// A save that changes nothing reuses every unit's resolution, which
    /// is the fresh one (#2698).
    #[test]
    fn an_unchanged_save_keeps_every_unit_resolution() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let (main, shapes, paint) = each_aliased();
        let files = (main.as_str(), shapes.as_str(), paint.as_str());
        for save in 0..2 {
            let (reused, fresh) = resolved(&engine, &mut kept, files);
            assert_eq!(reused, fresh, "save {save}");
        }
        let marked = mark(&mut kept);
        assert_eq!(marked, 3, "each unit's resolution binds an alias");
        let (reused, _) = resolved(&engine, &mut kept, files);
        assert_eq!(
            reused.matches(MARK).count(),
            marked,
            "every unit's resolution is reused"
        );
    }

    /// A `use` a module adds, which a glob of the module from outside it
    /// never asks, keeps the resolution of the unit that globs it; each
    /// resolution is the fresh one (D1167.2, #2698).
    #[test]
    fn a_use_edit_keeps_each_unit_whose_asked_names_answer_the_same() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let (main, shapes, paint) = each_aliased();
        // Private `use`s of the module the root globs, which the glob
        // never binds there, above its items, which move down (D1167.2).
        let used = paint.replacen("// rawr\n", "// rawr\nuse super::shapes::Named;\n", 1);
        let more = used.replacen("// rawr\n", "// rawr\nuse super::shapes::area;\n", 1);
        for (save, paint) in [&paint, &used, &more].into_iter().enumerate() {
            let files = (main.as_str(), shapes.as_str(), paint.as_str());
            let (reused, fresh) = resolved(&engine, &mut kept, files);
            assert_eq!(reused, fresh, "save {save}");
        }
        let marked = mark(&mut kept);
        let files = (main.as_str(), shapes.as_str(), used.as_str());
        let (reused, _) = resolved(&engine, &mut kept, files);
        assert_eq!(
            reused.matches(MARK).count(),
            marked - 1,
            "only the edited module's resolution misses"
        );
    }

    /// A `use` added above an alias moves it down, and keeps the
    /// resolution of the root, which reads the alias through its glob;
    /// each resolution is the fresh one (D1167.2, #2698).
    #[test]
    fn a_use_above_an_alias_keeps_the_units_that_read_it() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let (main, shapes, paint) = each_aliased();
        let moved = paint.replace(
            "pub type Tone",
            "use super::shapes::Named;\n\npub type Tone",
        );
        for (save, paint) in [&paint, &moved, &paint].into_iter().enumerate() {
            let files = (main.as_str(), shapes.as_str(), paint.as_str());
            let (reused, fresh) = resolved(&engine, &mut kept, files);
            assert_eq!(reused, fresh, "save {save}");
        }
        let root = kept
            .units
            .values()
            .find(|unit| unit.context.namespace.modules().is_empty())
            .and_then(|unit| unit.resolved.as_ref())
            .expect("the root's resolution is kept");
        assert!(
            root.trace.reads.names(&["paint"], "Tone"),
            "the root reads `Tone` through its glob of `paint`"
        );
        let marked = mark(&mut kept);
        let files = (main.as_str(), shapes.as_str(), moved.as_str());
        let (reused, _) = resolved(&engine, &mut kept, files);
        assert_eq!(
            reused.matches(MARK).count(),
            marked - 1,
            "only the edited module's resolution misses"
        );
    }

    /// `MAIN`, `SHAPES` and `PAINT` with a module `canvas` that globs
    /// `paint` too and writes only `outline` of it, each unit with an
    /// alias its resolution binds (`each_aliased`), and `paint` as `paint`
    /// gives it.
    fn with_canvas(paint: &str) -> Vec<(&'static str, String)> {
        let (main, shapes, _) = each_aliased();
        let main = main.replace("mod paint;", "mod canvas;\nmod paint;");
        let canvas = "// rawr\nuse super::paint::*;\nuse super::shapes::Circle;\n\n\
                      pub type Hue = u8;\n\n\
                      pub fn fill(circle: &Circle) -> f64 {\n    outline(circle)\n}\n";
        vec![
            ("main.rs", main),
            ("shapes.rs", shapes),
            ("paint.rs", paint.to_owned()),
            ("canvas.rs", canvas.to_owned()),
        ]
    }

    /// The modules whose kept resolution binds `MARK`: those reused since
    /// `mark`.
    fn marked_modules(kept: &Resolutions) -> Vec<String> {
        kept.units
            .values()
            .filter(|unit| {
                unit.resolved
                    .as_ref()
                    .is_some_and(|memo| memo.output.aliases.keys().any(|(_, name)| name == MARK))
            })
            .map(super::Unit::module)
            .collect()
    }

    /// The program of `files` resolved with what `kept` holds, and afresh.
    fn saved(
        engine: &Engine,
        kept: &mut Resolutions,
        files: &[(&str, String)],
    ) -> (String, String) {
        let files = files
            .iter()
            .map(|(name, text)| (*name, text.as_str()))
            .collect::<Vec<_>>();
        resolved_files(engine, kept, &files)
    }

    /// [`saved`] for each of `saves` in turn, each the same.
    fn saved_each(engine: &Engine, kept: &mut Resolutions, saves: &[&Vec<(&str, String)>]) {
        for (save, files) in saves.iter().enumerate() {
            let (reused, fresh) = saved(engine, kept, files);
            assert_eq!(reused, fresh, "save {save}");
        }
    }

    /// A name a module adds, which each unit that globs the module binds
    /// and none writes, keeps each such unit's resolution: its glob is
    /// bound again and binds the new name, as resolving it afresh does
    /// (D1167.2, #2698).
    #[test]
    fn a_name_a_glob_binds_that_no_unit_writes_keeps_each_unit_that_globs_it() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let (_, _, paint) = each_aliased();
        let tinted = paint.replace(
            "pub fn outline",
            "pub fn tint() -> u8 {\n    1\n}\n\npub fn outline",
        );
        let (base, added) = (with_canvas(&paint), with_canvas(&tinted));
        saved_each(&engine, &mut kept, &[&base, &added, &base]);
        mark(&mut kept);
        saved(&engine, &mut kept, &added);
        assert_eq!(
            marked_modules(&kept),
            ["shapes::canvas", "shapes", "shapes::shapes"],
            "only the edited module's resolution misses"
        );
    }

    /// A name whose binding a module changes misses the resolution of each
    /// unit that globs the module and writes the name, and keeps each that
    /// globs it and doesn't; each resolution is the fresh one (D1167.2,
    /// #2698).
    #[test]
    fn a_globbed_names_new_binding_misses_only_the_units_that_write_it() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let (_, _, paint) = each_aliased();
        // `shade` names `shapes::area` now.
        let reexported = paint.replace(
            "pub fn shade(shade: Shade) -> Shade {\n    shade\n}",
            "pub use super::shapes::area as shade;",
        );
        assert_ne!(reexported, paint);
        let (base, changed) = (with_canvas(&paint), with_canvas(&reexported));
        saved_each(&engine, &mut kept, &[&base, &changed, &base]);
        mark(&mut kept);
        saved(&engine, &mut kept, &changed);
        assert_eq!(
            marked_modules(&kept),
            ["shapes::canvas", "shapes::shapes"],
            "the root, which calls `shade`, and the edited module miss"
        );
    }

    /// A type alias a module's items declare holds its target, which each
    /// unit that globs the module binds whether it writes the alias or
    /// not: a new target is the one each such unit's resolution holds, as
    /// resolving it afresh does (D1167.2, #2698).
    #[test]
    fn a_globbed_aliass_new_target_is_each_globbing_units() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let (_, _, paint) = each_aliased();
        let wider = paint.replace("pub type Tone = u8;", "pub type Tone = u16;");
        assert_ne!(wider, paint);
        let (base, changed) = (with_canvas(&paint), with_canvas(&wider));
        saved_each(&engine, &mut kept, &[&base, &changed, &base]);
    }

    /// An alias holds its target's places as they lie from the alias, and
    /// an error in its target still points at the target's line and
    /// column in its source (D1167.2).
    #[test]
    fn an_error_in_an_alias_target_points_at_its_place() {
        let engine = Engine::new();
        let (main, shapes, paint) = each_aliased();
        let paint = paint.replace(
            "pub type Tone = u8;",
            "use super::shapes::Named;\n\npub type Tone = Missing;",
        );
        let manifest = "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = [
            ("/shapes/Cargo.toml", manifest),
            ("/shapes/src/main.rs", main.as_str()),
            ("/shapes/src/shapes.rs", shapes.as_str()),
            ("/shapes/src/paint.rs", paint.as_str()),
        ]
        .into_iter()
        .map(|(path, text)| (path.into(), text.into()))
        .collect();
        let snapshot = crate::snapshot::Snapshot::new("/shapes/src/main.rs".into(), files).unwrap();
        let graph = crate::Graph::load_snapshot(
            &engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        let Err(failure) = resolution::resolve(graph, engine.host_registry()) else {
            panic!("`Missing` names no type");
        };
        let (line, text) = paint
            .lines()
            .enumerate()
            .find(|(_, text)| text.contains("Missing"))
            .expect("the alias names `Missing`");
        let start = failure.error.primary_span().start();
        assert_eq!(
            (start.line(), start.position()),
            (
                Some(line + 1),
                text.find("Missing").map(|column| column + 1)
            ),
            "the error points at `Missing` where paint.rs writes it"
        );
    }

    /// A module opened before others moves their sources' places in the
    /// load order, and keeps each of their resolutions, which are the
    /// fresh ones (D1167.4, #2698).
    #[test]
    fn a_module_opened_before_others_keeps_their_resolutions() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let (main, shapes, paint) = each_aliased();
        let opened = main.replace("mod paint;", "mod brush;\nmod paint;");
        let brush = "// rawr\npub type Bristle = u8;\n";
        let before = [
            ("main.rs", main.as_str()),
            ("shapes.rs", shapes.as_str()),
            ("paint.rs", paint.as_str()),
        ];
        let after = [
            ("main.rs", opened.as_str()),
            ("brush.rs", brush),
            ("shapes.rs", shapes.as_str()),
            ("paint.rs", paint.as_str()),
        ];
        for (save, files) in [&before[..], &after[..], &before[..]]
            .into_iter()
            .enumerate()
        {
            let (reused, fresh) = resolved_files(&engine, &mut kept, files);
            assert_eq!(reused, fresh, "save {save}");
        }
        let marked = mark(&mut kept);
        let (reused, _) = resolved_files(&engine, &mut kept, &after);
        assert_eq!(
            reused.matches(MARK).count(),
            marked - 1,
            "only the root, which opens the module, misses"
        );
    }

    /// The read each kept validation of a re-export holds besides its own
    /// once marked (`tables::Reads::mark`), so a compile after shows which
    /// validations were reused: a name no crate has.
    const EXPORT_MARK: &str = "kept mark";

    /// Mark each re-export's validation the last compile kept.
    fn mark_exports(kept: &mut Resolutions) {
        assert!(
            !kept.exports.is_empty(),
            "the compile validated a re-export"
        );
        for memo in kept.exports.values_mut() {
            memo.trace.reads.mark(EXPORT_MARK);
        }
    }

    /// Each re-export of the module `modules` the last compile validated,
    /// by its name, with whether its validation was the one kept since
    /// [`mark_exports`].
    fn exports_kept(kept: &Resolutions, modules: &[&str]) -> Vec<(String, bool)> {
        kept.exports
            .iter()
            .filter(|(address, _)| {
                address
                    .modules
                    .iter()
                    .map(rawr_runtime::ImmutableString::as_str)
                    .eq(modules.iter().copied())
            })
            .map(|(address, memo)| {
                (
                    address.name.to_string(),
                    memo.trace.reads.marked(EXPORT_MARK),
                )
            })
            .collect()
    }

    /// A re-export whose target's reach moves is validated again, and the
    /// others' validations are kept; a target that no longer reaches as
    /// far as its re-export fails it as rustc's E0364 does, as resolving
    /// afresh does (D1167.2, #2698).
    #[test]
    fn a_reexports_target_whose_reach_moves_is_validated_again() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let crate_wide = PAINT.replace(
            "pub use super::shapes::circle;",
            "pub(crate) use super::shapes::circle;\npub use super::shapes::area;",
        );
        assert_ne!(crate_wide, PAINT);
        let narrowed = SHAPES.replace("pub fn circle", "pub(crate) fn circle");
        assert_ne!(narrowed, SHAPES);
        let base = (MAIN, SHAPES, crate_wide.as_str());
        for save in 0..2 {
            let (reused, fresh) = resolved(&engine, &mut kept, base);
            assert_eq!(reused, fresh, "save {save}");
        }
        mark_exports(&mut kept);
        let (reused, fresh) = resolved(&engine, &mut kept, (MAIN, &narrowed, &crate_wide));
        assert_eq!(reused, fresh, "the narrowed target");
        assert_eq!(
            exports_kept(&kept, &["paint"]),
            [("area".to_owned(), true), ("circle".to_owned(), false)],
            "only the re-export of the narrowed target is validated again"
        );
        let public = [
            ("main.rs", MAIN),
            ("shapes.rs", SHAPES),
            ("paint.rs", PAINT),
        ];
        let (reused, fresh) = outcomes(&engine, &mut kept, &public);
        assert_eq!(reused, fresh, "the public target");
        assert!(reused.is_ok(), "a public target re-exports");
        let narrowed = [
            ("main.rs", MAIN),
            ("shapes.rs", narrowed.as_str()),
            ("paint.rs", PAINT),
        ];
        let (reused, fresh) = outcomes(&engine, &mut kept, &narrowed);
        assert_eq!(reused, fresh, "the narrowed target");
        assert!(
            reused.as_ref().is_err_and(|error| error.contains("E0364")),
            "a crate-wide target fails its public re-export: {reused:?}"
        );
    }

    /// A module opened before others moves their sources' ids, and keeps
    /// the validation of each re-export it can't affect, which every kept
    /// result reads through the one rebase from the compile before
    /// (D1167.4, #2698).
    #[test]
    fn a_module_opened_before_others_keeps_their_reexports_validation() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let (main, shapes, paint) = each_aliased();
        let opened = main.replace("mod paint;", "mod brush;\nmod paint;");
        let brush = "// rawr\npub use super::shapes::Circle as Bristle;\n";
        let before = [
            ("main.rs", main.as_str()),
            ("shapes.rs", shapes.as_str()),
            ("paint.rs", paint.as_str()),
        ];
        let after = [
            ("main.rs", opened.as_str()),
            ("brush.rs", brush),
            ("shapes.rs", shapes.as_str()),
            ("paint.rs", paint.as_str()),
        ];
        for (save, files) in [&before[..], &before[..]].into_iter().enumerate() {
            let (reused, fresh) = resolved_files(&engine, &mut kept, files);
            assert_eq!(reused, fresh, "save {save}");
        }
        mark_exports(&mut kept);
        let (reused, fresh) = resolved_files(&engine, &mut kept, &after);
        assert_eq!(reused, fresh, "the save that opens `brush`");
        assert_eq!(
            exports_kept(&kept, &["paint"]),
            [("circle".to_owned(), true)],
            "`paint`'s re-export keeps its validation"
        );
        assert_eq!(
            exports_kept(&kept, &["brush"]),
            [("Bristle".to_owned(), false)],
            "the opened module's re-export is validated"
        );
    }

    /// A save that opens crate code from source, as the load opens a
    /// crate type the program first uses beside its records' seeds
    /// (D1187.5), keeps each program unit's resolution and each program
    /// re-export's validation, and resolves as afresh (D1167.2, #2698).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_save_that_opens_crate_code_keeps_the_programs_validated_reexports() {
        use crate::crate_source::{keep_in, program_item, program_items, Cause};
        use rawr_runtime::ImmutableString;

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/graph-tests")
            .join(format!("crate-code-opens-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let main = "// rawr\nmod paint;\nmod shapes;\n\nuse paint::*;\n\n\
                    type Size = f64;\n\n\
                    fn helper() -> (i32, i32) { parts::shapes::twice(1) }\n\n\
                    fn main() {\n    let round: Round = circle(2.0);\n    \
                    let size: Size = round.radius;\n    println!(\"{size} {:?}\", helper());\n}\n";
        let shapes = "// rawr\npub type Radius = f64;\n\n\
                      pub struct Circle {\n    pub radius: Radius,\n}\n\n\
                      pub fn circle(radius: f64) -> Circle {\n    Circle { radius }\n}\n";
        let paint = "// rawr\npub use super::shapes::circle;\n\
                     pub use super::shapes::Circle as Round;\n\npub type Tone = u8;\n";
        let files = [
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
                 [dependencies]\nparts = { path = \"parts\" }\n\n[workspace]\n",
            ),
            ("src/main.rs", main),
            ("src/shapes.rs", shapes),
            ("src/paint.rs", paint),
            (
                "parts/Cargo.toml",
                "[package]\nname = \"parts\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("parts/src/lib.rs", "pub mod row;\npub mod shapes;\n"),
            (
                "parts/src/row.rs",
                "pub fn stretch<T: Clone>(value: T) -> (T, T, T) {\n    \
                 (value.clone(), value.clone(), value)\n}\n",
            ),
            (
                "parts/src/shapes.rs",
                "pub fn twice<T: Clone>(value: T) -> (T, T) { (value.clone(), value) }\n",
            ),
        ];
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let root = std::fs::canonicalize(root).unwrap();
        let entry = root.join("src/main.rs");
        let rawr = rawr_location::rawr_directory_here(&root);
        let helper = program_item(&entry, main, main.find("twice").unwrap()).unwrap();
        let items = program_items([(entry.as_path(), main)].into_iter());
        let twice = (
            ["parts", "shapes"].map(ImmutableString::from).into(),
            "parts|shapes|twice".to_owned(),
        );
        let stretch = (
            ["parts", "row"].map(ImmutableString::from).into(),
            "parts|row|stretch".to_owned(),
        );
        // The crate's modules are native, and its generic functions run
        // from source once a seed names them.
        let mut engine = Engine::new();
        let abi = rawr_runtime::host::facade::Abi::new(1).unwrap();
        let mut parts = rawr_runtime::host::facade::Builder::new("parts", abi).unwrap();
        for module in ["row", "shapes"] {
            parts.module(module).unwrap();
        }
        engine
            .register_host_facade(parts.finish().unwrap())
            .unwrap();
        let resolve = |kept: &mut Resolutions| {
            let mut answers = rawr_resolve::project::cargo::Answers::new();
            let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
            let graph = crate::Graph::load(&engine, &target, &mut answers).unwrap();
            let mut allocation = rawr_runtime::host::TestImportAllocation::default();
            let native = graph.native_capture(&mut allocation).unwrap();
            let program =
                resolution::resolve_kept(graph, engine.host_registry(), Some(native), kept)
                    .unwrap_or_else(|failure| panic!("resolution: {:?}", failure.error));
            Program::written(&program)
        };
        // One compiler's kept results are compared with a fresh compile's,
        // and another's are marked, which shows what it reused.
        let (mut kept, mut marked) = (Resolutions::new(), Resolutions::new());
        assert!(keep_in(
            &rawr,
            &items,
            &Cause::Item(helper.clone()),
            std::slice::from_ref(&twice)
        ));
        let mut before = String::new();
        for save in 0..2 {
            before = resolve(&mut Resolutions::new());
            assert_eq!(resolve(&mut kept), before, "save {save}");
            resolve(&mut marked);
        }
        let declares_stretch = |written: &str| written.contains("text: \"stretch\"");
        assert!(!declares_stretch(&before), "no load opened `stretch` yet");
        mark(&mut marked);
        mark_exports(&mut marked);
        assert!(keep_in(
            &rawr,
            &items,
            &Cause::Item(helper),
            &[twice, stretch]
        ));
        let fresh = resolve(&mut Resolutions::new());
        let reused = resolve(&mut kept);
        resolve(&mut marked);
        let _ = std::fs::remove_dir_all(&root);
        assert!(declares_stretch(&fresh), "the save opened `stretch`");
        assert_eq!(reused, fresh, "the save that opens `stretch`");
        let modules = marked_modules(&marked);
        for module in ["app::paint", "app::shapes"] {
            assert!(
                modules.iter().any(|marked| marked == module),
                "{module}'s resolution is kept: {modules:?}"
            );
        }
        assert_eq!(
            exports_kept(&marked, &["paint"]),
            [("Round".to_owned(), true), ("circle".to_owned(), true)],
            "each of the program's re-exports keeps its validation"
        );
    }

    /// A native crate's program, whose root rawr reads only for its `mod`
    /// declarations, keeps each unit's resolution for its next compile, as
    /// a marked program does: Veere's check resolved every unit again in
    /// each round (#2904).
    #[test]
    fn a_native_roots_units_are_kept_for_the_next_compile() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/graph-tests")
            .join(format!("native-root-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
            ),
            (
                "src/main.rs",
                "mod paint;\n\nfn main() {\n    let _ = paint::helper();\n}\n",
            ),
            (
                "src/paint.rs",
                "// rawr\npub struct Tone(pub u8);\n\npub fn helper() -> Tone {\n    Tone(1)\n}\n",
            ),
        ];
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let engine = Engine::new();
        let resolve = |kept: &mut Resolutions| {
            let mut answers = rawr_resolve::project::cargo::Answers::new();
            let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
            let graph = crate::Graph::load(&engine, &target, &mut answers).unwrap();
            resolution::resolve_kept(graph, engine.host_registry(), None, kept)
                .unwrap_or_else(|failure| panic!("resolution: {:?}", failure.error));
            kept.made()
        };
        let mut kept = Resolutions::new();
        let first = resolve(&mut kept);
        let again = resolve(&mut kept);
        let _ = std::fs::remove_dir_all(&root);
        assert!(first > 0, "the first compile resolves each unit");
        assert_eq!(again, 0, "the next compile reuses each unit's resolution");
    }

    #[test]
    fn a_reused_resolution_is_the_fresh_one_after_each_edit() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        // A field and a line above the item after it: the other units'
        // resolutions are reused.
        let field = SHAPES
            .replace(
                "    pub radius: f64,\n",
                "    pub radius: f64,\n    seen: bool,\n",
            )
            .replace("Circle { radius }", "Circle { radius, seen: false }");
        // A function the root's glob reaches: the root reads it.
        let added = PAINT.replace(
            "pub fn outline",
            "pub fn tint(shade: Shade) -> Shade {\n    shade\n}\n\npub fn outline",
        );
        // A renamed function, and its use in the root.
        let renamed = field.replace("pub fn area", "pub fn size");
        let main = MAIN
            .replace("{area, Named}", "{size, Named}")
            .replace("area(&circle)", "size(&circle)");
        let saves = [
            (MAIN, SHAPES, PAINT),
            (MAIN, SHAPES, PAINT),
            (MAIN, field.as_str(), PAINT),
            (MAIN, field.as_str(), added.as_str()),
            (main.as_str(), renamed.as_str(), added.as_str()),
            (MAIN, SHAPES, PAINT),
        ];
        for (save, files) in saves.into_iter().enumerate() {
            let (reused, fresh) = resolved(&engine, &mut kept, files);
            assert_eq!(reused, fresh, "save {save}");
        }
    }

    /// The name each kept resolution of a unit binds besides its own, so a
    /// program resolved after shows which resolutions were reused.
    const MARK: &str = "KeptMark";

    /// Bind `MARK` in each kept resolution of a unit, as an alias it binds:
    /// how many it marked.
    fn mark(kept: &mut Resolutions) -> usize {
        let mut marked = 0;
        for unit in kept.units.values_mut() {
            let Some(memo) = unit.resolved.as_mut() else {
                continue;
            };
            let found = memo
                .output
                .aliases
                .iter()
                .next()
                .map(|((source, _), alias)| (*source, alias.clone()));
            if let Some((source, alias)) = found {
                memo.output.aliases.insert((source, MARK.into()), alias);
                marked += 1;
            }
        }
        assert!(marked > 0, "some unit's resolution binds an alias");
        marked
    }

    /// A crate-source module's path from `crate` names its own crate's
    /// module, never the program root's binding of that name: the
    /// resolution of a crate-source module whose `use crate::row::Row;`
    /// names its crate's `row` reads nothing of the root's `row`, which
    /// M1's `use iced::widget::{row, ..}` binds (D1167.6).
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_crate_source_path_from_crate_never_reads_the_programs_root() {
        use crate::crate_source::{keep_in, program_item, program_items, Cause};
        use rawr_runtime::ImmutableString;

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/graph-tests")
            .join(format!("crate-source-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let main = "// rawr\nfn helper() -> (i32, i32) { parts::shapes::twice(1) }\n\
                    fn main() { println!(\"{:?}\", helper()); }\n";
        let files = [
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
                 [dependencies]\nparts = { path = \"parts\" }\n\n[workspace]\n",
            ),
            ("src/main.rs", main),
            (
                "parts/Cargo.toml",
                "[package]\nname = \"parts\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("parts/src/lib.rs", "pub mod row;\npub mod shapes;\n"),
            ("parts/src/row.rs", "pub struct Row;\n"),
            (
                "parts/src/shapes.rs",
                "use crate::row::Row;\n\
                 pub fn twice<T: Clone>(value: T) -> (T, T) { let _ = Row; (value.clone(), value) }\n",
            ),
        ];
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let root = std::fs::canonicalize(root).unwrap();
        let entry = root.join("src/main.rs");
        // A check found that `helper`'s call runs `twice` from source.
        let rawr = rawr_location::rawr_directory_here(&root);
        let helper = program_item(&entry, main, main.find("twice").unwrap()).unwrap();
        let shapes = ["parts", "shapes"].map(ImmutableString::from);
        assert!(keep_in(
            &rawr,
            &program_items([(entry.as_path(), main)].into_iter()),
            &Cause::Item(helper),
            &[(shapes.into(), "parts|shapes|twice".to_owned())],
        ));
        // The crate's concrete items are native, as its facade declares.
        let mut engine = Engine::new();
        let abi = rawr_runtime::host::facade::Abi::new(1).unwrap();
        let mut parts = rawr_runtime::host::facade::Builder::new("parts", abi).unwrap();
        parts.module("row").unwrap();
        parts.module("shapes").unwrap();
        parts.type_::<()>("row::Row", &[], &[]).unwrap();
        engine
            .register_host_facade(parts.finish().unwrap())
            .unwrap();
        let mut kept = Resolutions::new();
        let resolve = |kept: &mut Resolutions| {
            let mut answers = rawr_resolve::project::cargo::Answers::new();
            let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
            let graph = crate::Graph::load(&engine, &target, &mut answers).unwrap();
            let mut allocation = rawr_runtime::host::TestImportAllocation::default();
            let native = graph.native_capture(&mut allocation).unwrap();
            resolution::resolve_kept(graph, engine.host_registry(), Some(native), kept)
                .unwrap_or_else(|failure| panic!("kept resolution: {:?}", failure.error));
        };
        resolve(&mut kept);
        let crate_source = kept
            .units
            .values_mut()
            .find(|unit| {
                unit.context
                    .namespace
                    .modules()
                    .first()
                    .is_some_and(|module| rawr_runtime::naming::is_name(module))
            })
            .expect("the program holds `shapes` as a crate-source module");
        let resolved = crate_source
            .resolved
            .as_ref()
            .expect("its resolution is kept");
        assert!(
            !resolved.trace.reads.names(&[], "row"),
            "the crate-source module reads nothing of the root's `row`"
        );
    }

    /// A crate-source module's `use super::*;` reads its crate's parent
    /// module, never the program root (D1167.6): the resolution of a
    /// crate-source module that globs its parent lists nothing of the
    /// root's names, which change when the program's `use`s do, and
    /// finds the parent's item through the glob.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_crate_source_glob_of_super_never_reads_the_programs_root() {
        use crate::crate_source::{keep_in, program_item, program_items, Cause};
        use rawr_runtime::ImmutableString;

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/graph-tests")
            .join(format!("crate-source-glob-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let main = "// rawr\nfn helper() -> (i32, i32) { parts::shapes::inner::twice(1) }\n\
                    fn main() { println!(\"{:?}\", helper()); }\n";
        let files = [
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
                 [dependencies]\nparts = { path = \"parts\" }\n\n[workspace]\n",
            ),
            ("src/main.rs", main),
            (
                "parts/Cargo.toml",
                "[package]\nname = \"parts\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("parts/src/lib.rs", "pub mod shapes;\n"),
            (
                "parts/src/shapes.rs",
                "pub mod inner;\npub fn base<T: Clone>(value: T) -> T { value }\n",
            ),
            (
                "parts/src/shapes/inner.rs",
                "use super::*;\n\
                 pub fn twice<T: Clone>(value: T) -> (T, T) { (base(value.clone()), value) }\n",
            ),
        ];
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let root = std::fs::canonicalize(root).unwrap();
        let entry = root.join("src/main.rs");
        // A check found that `helper`'s call runs `twice` from source, and
        // `twice` runs `base` from source.
        let rawr = rawr_location::rawr_directory_here(&root);
        let helper = program_item(&entry, main, main.find("twice").unwrap()).unwrap();
        let shapes = ["parts", "shapes"].map(ImmutableString::from);
        let inner = ["parts", "shapes", "inner"].map(ImmutableString::from);
        assert!(keep_in(
            &rawr,
            &program_items([(entry.as_path(), main)].into_iter()),
            &Cause::Item(helper),
            &[
                (inner.into(), "parts|shapes|inner|twice".to_owned()),
                (shapes.into(), "parts|shapes|base".to_owned()),
            ],
        ));
        let mut engine = Engine::new();
        let abi = rawr_runtime::host::facade::Abi::new(1).unwrap();
        let mut parts = rawr_runtime::host::facade::Builder::new("parts", abi).unwrap();
        for module in ["shapes", "shapes::inner"] {
            parts.module(module).unwrap();
        }
        engine
            .register_host_facade(parts.finish().unwrap())
            .unwrap();
        let mut kept = Resolutions::new();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph = crate::Graph::load(&engine, &target, &mut answers).unwrap();
        let mut allocation = rawr_runtime::host::TestImportAllocation::default();
        let native = graph.native_capture(&mut allocation).unwrap();
        resolution::resolve_kept(graph, engine.host_registry(), Some(native), &mut kept)
            .unwrap_or_else(|failure| panic!("kept resolution: {:?}", failure.error));
        let (module, inner) = kept
            .units
            .iter()
            .find_map(|(_, unit)| match unit.context.namespace.modules() {
                [module] if module.ends_with("__inner") => Some((module.clone(), unit)),
                _ => None,
            })
            .expect("the program holds `inner` as a crate-source module");
        let parent = module.trim_end_matches("__inner");
        let resolved = inner.resolved.as_ref().expect("its resolution is kept");
        assert!(
            !resolved.trace.reads.lists(&[]),
            "the crate-source module lists nothing of the program root"
        );
        assert!(
            resolved.trace.reads.lists(&[parent]),
            "its glob lists its crate's parent module"
        );
    }

    /// A path through a `use` of its own crate's module that a
    /// crate-source module writes through `super`, `crate` or `self` finds
    /// that `use` (`Resolver::path_import`): the module's address starts
    /// after the program's `crate`, never at it.
    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_crate_source_path_through_its_parents_use_finds_the_use() {
        use crate::crate_source::{keep_in, program_item, program_items, Cause};
        use rawr_runtime::ImmutableString;

        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/graph-tests")
            .join(format!("crate-source-use-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let main = "// rawr\nfn helper() -> (i32, i32) { parts::shapes::inner::twice(1) }\n\
                    fn main() { println!(\"{:?}\", helper()); }\n";
        let files = [
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
                 [dependencies]\nparts = { path = \"parts\" }\n\n[workspace]\n",
            ),
            ("src/main.rs", main),
            (
                "parts/Cargo.toml",
                "[package]\nname = \"parts\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
            ),
            ("parts/src/lib.rs", "pub mod shapes;\n"),
            (
                "parts/src/shapes.rs",
                "pub mod inner;\nuse self::base as again;\n\
                 pub fn base<T: Clone>(value: T) -> T { value }\n",
            ),
            (
                "parts/src/shapes/inner.rs",
                "use super::again;\n\
                 pub fn twice<T: Clone>(value: T) -> (T, T) { (again(value.clone()), value) }\n",
            ),
        ];
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let root = std::fs::canonicalize(root).unwrap();
        let entry = root.join("src/main.rs");
        // A check found that `helper`'s call runs `twice` from source, and
        // `twice` runs `base` from source.
        let rawr = rawr_location::rawr_directory_here(&root);
        let helper = program_item(&entry, main, main.find("twice").unwrap()).unwrap();
        let shapes = ["parts", "shapes"].map(ImmutableString::from);
        let inner = ["parts", "shapes", "inner"].map(ImmutableString::from);
        assert!(keep_in(
            &rawr,
            &program_items([(entry.as_path(), main)].into_iter()),
            &Cause::Item(helper),
            &[
                (inner.into(), "parts|shapes|inner|twice".to_owned()),
                (shapes.into(), "parts|shapes|base".to_owned()),
            ],
        ));
        let mut engine = Engine::new();
        let abi = rawr_runtime::host::facade::Abi::new(1).unwrap();
        let mut parts = rawr_runtime::host::facade::Builder::new("parts", abi).unwrap();
        for module in ["shapes", "shapes::inner"] {
            parts.module(module).unwrap();
        }
        engine
            .register_host_facade(parts.finish().unwrap())
            .unwrap();
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph = crate::Graph::load(&engine, &target, &mut answers).unwrap();
        let mut allocation = rawr_runtime::host::TestImportAllocation::default();
        let native = graph.native_capture(&mut allocation).unwrap();
        let resolver = resolution::Resolver::new(graph, engine.host_registry(), Some(native), None)
            .unwrap_or_else(|failure| panic!("resolver: {:?}", failure.error));
        let inner = resolver
            .units
            .iter()
            .find(|unit| {
                matches!(unit.context.namespace.modules(),
                    [module] if module.ends_with("__inner"))
            })
            .expect("the program holds `inner` as a crate-source module");
        let path = ["super", "again"].map(ImmutableString::from);
        let import = resolver
            .path_import(&inner.context, &path)
            .expect("`super::again` is the parent's `use`");
        assert_eq!(
            import
                .path
                .iter()
                .map(ImmutableString::as_str)
                .collect::<Vec<_>>(),
            ["self", "base"]
        );
    }

    /// An empty facade at `root`.
    fn facade(root: &str) -> rawr_runtime::host::facade::Definition {
        rawr_runtime::host::facade::Builder::new(
            root,
            rawr_runtime::host::facade::Abi::new(1).unwrap(),
        )
        .unwrap()
        .finish()
        .unwrap()
    }

    #[test]
    fn a_kept_resolution_reads_what_the_registry_declares_not_what_it_admits() {
        use rawr_runtime::host::{self, structural};
        let structure = facade("structure");
        let owner = host::facade::Dependency::new(
            &host::path::Path::parse("structure").unwrap(),
            structure.fingerprint().clone(),
        );
        let mut engine = Engine::new();
        engine.register_host_facade(structure).unwrap();
        let mut kept = Resolutions::new();
        let shapes = aliased();
        let files = (MAIN, shapes.as_str(), PAINT);
        resolved(&engine, &mut kept, files);
        // An adapter the registry admits declares no name a unit reads.
        mark(&mut kept);
        let adapter = structural::Definition::new(
            owner,
            "structure::Cell".into(),
            [12; 32],
            [13; 32],
            [14; 32],
            0,
            [15; 32],
            structural::Kind::Field { copy: true },
        );
        engine
            .host_registry_mut()
            .admit_structural(adapter, &mut host::TestImportAllocation::default())
            .unwrap();
        let (reused, _) = resolved(&engine, &mut kept, files);
        assert!(
            reused.contains(MARK),
            "an admitted adapter keeps each unit's resolution"
        );
        // A facade it installs declares names a unit may read.
        mark(&mut kept);
        engine.register_host_facade(facade("other")).unwrap();
        let (reused, fresh) = resolved(&engine, &mut kept, files);
        assert!(
            !reused.contains(MARK),
            "an installed facade resolves each unit again"
        );
        assert_eq!(reused, fresh);
    }

    /// The program of `MAIN`'s text `main` beside `shapes` and `paint`,
    /// resolved with what `kept` holds.
    fn kept_program(
        engine: &Engine,
        kept: &mut Resolutions,
        (main, shapes, paint): (&str, &str, &str),
    ) -> Program {
        kept_program_of(
            engine,
            kept,
            &[
                ("main.rs", main),
                ("shapes.rs", shapes),
                ("paint.rs", paint),
            ],
        )
    }

    /// The program of `files`, each by its name in `src` beside the root
    /// `main.rs`, resolved with what `kept` holds.
    fn kept_program_of(engine: &Engine, kept: &mut Resolutions, files: &[(&str, &str)]) -> Program {
        let manifest = "[package]\nname = \"shapes\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        let files = std::iter::once(("/shapes/Cargo.toml".into(), manifest.into()))
            .chain(
                files
                    .iter()
                    .map(|(name, text)| (format!("/shapes/src/{name}").into(), (*text).into())),
            )
            .collect();
        let snapshot = crate::snapshot::Snapshot::new("/shapes/src/main.rs".into(), files).unwrap();
        let graph = crate::Graph::load_snapshot(
            engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        resolution::resolve_kept(graph, engine.host_registry(), None, kept)
            .unwrap_or_else(|failure| panic!("kept resolution: {:?}", failure.error))
    }

    /// Each module's resolution stamp in the program of `MAIN`'s text
    /// `main` beside `shapes` and `paint`, resolved with what `kept`
    /// holds, by the module's file.
    fn stamps(
        engine: &Engine,
        kept: &mut Resolutions,
        files: (&str, &str, &str),
    ) -> std::collections::BTreeMap<&'static str, rawr_resolve::stamp::Stamp> {
        let program = kept_program(engine, kept, files);
        stamps_of(&program, &["main.rs", "shapes.rs", "paint.rs"])
    }

    /// Each resolution stamp of `program`'s modules of `files`, by file.
    fn stamps_of(
        program: &Program,
        files: &[&'static str],
    ) -> std::collections::BTreeMap<&'static str, rawr_resolve::stamp::Stamp> {
        files
            .iter()
            .copied()
            .map(|file| {
                let script = program
                    .scripts()
                    .iter()
                    .find(|script| {
                        program
                            .source()
                            .identity_at(script.source())
                            .ends_with(file)
                    })
                    .expect("each module is a script");
                let stamp = program
                    .resolution(script.source())
                    .expect("a kept resolution stamps each unit");
                (file, stamp)
            })
            .collect()
    }

    /// A unit's stamp holds while its resolutions are reused, an edit to
    /// one function's body moves its own unit's alone, and an edit to a
    /// trait, which an impl in another unit reads as the last passes
    /// finish it, moves every unit's (#2698).
    #[test]
    fn a_units_stamp_moves_when_what_the_program_holds_of_it_may_have() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let first = stamps(&engine, &mut kept, (MAIN, SHAPES, PAINT));
        let again = stamps(&engine, &mut kept, (MAIN, SHAPES, PAINT));
        assert_eq!(again, first, "an unchanged save keeps every stamp");
        let body = PAINT.replace("    circle.radius\n", "    circle.radius * 2.0\n");
        let edited = stamps(&engine, &mut kept, (MAIN, SHAPES, &body));
        assert_ne!(
            edited["paint.rs"], again["paint.rs"],
            "the edited unit's moves"
        );
        assert_eq!(edited["main.rs"], again["main.rs"], "the root's holds");
        assert_eq!(
            edited["shapes.rs"], again["shapes.rs"],
            "the other module's holds"
        );
        let provided = SHAPES.replace(
            "    fn name(&self) -> String;\n",
            "    fn name(&self) -> String;\n    fn loud(&self) -> String {\n        self.name()\n    }\n",
        );
        let traited = stamps(&engine, &mut kept, (MAIN, &provided, &body));
        for file in ["main.rs", "shapes.rs", "paint.rs"] {
            assert_ne!(traited[file], edited[file], "{file}'s stamp moves");
        }
    }

    /// A module of a type with its own impl and a function, as a save
    /// that opens a crate module brings: it declares no trait, names no
    /// other module's, binds no std trait and has no impl for another
    /// module's type.
    const GAUGE: &str = r#"// rawr
pub struct Gauge {
    pub level: f64,
}

impl Gauge {
    pub fn full() -> Self {
        Gauge { level: 1.0 }
    }
}

pub fn level(gauge: &Gauge) -> f64 {
    gauge.level
}
"#;

    /// The files of `MAIN`'s program, `gauge.rs` among them when it joins.
    fn joined<'f>(gauge: Option<&'f str>, main: &'f str) -> Vec<(&'f str, &'f str)> {
        let mut files = vec![
            ("main.rs", main),
            ("shapes.rs", SHAPES),
            ("paint.rs", PAINT),
        ];
        files.extend(gauge.map(|gauge| ("gauge.rs", gauge)));
        files
    }

    /// A module that joins a compile moves its own stamp and the root's,
    /// and keeps those of the modules none of its items may reach, so the
    /// interface keeps what it read of them; it is the interface built
    /// afresh (#2698).
    #[test]
    fn a_joining_module_keeps_the_stamps_of_the_modules_it_cant_reach() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let mut interfaces = rawr_lower::fixtures::Interfaces::default();
        let main = MAIN.replace("mod shapes;\n", "mod shapes;\nmod gauge;\n");
        let files = ["main.rs", "shapes.rs", "paint.rs"];
        let program = kept_program_of(&engine, &mut kept, &joined(None, MAIN));
        let before = stamps_of(&program, &files);
        interfaces.interface(&engine, &program);
        let program = kept_program_of(&engine, &mut kept, &joined(Some(GAUGE), &main));
        let after = stamps_of(&program, &files);
        assert_eq!(after["shapes.rs"], before["shapes.rs"], "shapes' holds");
        assert_eq!(after["paint.rs"], before["paint.rs"], "paint's holds");
        assert_ne!(after["main.rs"], before["main.rs"], "the root's moves");
        let (reused, fresh, _) = interfaces.interface(&engine, &program);
        assert_eq!(reused, fresh, "the interface is the one built afresh");
        let mut kept_sources = interfaces
            .kept()
            .iter()
            .map(|identity| identity.rsplit('/').next().unwrap_or_default().to_owned())
            .collect::<Vec<_>>();
        kept_sources.sort_unstable();
        assert_eq!(kept_sources, ["paint.rs", "shapes.rs"]);
        // The program resolved afresh holds what the kept one does.
        let (reused, fresh) = resolved_files(&engine, &mut kept, &joined(Some(GAUGE), &main));
        assert_eq!(reused, fresh);
    }

    /// A module that joins with an impl for a type another declares moves
    /// that module's stamp, and one whose items name a trait another
    /// declares moves every module's (#2698).
    #[test]
    fn a_joining_module_moves_the_stamps_of_the_modules_it_reaches() {
        let engine = Engine::new();
        let main = MAIN.replace("mod shapes;\n", "mod shapes;\nmod gauge;\n");
        let files = ["main.rs", "shapes.rs", "paint.rs"];
        let joins = |gauge: &str| {
            let mut kept = Resolutions::new();
            let program = kept_program_of(&engine, &mut kept, &joined(None, MAIN));
            let before = stamps_of(&program, &files);
            let program = kept_program_of(&engine, &mut kept, &joined(Some(gauge), &main));
            let after = stamps_of(&program, &files);
            let (reused, fresh) = resolved_files(&engine, &mut kept, &joined(Some(gauge), &main));
            assert_eq!(reused, fresh);
            files
                .iter()
                .filter(|file| after[*file] != before[*file])
                .copied()
                .collect::<Vec<_>>()
        };
        let inherent = format!(
            "{GAUGE}\nimpl super::shapes::Circle {{\n    pub fn gauge(&self) -> Gauge {{\n        Gauge {{ level: self.radius }}\n    }}\n}}\n"
        );
        assert_eq!(joins(&inherent), ["main.rs", "shapes.rs"]);
        let named = format!(
            "{GAUGE}\nimpl super::shapes::Named for Gauge {{\n    fn name(&self) -> String {{\n        \"gauge\".to_string()\n    }}\n}}\n"
        );
        assert_eq!(joins(&named), ["main.rs", "shapes.rs", "paint.rs"]);
    }

    /// A save's interface walks again only the sources whose resolution
    /// stamp or text moved and those that asked a name a declaration that
    /// moved declares, and it is the interface built afresh (#2698): an
    /// edit to one body walks its source alone, and a `use` that binds one
    /// more name walks the sources that write the name.
    #[test]
    fn a_saves_interface_walks_again_only_the_sources_it_moved() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let mut interfaces = rawr_lower::fixtures::Interfaces::default();
        let mut save = |files| {
            let program = kept_program(&engine, &mut kept, files);
            let (reused, fresh, rewalked) = interfaces.interface(&engine, &program);
            assert_eq!(reused, fresh, "the interface is the one built afresh");
            let mut files = rewalked
                .iter()
                .map(|identity| identity.rsplit('/').next().unwrap_or_default().to_owned())
                .collect::<Vec<_>>();
            files.sort_unstable();
            files
        };
        save((MAIN, SHAPES, PAINT));
        assert_eq!(save((MAIN, SHAPES, PAINT)), Vec::<String>::new());
        let body = PAINT.replace("    circle.radius\n", "    circle.radius * 2.0\n");
        assert_eq!(save((MAIN, SHAPES, &body)), ["paint.rs"]);
        // A name no other module writes, which the root's glob of the
        // module binds: the root's resolution moves, `shapes`' holds.
        let used = body.replace(
            "pub use super::shapes::circle;\n",
            "pub use super::shapes::circle;\npub use super::shapes::Circle as Round;\n",
        );
        assert_eq!(save((MAIN, SHAPES, &used)), ["main.rs", "paint.rs"]);
        // A name `shapes` writes too.
        let area = used.replace(
            "pub use super::shapes::circle;\n",
            "pub use super::shapes::circle;\npub use super::shapes::area;\n",
        );
        assert_eq!(
            save((MAIN, SHAPES, &area)),
            ["main.rs", "paint.rs", "shapes.rs"]
        );
    }

    /// The inline modules of one file are each a source of their own, of
    /// one identity, its file (#2698): a save that changes nothing keeps
    /// what the interface read of each, never what it read of another of
    /// its file, so it walks none again, as iced's crate sources with
    /// inline modules, such as `allocation.rs`, walked again each build.
    #[test]
    fn a_saves_interface_keeps_each_inline_module_of_a_file() {
        let engine = Engine::new();
        let mut kept = Resolutions::new();
        let mut interfaces = rawr_lower::fixtures::Interfaces::default();
        let shapes = format!(
            "{SHAPES}\npub mod inner {{\n    pub fn depth() -> f64 {{\n        1.0\n    }}\n}}\n\n\
             pub mod outer {{\n    pub fn width() -> f64 {{\n        2.0\n    }}\n}}\n"
        );
        let mut save = || {
            let program = kept_program(&engine, &mut kept, (MAIN, &shapes, PAINT));
            let (reused, fresh, rewalked) = interfaces.interface(&engine, &program);
            assert_eq!(reused, fresh, "the interface is the one built afresh");
            let of_shapes = (0..program.source().len())
                .filter(|index| {
                    program
                        .source()
                        .identity_at(rawr_runtime::program::source::Id::from_index(*index))
                        .ends_with("shapes.rs")
                })
                .count();
            (rewalked, of_shapes)
        };
        let _ = save();
        let (rewalked, of_shapes) = save();
        assert_eq!(of_shapes, 3, "`shapes.rs` and its two inline modules");
        assert_eq!(rewalked, Vec::<String>::new());
    }

    /// The program of `MAIN`'s text `main` beside `shapes` and `paint`,
    /// resolved with what `kept` holds, each module of `crates` held as a
    /// crate's source module is, and what its interface, built from what
    /// `interfaces` kept, walked again, by file. The interface is the one
    /// built afresh, each walk's lookups among it.
    fn walked_again(
        engine: &Engine,
        kept: (&mut Resolutions, &mut rawr_lower::fixtures::Interfaces),
        (main, shapes, paint): (&str, &str, &str),
        crates: &[&str],
    ) -> Vec<String> {
        let files = [
            ("main.rs", main),
            ("shapes.rs", shapes),
            ("paint.rs", paint),
        ];
        walked_again_of(engine, kept, &files, crates)
    }

    /// [`walked_again`] of the program of `files`, each by its name in
    /// `src` beside the root `main.rs`.
    fn walked_again_of(
        engine: &Engine,
        (kept, interfaces): (&mut Resolutions, &mut rawr_lower::fixtures::Interfaces),
        files: &[(&str, &str)],
        crates: &[&str],
    ) -> Vec<String> {
        let program = kept_program_of(engine, kept, files).renamed_scripts(|script| {
            let namespace = script.namespace();
            let [module] = namespace.modules() else {
                return None;
            };
            crates.contains(&module.as_str()).then(|| {
                rawr_resolve::Namespace::from_parts(
                    namespace.package().clone(),
                    Box::new([format!("__rawr_crate__{module}").into()]),
                )
            })
        });
        let (reused, fresh, rewalked) = interfaces.interface(engine, &program);
        assert_eq!(reused, fresh, "the interface is the one built afresh");
        let mut files = rewalked
            .iter()
            .map(|identity| identity.rsplit('/').next().unwrap_or_default().to_owned())
            .collect::<Vec<_>>();
        files.sort_unstable();
        files
    }

    /// A `use` of the app's that binds another crate name walks again the
    /// app's sources that ask either name, never a crate-source module's
    /// walk that asks it, which never reaches a declaration the app owns
    /// (#2698).
    #[test]
    fn an_apps_use_walks_again_only_the_walks_that_may_reach_it() {
        let engine = Engine::new();
        let mut kept = (
            Resolutions::new(),
            rawr_lower::fixtures::Interfaces::default(),
        );
        let mut save = |main: &str| {
            walked_again(
                &engine,
                (&mut kept.0, &mut kept.1),
                (main, SHAPES, PAINT),
                &["shapes"],
            )
        };
        save(MAIN);
        assert_eq!(save(MAIN), Vec::<String>::new());
        // `shapes` declares and asks `area` and `circle`; `paint`, the
        // app's, asks `circle`.
        let circle = MAIN
            .replace("use shapes::{area, Named};", "use shapes::{circle, Named};")
            .replace("area(&circle)", "circle.radius");
        assert_eq!(save(&circle), ["main.rs", "paint.rs"]);
        assert_eq!(save(MAIN), ["main.rs", "paint.rs"]);
    }

    /// A name a crate-source module's walk asked that no declaration
    /// declared walks it again once another crate-source module binds
    /// it, and never once the app does (#2698).
    #[test]
    fn a_binding_a_crate_source_module_gains_walks_again_what_asked_its_name() {
        let engine = Engine::new();
        let mut kept = (
            Resolutions::new(),
            rawr_lower::fixtures::Interfaces::default(),
        );
        let crates = ["shapes", "paint"];
        // Each module asks `measure`, a local alone.
        let shapes = SHAPES.replace(
            "    circle.radius * circle.radius\n",
            "    let measure = circle.radius * circle.radius;\n    measure\n",
        );
        let paint = PAINT.replace(
            "    circle.radius\n",
            "    let measure = circle.radius;\n    measure\n",
        );
        let mut save = |files: (&str, &str, &str)| {
            walked_again(&engine, (&mut kept.0, &mut kept.1), files, &crates)
        };
        save((MAIN, &shapes, &paint));
        assert_eq!(save((MAIN, &shapes, &paint)), Vec::<String>::new());
        let main = MAIN.replace(
            "use shapes::{area, Named};",
            "use shapes::{area, Named};\nuse shapes::area as measure;",
        );
        assert_eq!(save((&main, &shapes, &paint)), ["main.rs"]);
        // `paint` binds, after its items, a name no module asked, then
        // `measure`, which `shapes`, whose resolution holds, asked and
        // found nothing of.
        let bound = |name: &str| format!("{paint}use super::shapes::Circle as {name};\n");
        assert_eq!(save((&main, &shapes, &bound("gauge"))), ["paint.rs"]);
        assert_eq!(
            save((&main, &shapes, &bound("measure"))),
            ["main.rs", "paint.rs", "shapes.rs"]
        );
    }

    /// A module that joins a save's compile declaring only names no other
    /// module wrote walks itself and the root that declares it, and keeps
    /// every other module's walk, a crate-source module's too: a walk
    /// holds while what it reached, and the names it asked, hold
    /// (#2698). The interface is the one built afresh.
    #[test]
    fn a_joining_module_of_new_names_keeps_the_other_modules_walks() {
        let engine = Engine::new();
        let main = MAIN.replace("mod shapes;\n", "mod shapes;\nmod gauge;\n");
        // `shapes` as the app's module, then as a crate's source module.
        for crates in [&[][..], &["shapes"][..]] {
            let mut kept = (
                Resolutions::new(),
                rawr_lower::fixtures::Interfaces::default(),
            );
            let mut save = |gauge: Option<&str>, main: &str| {
                walked_again_of(
                    &engine,
                    (&mut kept.0, &mut kept.1),
                    &joined(gauge, main),
                    crates,
                )
            };
            save(None, MAIN);
            assert_eq!(save(None, MAIN), Vec::<String>::new());
            assert_eq!(save(Some(GAUGE), &main), ["gauge.rs", "main.rs"]);
            assert_eq!(save(Some(GAUGE), &main), Vec::<String>::new());
        }
    }

    /// A module that joins declaring names other modules' walks asked
    /// grows those walks by what its declarations reach rather than
    /// walking them again (#2698): `paint` asks `level`, which the joining
    /// `gauge` declares as a function of its own that `paint`'s local
    /// name never reaches, and `full`, which `Gauge::full` declares as a
    /// member any call reaches. A crate-source module's walk, which never
    /// reaches a declaration the app owns, holds. Each interface is the
    /// one built afresh.
    #[test]
    fn a_joining_module_grows_the_walks_that_asked_a_name_it_declares() {
        let engine = Engine::new();
        let mut kept = (
            Resolutions::new(),
            rawr_lower::fixtures::Interfaces::default(),
        );
        let main = MAIN.replace("mod shapes;\n", "mod shapes;\nmod gauge;\n");
        // Each module asks `level`, a local alone.
        let shapes = SHAPES.replace(
            "    circle.radius * circle.radius\n",
            "    let level = circle.radius * circle.radius;\n    level\n",
        );
        let paint = PAINT.replace(
            "    circle.radius\n",
            "    let level = circle.radius;\n    let full = level;\n    full\n",
        );
        let mut save = |gauge: Option<&str>, main: &str| {
            let files = [
                ("main.rs", main),
                ("shapes.rs", shapes.as_str()),
                ("paint.rs", paint.as_str()),
            ];
            let files = files
                .into_iter()
                .chain(gauge.map(|gauge| ("gauge.rs", gauge)));
            walked_again_of(
                &engine,
                (&mut kept.0, &mut kept.1),
                &files.collect::<Vec<_>>(),
                &["shapes"],
            )
        };
        save(None, MAIN);
        assert_eq!(save(None, MAIN), Vec::<String>::new());
        assert_eq!(save(Some(GAUGE), &main), ["gauge.rs", "main.rs"]);
        assert_eq!(save(Some(GAUGE), &main), Vec::<String>::new());
    }

    /// The program of `MAIN`, `shapes` and `paint`, each of the two asking
    /// `full`, a local alone, when `asking` names it, saved without
    /// `gauge` twice and then with it joining: which sources its last
    /// interface walked again, how many walks it grew, how many sets of
    /// new declarations it walked the closure of, and how many walks its
    /// sums read whole. `gauge` declares `Gauge::full`, a member any call
    /// reaches. Each interface is the one built afresh.
    fn joining_full(asking: &[&str]) -> (Vec<String>, (usize, usize), usize) {
        let engine = Engine::new();
        let mut kept = (
            Resolutions::new(),
            rawr_lower::fixtures::Interfaces::default(),
        );
        let main = MAIN.replace("mod shapes;\n", "mod shapes;\nmod gauge;\n");
        let shapes = if asking.contains(&"shapes") {
            SHAPES.replace(
                "    circle.radius * circle.radius\n",
                "    let full = circle.radius * circle.radius;\n    full\n",
            )
        } else {
            SHAPES.to_owned()
        };
        let paint = if asking.contains(&"paint") {
            PAINT.replace(
                "    circle.radius\n",
                "    let full = circle.radius;\n    full\n",
            )
        } else {
            PAINT.to_owned()
        };
        let mut save = |gauge: Option<&str>, main: &str| {
            let files = [
                ("main.rs", main),
                ("shapes.rs", shapes.as_str()),
                ("paint.rs", paint.as_str()),
            ];
            let files = files
                .into_iter()
                .chain(gauge.map(|gauge| ("gauge.rs", gauge)));
            walked_again_of(
                &engine,
                (&mut kept.0, &mut kept.1),
                &files.collect::<Vec<_>>(),
                &[],
            )
        };
        save(None, MAIN);
        save(None, MAIN);
        let walked = save(Some(GAUGE), &main);
        (walked, kept.1.grown(), kept.1.summed())
    }

    /// Two walks that see the same new declaration when a module joins
    /// share what it reaches, walked once (#2698): `paint` and `shapes`
    /// each ask `full`, which the joining `gauge` declares.
    #[test]
    fn walks_that_see_the_same_joining_declaration_walk_what_it_reaches_once() {
        let (walked, (grown, closures), _) = joining_full(&["paint", "shapes"]);
        assert_eq!(walked, ["gauge.rs", "main.rs"]);
        assert_eq!(grown, 2, "`paint`'s and `shapes`' walks grow");
        assert_eq!(closures, 1, "what `Gauge::full` reaches is walked once");
    }

    /// A walk that grows when a module joins reads what it read and what
    /// it added, not its whole walk again (#2698): `paint` asks `full`,
    /// which the joining `gauge` declares, and only the walks walked
    /// again are read whole.
    #[test]
    fn a_grown_walk_reads_what_it_read_and_what_it_added() {
        let (walked, (grown, _), summed) = joining_full(&["paint"]);
        assert_eq!(walked, ["gauge.rs", "main.rs"]);
        assert_eq!(grown, 1, "`paint`'s walk grows");
        assert_eq!(
            summed,
            walked.len(),
            "only the walks walked again are read whole"
        );
    }

    /// A declaration that writes a name only a joining module declares
    /// grows the walks that reach it rather than moving (#2698): `paint`'s
    /// `topped!` writes `Gauge::full`, which no declaration declares until
    /// `gauge` joins, and `paint`'s walk reaches the macro by its name
    /// alone. The walk grows by `Gauge` and `full` and is not walked
    /// again, and each interface is the one built afresh.
    #[test]
    fn a_declaration_that_writes_a_name_a_joining_module_declares_grows_the_walks_that_reach_it() {
        let engine = Engine::new();
        let mut kept = (
            Resolutions::new(),
            rawr_lower::fixtures::Interfaces::default(),
        );
        let main = MAIN.replace("mod shapes;\n", "mod shapes;\nmod gauge;\n");
        let paint = format!(
            "{}#[allow(unused_macros)]\nmacro_rules! topped {{\n    () => {{\n        Gauge::full()\n    }};\n}}\n",
            PAINT.replace(
                "    circle.radius\n",
                "    let topped = circle.radius;\n    topped\n",
            )
        );
        let mut save = |gauge: Option<&str>, main: &str| {
            let files = [
                ("main.rs", main),
                ("shapes.rs", SHAPES),
                ("paint.rs", &paint),
            ];
            let files = files
                .into_iter()
                .chain(gauge.map(|gauge| ("gauge.rs", gauge)));
            walked_again_of(
                &engine,
                (&mut kept.0, &mut kept.1),
                &files.collect::<Vec<_>>(),
                &[],
            )
        };
        save(None, MAIN);
        assert_eq!(save(None, MAIN), Vec::<String>::new());
        assert_eq!(save(Some(GAUGE), &main), ["gauge.rs", "main.rs"]);
    }

    /// A glob that reaches a module that joins walks again the walks of
    /// the module that writes it, which asked a name the module declares,
    /// and keeps the others' (#2698).
    #[test]
    fn a_glob_that_reaches_a_joining_module_walks_its_walks_again() {
        let engine = Engine::new();
        let mut kept = (
            Resolutions::new(),
            rawr_lower::fixtures::Interfaces::default(),
        );
        let main = MAIN
            .replace("mod shapes;\n", "mod shapes;\nmod gauge;\n")
            .replace("Named};\n", "Named};\npub use gauge::*;\n");
        // The root's glob of `gauge` follows its other `use`s: a `use` is
        // known by its place among its source's, so one written before
        // them would move theirs.
        // `shapes` globs the root and asks `full`, a local alone.
        let shapes = format!(
            "// rawr\n#[allow(unused_imports)]\nuse super::*;\n{}\npub fn filled(circle: &Circle) -> f64 {{\n    let full = circle.radius;\n    full\n}}\n",
            SHAPES.trim_start_matches("// rawr\n")
        );
        let mut save = |gauge: Option<&str>, main: &str| {
            let files = [
                ("main.rs", main),
                ("shapes.rs", shapes.as_str()),
                ("paint.rs", PAINT),
            ];
            let files = files
                .into_iter()
                .chain(gauge.map(|gauge| ("gauge.rs", gauge)));
            walked_again_of(
                &engine,
                (&mut kept.0, &mut kept.1),
                &files.collect::<Vec<_>>(),
                &[],
            )
        };
        save(None, MAIN);
        assert_eq!(save(None, MAIN), Vec::<String>::new());
        assert_eq!(
            save(Some(GAUGE), &main),
            ["gauge.rs", "main.rs", "shapes.rs"]
        );
    }
}
