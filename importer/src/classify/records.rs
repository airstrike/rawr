//! Each crate's classification records and facade contributions, kept
//! in rawr's home for a shared crate, and in the project for the rest
//! (#271, #1618).
//!
//! Every crate an API reaches keeps the records of its own items, and the
//! facade contributions of the paths to them, in an entry keyed by its
//! compiler unit: the package, target, features and stable crate id that
//! make it that crate. A crate the API selects or reaches the same way in
//! another project has the same key there, so its entry is the same
//! whichever crates select or reach it (#2223). A path that names no
//! definition is its root's: the crate its root alias selects keeps it
//! (#2233). So is a path from a root the project keeps, as its own crate:
//! a shared crate's entry never grows by one project's paths. An entry is in a directory of the classification's version, or
//! of the facade plan's. A crate shared per machine (D608.4), and one a
//! registry, a git commit or the toolchain gives that a project sharing
//! any reaches, keeps its entry in rawr's home beside the shared tables;
//! the project's own crates, and path crates, keep theirs in the project's
//! Rawr directory, for its next round or run. A later classification on
//! the machine of an API that reads the same of any item takes its record
//! instead of classifying it again (`items`), and a plan of an outcome kept
//! takes its contribution (`surface::facade::contribution`), whatever
//! project it is for.
//!
//! An entry is a stack of layers, each the records one classification
//! found anew, newest last. Publishing adds a layer and links the others
//! unchanged, so it writes only what changed (#2224); a layer no larger
//! than twice the one added is joined into it first, so each layer is more
//! than twice the one after it, and an entry holds a logarithmic number of
//! them. A join keeps each item's newest records, so what a later
//! classification supersedes goes as its layer joins (D986).
//! An entry is a cache: one that can't be read is a miss, and publishing
//! is best effort. A part that could not be published, as when a reader
//! held its entry, is published with the next one of that entry.

// A classification keeps its records only where it reads rustc's sidecars.
#![cfg(feature = "rustc-driver")]

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use std::marker::PhantomData;

use serde::de::{self, DeserializeOwned, DeserializeSeed};
use serde::Serialize;
use sha2::{Digest as _, Sha256};

use crate::extract::home;
use rawr_import_model::api;
use rawr_import_model::classify::Items;
use rawr_import_model::classify::Policy;
use rawr_import_model::classify::Wanted;
use rawr_import_model::surface::facade;
use rawr_import_model::surface::facade::{Bodies, Contributions, Owner};
use rawr_import_vocabulary::classify::representability::cases;

/// The format of a records entry's file: bump it when what a record holds
/// changes. 2: an entry is a stack of layers (#2224). 3: a record keeps
/// its item's canonical bytes (#2221). 4: a Cargo crate's entry is keyed
/// by the project's rustflags and profile flags too (D1153.7). 5: a path
/// from a root the project keeps is kept in the root's entry, never in a
/// shared crate's (`Owners::export`). 6: an export's record keeps its
/// outcome once, with no canonical bytes, and its ledgers in a set every
/// path to its target shares (`sets`, D1145.2). 7: a set is at no path
/// at any depth, and a record of a path that takes its target's set is
/// charged none of it (`sets`, D1162). 8: a layer writes each relation's
/// and projection's case list once, and its signatures name their lists'
/// places (`representability::cases`).
const RECORDS_SCHEMA: u32 = 8;
/// The format of a facade entry's file: bump it when what a contribution
/// or a header unit holds changes. 2: the entry keeps its plan's header
/// units (#2222). 3: an entry is a stack of layers (#2224), and a
/// contribution of a path naming no definition keeps the path (#2233).
/// 4: a contribution is kept by the digest of its outcome's canonical bytes
/// and its plans' (#2221). 5: a layer writes each item and type body once,
/// and its paths name their bodies' places (`facade::bodies`). 6: a layer
/// writes each facade relation's and projection's case list once, and its
/// bodies name their lists' places (`facade::cases`).
const FACADE_SCHEMA: u32 = 6;
/// The project's own entry, under its classified directory.
const PROJECT: &str = "project";

/// Where a classification's records are kept: one entry for each crate
/// it reaches, and the project's own.
#[derive(Clone, Debug, Default)]
pub struct Sources {
    crates: Vec<Crate>,
    /// The registry and git packages whose closure reaches a path package,
    /// by Cargo id: a crate of one is kept with the project (D608.4).
    local_closures: BTreeSet<Box<str>>,
    /// The project's Rawr directory, which keeps the importer's keys of
    /// each package for its wheel (D1153.10).
    rawr: Option<PathBuf>,
    /// The project's classified directory.
    project: Option<PathBuf>,
    /// The classified directory in rawr's home, beside its bindings.
    home: Option<PathBuf>,
    /// The flags the project's units compile with that change what a
    /// crate's source means, which its compiler unit doesn't name: its
    /// effective rustflags and its profile's debug assertions, overflow
    /// checks and panic strategy, as its package overrides set them for
    /// each crate (D1153.7).
    flags: super::flags::Flags,
}

/// One selected crate's entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Crate {
    /// The bindings directory its table is in.
    pub(crate) bindings: PathBuf,
    pub(crate) key: String,
    pub(crate) crate_name: String,
    /// Its stable crate id: read from its table's metadata when the
    /// settlement that names it doesn't say ([`Sources::resolve`]).
    pub(crate) stable_crate_id: Option<String>,
    /// Whether its table is shared per machine, so its records are too.
    pub(crate) shared: bool,
}

impl Crate {
    /// Whether this names the same table as `other`, whichever of the two
    /// settlements said its stable crate id.
    fn names(&self, other: &Self) -> bool {
        self.key == other.key && self.bindings == other.bindings && self.shared == other.shared
    }
}

/// What an entry keeps.
#[derive(Clone, Copy)]
enum Kind {
    /// Each item's classification record (`items`).
    Records,
    /// Each path's facade contribution.
    Facade,
}

/// An entry's layer: the compiler units its contents name once, the
/// relations' and projections' case lists its signatures name once, those
/// a facade layer's bodies name once, the item and type bodies a facade
/// layer's contributions name once, and the contents, naming each unit,
/// list and body by its place. A layer is written
/// with its contents' text and read from its file as it is parsed
/// ([`Reading`]).
#[derive(Serialize)]
struct Stored<C> {
    schema: u32,
    units: Box<[Arc<rawr_import_vocabulary::api::identity::Unit>]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cases: Option<Box<serde_json::value::RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    facade_cases: Option<Box<serde_json::value::RawValue>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bodies: Option<Box<serde_json::value::RawValue>>,
    contents: C,
}

/// What an entry holds, as layers of it join.
trait Layer: Serialize + DeserializeOwned {
    /// These with `later`'s beside them, `later`'s first, each moved in
    /// rather than copied: an entry's layers join as they are read.
    fn with(self, later: Self) -> Self;

    /// The contents `deserializer` holds that a classification of a graph
    /// whose items are `wanted` may take.
    fn read_for<'de, D: de::Deserializer<'de>>(
        deserializer: D,
        wanted: &Wanted,
    ) -> Result<Self, D::Error>;
}

impl Layer for Items {
    fn with(self, later: Self) -> Self {
        Self::with(self, later)
    }

    /// The records of `wanted`'s items alone.
    fn read_for<'de, D: de::Deserializer<'de>>(
        deserializer: D,
        wanted: &Wanted,
    ) -> Result<Self, D::Error> {
        wanted.read().deserialize(deserializer)
    }
}

impl Layer for Contributions {
    fn with(self, later: Self) -> Self {
        Self::with(self, later)
    }

    /// The contributions of `wanted`'s items alone, by what each belongs
    /// to: the definition its path reaches, or the path that reaches none.
    fn read_for<'de, D: de::Deserializer<'de>>(
        deserializer: D,
        wanted: &Wanted,
    ) -> Result<Self, D::Error> {
        Contributions::read(
            |target: Option<&rawr_identity::Definition>, unnamed: Option<&str>| {
                wanted.holds_contribution(target, unnamed)
            },
        )
        .deserialize(deserializer)
    }
}

/// A layer's contents: those a classification of a graph whose items are
/// `wanted` may take, or with no `wanted`, all of them.
struct Contents<'w, T> {
    wanted: Option<&'w Wanted>,
    layer: PhantomData<T>,
}

impl<'de, T: Layer> DeserializeSeed<'de> for Contents<'_, T> {
    type Value = T;

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<T, D::Error> {
        match self.wanted {
            Some(wanted) => T::read_for(deserializer, wanted),
            None => T::deserialize(deserializer),
        }
    }
}

/// A layer as [`Stored`] writes it, read as it is parsed: its schema, its
/// units, its case lists, its bodies, then its contents, each unit, list
/// and body read as its place in the units, the lists or the bodies. No
/// copy of the file is held, so a read that skips most of a large layer
/// holds only what it keeps. `None` for a layer of another schema.
struct Reading<'w, T> {
    kind: Kind,
    contents: Contents<'w, T>,
}

impl<'de, T: Layer> DeserializeSeed<'de> for Reading<'_, T> {
    type Value = Option<T>;

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<Option<T>, D::Error> {
        deserializer.deserialize_struct("Stored", &["schema", "units", "contents"], self)
    }
}

impl<'de, T: Layer> de::Visitor<'de> for Reading<'_, T> {
    type Value = Option<T>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a layer")
    }

    fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Option<T>, A::Error> {
        // The layer's fields are written in this order: a schema, the
        // units, the case lists and the bodies the contents name, then the
        // contents that name them. The bodies name units too, and the
        // bodies and the contents name the facade's case lists.
        let mut current = false;
        let mut units = None;
        let mut lists = None;
        let mut facade_lists = None;
        let mut bodies = None;
        let mut contents = Some(self.contents);
        let mut read = None;
        while let Some(field) = map.next_key::<Box<str>>()? {
            match &*field {
                "schema" => current = map.next_value::<u32>()? == self.kind.schema(),
                "units" if current => {
                    units = Some(
                        map.next_value::<Box<[Arc<rawr_import_vocabulary::api::identity::Unit>]>>(
                        )?,
                    );
                }
                "cases" if current => {
                    lists = Some(map.next_value::<cases::Lists>()?);
                }
                "facade_cases" if current => {
                    facade_lists = Some(map.next_value::<facade::cases::Lists>()?);
                }
                "bodies" if current => {
                    let Some(units) = units.clone() else {
                        return Err(de::Error::missing_field("units"));
                    };
                    let facade_lists = facade_lists.clone().unwrap_or_default();
                    bodies = Some(rawr_import_vocabulary::api::units::read(units, || {
                        facade_lists.read(|| map.next_value::<Bodies>())
                    })?);
                }
                "contents" if current => {
                    let (Some(units), Some(contents)) = (units.take(), contents.take()) else {
                        return Err(de::Error::missing_field("units"));
                    };
                    let bodies = bodies.take().unwrap_or_default();
                    let lists = lists.take().unwrap_or_default();
                    let facade_lists = facade_lists.take().unwrap_or_default();
                    read = Some(rawr_import_vocabulary::api::units::read(units, || {
                        lists.read(|| {
                            facade_lists.read(|| bodies.read(|| map.next_value_seed(contents)))
                        })
                    })?);
                }
                _ => {
                    map.next_value::<de::IgnoredAny>()?;
                }
            }
        }
        Ok(read)
    }
}

/// What a classification and its plan read of the entries, and what they
/// have yet to publish there.
#[derive(Default)]
pub(crate) struct Loaded {
    records: Entries<Items>,
    facade: Entries<Contributions>,
    /// The items whose records were read.
    wanted: Wanted,
}

/// The entries of one kind: what was read of each, which were tried, and
/// each one's part not yet published.
struct Entries<T> {
    read: Vec<Arc<T>>,
    tried: BTreeSet<Entry>,
    pending: BTreeMap<Entry, T>,
}

impl<T> Default for Entries<T> {
    fn default() -> Self {
        Self {
            read: Vec::new(),
            tried: BTreeSet::new(),
            pending: BTreeMap::new(),
        }
    }
}

/// Where one entry is kept.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Entry {
    /// A crate's, by its compiler unit's key ([`unit_key`]): in rawr's
    /// home when it is shared, else in the project's Rawr directory.
    Crate { key: Box<str>, shared: bool },
    /// What no crate keeps, in the project's Rawr directory.
    Project,
}

impl Entry {
    /// Whether rawr's home keeps the entry, for every project.
    const fn shared(&self) -> bool {
        matches!(self, Self::Crate { shared: true, .. })
    }
}

/// The directories of this rawr's classification and facade versions under
/// a classified directory: any other is an older or another rawr's.
pub(crate) fn versions() -> [String; 2] {
    [Kind::Records.version(), Kind::Facade.version()]
}

impl Kind {
    /// The directory of this kind's version under a classified directory:
    /// an entry another classifier or plan made is in another directory.
    fn version(self) -> String {
        match self {
            Self::Records => {
                let policy = Policy::standard();
                format!(
                    "{}-{}-{}-{RECORDS_SCHEMA}",
                    policy.schema(),
                    policy.classifier(),
                    policy.compiler_abi()
                )
            }
            Self::Facade => format!(
                "facade-{}-{FACADE_SCHEMA}",
                rawr_import_model::surface::facade::schema()
            ),
        }
    }

    /// The format of this kind's file.
    const fn schema(self) -> u32 {
        match self {
            Self::Records => RECORDS_SCHEMA,
            Self::Facade => FACADE_SCHEMA,
        }
    }

    /// The stem of this kind's layers' names.
    const fn stem(self) -> &'static str {
        match self {
            Self::Records => "records",
            Self::Facade => "facade",
        }
    }

    /// The name of this kind's layer `index`.
    fn layer(self, index: u64) -> String {
        format!("{}.{index:016}.json", self.stem())
    }

    /// The index of this kind's layer named `name`.
    fn index(self, name: &str) -> Option<u64> {
        name.strip_prefix(self.stem())?
            .strip_prefix('.')?
            .strip_suffix(".json")?
            .parse()
            .ok()
    }
}

impl Sources {
    /// The entries of `crates`, and the project's, under its Rawr directory
    /// `rawr`, with the shared ones beside the home's `bindings`.
    /// `local_closures` are the registry and git packages whose closure
    /// reaches a path package, and `flags` what the project's units compile
    /// with that their compiler units don't name.
    pub(crate) fn new(
        crates: Vec<Crate>,
        local_closures: Box<[Box<str>]>,
        rawr: Option<&Path>,
        bindings: Option<&Path>,
        flags: super::flags::Flags,
    ) -> Self {
        let project = rawr.map(|rawr| {
            crate::bindings::format::project(rawr, crate::bindings::format::Kept::Classified)
        });
        Self {
            crates,
            local_closures: local_closures.into_vec().into_iter().collect(),
            rawr: rawr.map(Path::to_path_buf),
            project,
            home: bindings.map(crate::bindings::format::classified_beside),
            flags,
        }
    }

    /// Whether these name every entry `other` names.
    pub(crate) fn covers(&self, other: &Self) -> bool {
        self.project == other.project
            && self.flags == other.flags
            && (other.home.is_none() || self.home == other.home)
            && other.local_closures.is_subset(&self.local_closures)
            && other
                .crates
                .iter()
                .all(|krate| self.crates.iter().any(|known| known.names(krate)))
    }

    /// Add the entries of `other` these don't name.
    pub(crate) fn join(&mut self, other: Self) {
        if other.project.is_some() {
            self.rawr = other.rawr;
            self.project = other.project;
        }
        if other.home.is_some() {
            self.home = other.home;
        }
        self.flags = other.flags;
        self.local_closures.extend(other.local_closures);
        for krate in other.crates {
            if !self.crates.iter().any(|known| known.names(&krate)) {
                self.crates.push(krate);
            }
        }
    }

    /// Read each crate's stable crate id its settlement left out from its
    /// table's metadata. A crate whose metadata can't be read keeps no
    /// records.
    pub(crate) fn resolve(&mut self) {
        for krate in &mut self.crates {
            if krate.stable_crate_id.is_none() {
                krate.stable_crate_id = crate::bindings::meta(&krate.bindings, &krate.key)
                    .map(|meta| meta.stable_crate_id);
            }
        }
        self.crates.retain(|krate| krate.stable_crate_id.is_some());
    }

    /// The classified directory in rawr's home.
    fn home(&self) -> Option<&Path> {
        self.home.as_deref()
    }

    fn place<'e>(&'e self, entry: &'e Entry, kind: Kind) -> Option<(PathBuf, &'e str)> {
        match entry {
            Entry::Crate { key, shared: true } => Some((self.home()?.join(kind.version()), key)),
            Entry::Crate { key, shared: false } => {
                Some((self.project.as_ref()?.join(kind.version()), key))
            }
            Entry::Project => Some((self.project.as_ref()?.join(kind.version()), PROJECT)),
        }
    }

    /// The entry of `unit`'s crate: shared when it is a selected crate
    /// whose table is; else, as for a crate reached or one a later round's
    /// settlement no longer names, when a registry, a git commit or the
    /// toolchain gives it, no path package is in its closure, and rawr's
    /// home keeps entries.
    fn unit_entry(&self, unit: &rawr_import_vocabulary::api::identity::Unit) -> Entry {
        let selected = self.crates.iter().find(|krate| {
            krate.crate_name == unit.crate_name()
                && krate.stable_crate_id.as_deref() == Some(unit.stable_crate_id())
        });
        let shared = match selected {
            Some(krate) => krate.shared,
            None => {
                let given = unit.package().is_none_or(|package| {
                    (package.source().starts_with("registry+")
                        || package.source().starts_with("git+"))
                        && !self.local_closures.contains(package.cargo_id())
                });
                given && self.home.is_some()
            }
        };
        unit_key(unit, &self.flags).map_or(Entry::Project, |key| Entry::Crate { key, shared })
    }

    /// Add to `keys` the keys of each Cargo package a classification of
    /// `graph` reaches (D1153.10): its crate's records entry, the table
    /// its selected crate's records come with and that crate's inventory
    /// entry, and the formats they cover.
    /// Whether any key was new.
    pub(crate) fn wheel_keys(
        &self,
        graph: &api::Graph,
        keys: &mut rawr_location::env::Keys,
    ) -> bool {
        use rawr_location::env::Kind;
        keys.set_format("protocol", &crate::extract::protocol::SCHEMA.to_string());
        let [records, facade] = versions();
        keys.set_format("records", &records);
        keys.set_format("facade", &facade);
        let mut grew = false;
        for unit in graph.definition_units() {
            let Some(package) = unit.package() else {
                continue;
            };
            if let Some(key) = unit_key(unit, &self.flags) {
                grew |= keys.insert(package.cargo_id(), Kind::Records, &key);
            }
            let selected = self.crates.iter().find(|krate| {
                krate.crate_name == unit.crate_name()
                    && krate.stable_crate_id.as_deref() == Some(unit.stable_crate_id())
            });
            if let Some(krate) = selected {
                grew |= keys.insert(package.cargo_id(), Kind::Extraction, &krate.key);
                // Its inventory entry is kept by a key of the same
                // extraction key (`applicability::store::shared_key`).
                let inventory =
                    crate::applicability::store::shared_key(&krate.crate_name, &krate.key);
                let inventory = crate::extract::engine::hex(&inventory);
                grew |= keys.insert(package.cargo_id(), Kind::Inventory, &inventory);
            }
        }
        grew
    }

    /// Keep `keys` in the project's Rawr directory, for core to record as
    /// its wheels' fields. Best effort: the next classification writes
    /// them again.
    pub(crate) fn keep_wheel_keys(&self, keys: &rawr_location::env::Keys) {
        if let Some(rawr) = &self.rawr {
            drop(keys.write(rawr));
        }
    }

    /// The entries a classification of `graph` may read: the crate's of
    /// each unit it reaches, and the project's.
    fn entries(&self, graph: &api::Graph) -> BTreeSet<Entry> {
        graph
            .definition_units()
            .into_iter()
            .map(|unit| self.unit_entry(unit))
            .chain(std::iter::once(Entry::Project))
            .collect()
    }

    /// Read each entry of both kinds a classification of `graph` may read
    /// that `loaded` has not tried. Records are read for the items of
    /// `graph` whose records `loaded` has not read, and only theirs: an
    /// entry read for other items is read again for these when it keeps
    /// one of them ([`Self::keeping`]). The others are left as they were
    /// read: `core`'s entry alone holds gigabytes, and a round that reaches
    /// a few more items of another crate reads none of it again.
    pub(crate) fn load(&self, loaded: &mut Loaded, graph: &api::Graph) {
        let entries = self.entries(graph);
        let wanted = loaded.wanted.missing(graph);
        if !wanted.is_empty() {
            let keeping = self.keeping(graph, &wanted);
            loaded
                .records
                .tried
                .retain(|entry| !keeping.contains(entry));
            self.load_kind(&entries, Kind::Records, &mut loaded.records, &wanted);
            loaded.wanted.extend(wanted);
        }
        self.load_kind(
            &entries,
            Kind::Facade,
            &mut loaded.facade,
            &Wanted::default(),
        );
    }

    /// The entries that keep a record of an item `wanted` holds of
    /// `graph`, as [`Self::publish`] places them: a definition's in its
    /// crate's, and a path's in the crate of the definition it reaches or
    /// its root's. The project's entry is always one.
    fn keeping(&self, graph: &api::Graph, wanted: &Wanted) -> BTreeSet<Entry> {
        let owners = Owners::of(self, &Items::default(), graph);
        let mut keeping = wanted
            .definitions()
            .map(|id| owners.definition(id))
            .collect::<BTreeSet<_>>();
        for (export, target) in graph.export_targets() {
            if wanted.holds_export(export) {
                keeping.extend(target.map(|target| owners.definition(target)));
                keeping.insert(owners.root(export.root_alias()));
            }
        }
        keeping.insert(Entry::Project);
        keeping
    }

    fn load_kind<T: Layer>(
        &self,
        entries: &BTreeSet<Entry>,
        kind: Kind,
        kept: &mut Entries<T>,
        wanted: &Wanted,
    ) {
        for entry in entries {
            if !kept.tried.insert(entry.clone()) {
                continue;
            }
            let Some((directory, key)) = self.place(entry, kind) else {
                continue;
            };
            if let Some(contents) = read(&directory, key, kind, wanted) {
                kept.read.push(Arc::new(contents));
            }
        }
    }

    /// Publish each entry's part of `items`, a classification of `graph`:
    /// the records it classified anew.
    pub(crate) fn publish(&self, items: &Items, graph: &api::Graph, loaded: &mut Loaded) {
        let owners = Owners::of(self, items, graph);
        let fresh = items.fresh_owners(
            |id| owners.definition(id),
            |export, target| owners.export(export.root_alias(), target),
        );
        if crate::progress::verbose() {
            let crates = fresh.keys().filter(|entry| **entry != Entry::Project);
            let shared = crates.clone().filter(|entry| entry.shared()).count();
            crate::progress::say(&format!(
                "rawr-import: classified anew the records of {} crates, {shared} of them shared",
                crates.count(),
            ));
        }
        // Each owner's part is made as it is published, and dropped once
        // it is: no copy of every record is held at once.
        let parts = fresh
            .into_iter()
            .map(|(entry, fresh)| (entry, items.part(&fresh)));
        self.keep(parts, Kind::Records, &mut loaded.records);
    }

    /// Publish each entry's part of `contributions`, a plan's, as
    /// [`publish`](Self::publish) does records: each is its path's, whose
    /// owner `items` and `graph` tell.
    pub(crate) fn publish_facade(
        &self,
        contributions: &Contributions,
        items: &Items,
        graph: &api::Graph,
        loaded: &mut Loaded,
    ) {
        let owners = Owners::of(self, items, graph);
        let parts = contributions.fresh_parts(
            |owner| owners.contribution(owner),
            |id| owners.definition(id),
        );
        self.keep(parts, Kind::Facade, &mut loaded.facade);
    }

    /// Publish each of `parts` as a layer of its entry, with what `kept`
    /// had yet to publish there. A part an entry's reader kept out waits
    /// for the next publication.
    ///
    /// Each part is published, and dropped, before the next is taken from
    /// `parts`, so a caller that makes them as they are asked for holds one
    /// at a time.
    fn keep<T: Layer>(
        &self,
        parts: impl IntoIterator<Item = (Entry, T)>,
        kind: Kind,
        kept: &mut Entries<T>,
    ) {
        let mut pending = std::mem::take(&mut kept.pending);
        for (entry, part) in parts {
            let part = match pending.remove(&entry) {
                Some(waiting) => waiting.with(part),
                None => part,
            };
            self.keep_one(entry, part, kind, kept);
        }
        for (entry, waiting) in pending {
            self.keep_one(entry, waiting, kind, kept);
        }
    }

    /// Publish `part` as a layer of `entry`, or keep it in `kept` for the
    /// next publication when the entry's reader keeps it out.
    fn keep_one<T: Layer>(&self, entry: Entry, part: T, kind: Kind, kept: &mut Entries<T>) {
        let Some((directory, key)) = self.place(&entry, kind) else {
            return;
        };
        if let Err(error) = publish(&directory, key, kind, &part)
            && error.kind() == io::ErrorKind::WouldBlock
        {
            kept.pending.insert(entry, part);
        }
    }
}

impl Loaded {
    /// The records each entry holds.
    pub(crate) fn items(&self) -> impl Iterator<Item = &Items> {
        self.records.read.iter().map(|items| &**items)
    }

    /// The contributions each entry holds.
    pub(crate) fn contributions(&self) -> impl Iterator<Item = &Contributions> {
        self.facade
            .read
            .iter()
            .map(|contributions| &**contributions)
    }
}

/// The key of the entry of the crate of `unit`: a digest of the unit's
/// whole identity, after its crate's name, and for a Cargo crate, of what
/// `flags` give its package, which it compiles with and its identity
/// doesn't name. A sysroot crate comes built: no project's flags change it.
fn unit_key(
    unit: &rawr_import_vocabulary::api::identity::Unit,
    flags: &super::flags::Flags,
) -> Option<Box<str>> {
    let identity = serde_json::to_vec(unit).ok()?;
    let mut digest = Sha256::new();
    digest.update(b"rawr.classified.unit/v1\0");
    digest.update(&identity);
    if let Some(package) = unit.package() {
        digest.update(b"\0");
        digest.update(flags.of(package).as_bytes());
    }
    let digest = crate::extract::engine::hex(&digest.finalize());
    Some(format!("{}-{digest}", unit.crate_name()).into_boxed_str())
}

/// Which entry keeps each item's record.
struct Owners<'g> {
    /// The entry of each unit seen, by the unit's place in memory.
    units: HashMap<*const rawr_import_vocabulary::api::identity::Unit, Entry>,
    surface: BTreeMap<rawr_identity::Definition, Entry>,
    /// The entry of the crate each root alias selects.
    roots: BTreeMap<&'g str, Entry>,
    sources: &'g Sources,
}

impl<'g> Owners<'g> {
    /// The entry of each unit of `graph`, of each definition `items` holds,
    /// and of each root alias of `graph`.
    fn of(sources: &'g Sources, items: &Items, graph: &'g api::Graph) -> Self {
        let mut owners = Self {
            units: HashMap::new(),
            surface: BTreeMap::new(),
            roots: BTreeMap::new(),
            sources,
        };
        let units = graph.definition_units();
        for unit in &units {
            owners.unit(unit);
        }
        for (alias, crate_name, stable_crate_id) in graph.root_crates() {
            let entry = units
                .iter()
                .find(|unit| {
                    unit.crate_name() == crate_name && unit.stable_crate_id() == stable_crate_id
                })
                .map_or(Entry::Project, |unit| owners.unit(unit));
            owners.roots.insert(alias, entry);
        }
        for id in items.definitions() {
            let entry = owners.unit(id.shared_unit());
            owners
                .surface
                .insert(rawr_import_vocabulary::surface::identity::of(id), entry);
        }
        owners
    }

    /// The entry of `unit`, found once.
    fn unit(&mut self, unit: &Arc<rawr_import_vocabulary::api::identity::Unit>) -> Entry {
        self.units
            .entry(Arc::as_ptr(unit))
            .or_insert_with(|| self.sources.unit_entry(unit))
            .clone()
    }

    /// The entry that keeps what belongs to the item `id`.
    fn definition(&self, id: &rawr_import_vocabulary::api::identity::Definition) -> Entry {
        self.units
            .get(&Arc::as_ptr(id.shared_unit()))
            .cloned()
            .unwrap_or_else(|| self.sources.unit_entry(id.unit()))
    }

    /// The entry of the crate `alias` selects.
    fn root(&self, alias: &str) -> Entry {
        self.roots.get(alias).cloned().unwrap_or(Entry::Project)
    }

    /// The entry that keeps a path from the root `alias` naming `target`:
    /// its root's when the project keeps the root, as its own crates and
    /// path crates are, else its definition's, or its root's when it names
    /// none. A shared crate's entry so keeps only the paths to its items
    /// from shared crates, never one project's: those grew core's entry by
    /// every project's paths to its items, read again by none of the others.
    fn export(&self, alias: &str, target: Option<&rawr_identity::Definition>) -> Entry {
        let root = self.root(alias);
        if !root.shared() {
            return root;
        }
        target
            .and_then(|target| self.surface.get(target))
            .cloned()
            .unwrap_or(root)
    }

    /// The entry that keeps a contribution belonging to `owner`.
    fn contribution(&self, owner: Owner<'_>) -> Entry {
        match owner {
            Owner::Definition(target) => {
                self.surface.get(target).cloned().unwrap_or(Entry::Project)
            }
            Owner::Unnamed(_) => owner.root().map_or(Entry::Project, |root| self.root(root)),
        }
    }
}

/// Each layer of `kind` in the entry directory `entry`, oldest first: its
/// index, its name and its length.
fn layers(entry: &Path, kind: Kind) -> Vec<(u64, String, u64)> {
    let Ok(files) = std::fs::read_dir(entry) else {
        return Vec::new();
    };
    let mut layers = files
        .flatten()
        .filter_map(|file| {
            let name = file.file_name().into_string().ok()?;
            let index = kind.index(&name)?;
            let length = file.metadata().ok()?.len();
            Some((index, name, length))
        })
        .collect::<Vec<_>>();
    layers.sort_unstable();
    layers
}

/// The contents of `key`'s entry of `kind` under `directory` that a
/// classification of a graph whose items are `wanted` may take, every
/// layer joined, read under its lease. A layer that can't be read is left
/// out.
fn read<T: Layer>(directory: &Path, key: &str, kind: Kind, wanted: &Wanted) -> Option<T> {
    let _lease = home::hold(directory, key)?;
    let entry = directory.join(key);
    let mut joined: Option<T> = None;
    for (_, name, _) in layers(&entry, kind) {
        let Some(layer) = read_layer(&entry.join(name), kind, Some(wanted)) else {
            continue;
        };
        joined = Some(match joined {
            Some(earlier) => earlier.with(layer),
            None => layer,
        });
    }
    joined
}

/// The contents of the layer of `kind` at `path` a classification of a
/// graph whose items are `wanted` may take, or with no `wanted`, all of
/// them, read from the file as it is parsed.
fn read_layer<T: Layer>(path: &Path, kind: Kind, wanted: Option<&Wanted>) -> Option<T> {
    let file = std::fs::File::open(path).ok()?;
    let reading = Reading {
        kind,
        contents: Contents {
            wanted,
            layer: PhantomData,
        },
    };
    crate::extract::sidecar::read_seeded_from(io::BufReader::new(file), reading)
        .ok()
        .flatten()
}

/// The contents of the layer of `kind` whose bytes are `bytes`, all of
/// them.
fn decode<T: Layer>(kind: Kind, bytes: &[u8]) -> Option<T> {
    let reading = Reading {
        kind,
        contents: Contents {
            wanted: None,
            layer: PhantomData,
        },
    };
    crate::extract::sidecar::read_seeded_from(io::Cursor::new(bytes), reading)
        .ok()
        .flatten()
}

/// `contents` as a layer of `kind`.
fn encode<T: Serialize>(kind: Kind, contents: &T) -> io::Result<Vec<u8>> {
    // The text serde_json writes is JSON: it is kept as written, never
    // parsed again. The bodies are written inside the units' table, as
    // their units take places there too. The case lists name no unit,
    // and a facade layer's bodies name its facade case lists.
    let ((encoded, units), lists) = cases::write(|| {
        rawr_import_vocabulary::api::units::write(|| {
            let ((contents, bodies), facade_lists) = facade::cases::write(|| {
                Bodies::write(|| serde_json::value::to_raw_value(contents))
            });
            let bodies = if bodies.is_empty() {
                None
            } else {
                Some(serde_json::value::to_raw_value(&bodies)?)
            };
            let facade_lists = if facade_lists.is_empty() {
                None
            } else {
                Some(serde_json::value::to_raw_value(&facade_lists)?)
            };
            Ok::<_, serde_json::Error>((contents?, facade_lists, bodies))
        })
    })?;
    let (contents, facade_lists, bodies) = encoded?;
    Ok(serde_json::to_vec(&Stored {
        schema: kind.schema(),
        units,
        cases: (!lists.is_empty())
            .then(|| serde_json::value::to_raw_value(&lists))
            .transpose()?,
        facade_cases: facade_lists,
        bodies,
        contents,
    })?)
}

/// How many times larger than the layer after it each layer of an entry
/// is: a layer no larger than this many times the one added is joined into
/// it.
const FANOUT: u64 = 2;

/// Publish `part` as a new layer of `key`'s entry of `kind` under
/// `directory`, its other layers linked as they are. The newest layers no
/// larger than [`FANOUT`] times it are joined into it first, so each layer
/// is more than twice the one after it and the entry holds a logarithmic
/// number of them. A join keeps an item's newest records alone
/// (`Items::with`), so the records a part supersedes go when it is joined.
fn publish<T: Layer>(directory: &Path, key: &str, kind: Kind, part: &T) -> io::Result<()> {
    let added = encode(kind, part)?;
    home::extend(directory, key, |entry| {
        let mut layers = layers(entry, kind);
        let index = layers.last().map_or(0, |(last, _, _)| last + 1);
        let mut joined: Option<T> = None;
        let mut bytes = added;
        while let Some((_, name, length)) = layers.last()
            && *length <= FANOUT * bytes.len() as u64
        {
            // The part as the joins so far left it, read back from its
            // bytes the first time: each join moves both sides in.
            let later = joined.take().or_else(|| decode::<T>(kind, &bytes));
            if let (Some(earlier), Some(later)) =
                (read_layer::<T>(&entry.join(name), kind, None), later)
            {
                let both = earlier.with(later);
                bytes = encode(kind, &both)?;
                joined = Some(both);
            }
            layers.pop();
        }
        Ok(home::Extension {
            kept: layers.into_iter().map(|(_, name, _)| name).collect(),
            added: vec![(kind.layer(index), bytes)],
        })
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet, HashMap};
    use std::os::unix::fs::MetadataExt as _;
    use std::path::PathBuf;

    use super::{Kind, Layer, Wanted};
    use rawr_import_model::classify::{Authority, Policy};

    fn scratch(name: &str) -> PathBuf {
        let directory = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
            .join(format!("rawr-classified-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).expect("the scratch directory is made");
        directory
    }

    /// Records written to an entry and read back are the records: a
    /// classification of the same graph from them classifies nothing, to
    /// the same bytes.
    #[test]
    fn records_read_back_from_an_entry_carry_every_item() {
        if !crate::extract::home::alone(
            "classify::records::tests::records_read_back_from_an_entry_carry_every_item",
        ) {
            return;
        }
        let directory = scratch("records");
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let authority = Authority::production(&limits);
        for (index, graph) in [
            rawr_import_model::test_fixture::iced_profile(),
            rawr_import_model::test_fixture::native_shapes(),
            rawr_import_model::test_fixture::opaque_left_out_functions(),
        ]
        .into_iter()
        .enumerate()
        {
            let key = format!("fixture-{index}");
            let (first, _, items) = graph
                .classify_items_on(&Policy::standard(), authority, 8, &[])
                .expect("the fixture classifies");
            super::publish(&directory, &key, Kind::Records, &items).expect("the entry publishes");
            let wanted = Wanted::default().missing(&graph);
            let read: super::Items = super::read(&directory, &key, Kind::Records, &wanted)
                .expect("the entry reads back");
            let (again, _, carried) = graph
                .classify_items_on(&Policy::standard(), authority, 8, &[&read])
                .expect("the fixture classifies from the records read back");
            assert_eq!(first.canonical_len(), again.canonical_len());
            let fresh = carried.fresh();
            assert_eq!(
                (fresh.definitions, fresh.exports, fresh.encoded.definitions),
                (0, 0, 0)
            );
            let (plan, contributions) =
                rawr_import_model::surface::facade::Plan::encode_parts_from(&graph, &first, &[])
                    .expect("the fixture's plan encodes");
            assert_eq!(contributions.fresh(), graph.exports().len());
            super::publish(&directory, &key, Kind::Facade, &contributions)
                .expect("the facade entry publishes");
            // Each item's body is written once, in the layer's bodies, and
            // its paths name its place there.
            let layer = std::fs::read(directory.join(&key).join(Kind::Facade.layer(0)))
                .expect("the facade layer is written");
            let layer: serde_json::Value =
                serde_json::from_slice(&layer).expect("the facade layer is JSON");
            let ops = layer["contents"]["by_digest"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|kept| kept[1]["contribution"]["ops"].as_array())
                .flatten()
                .filter_map(|op| op.get("Item").or_else(|| op.get("Type")))
                .collect::<Vec<_>>();
            assert!(
                ops.iter().all(|op| op["body"].is_u64()),
                "no body is written beside a path"
            );
            assert!(
                index > 0 || !ops.is_empty(),
                "the iced fixture's contributions hold items"
            );
            let read: super::Contributions = super::read(&directory, &key, Kind::Facade, &wanted)
                .expect("the facade entry reads back");
            let (again, kept) = rawr_import_model::surface::facade::Plan::encode_parts_from(
                &graph,
                &first,
                &[&read],
            )
            .expect("the fixture's plan encodes from its contributions");
            assert_eq!(plan, again, "a plan of kept contributions is the plan");
            assert_eq!(kept.fresh(), 0);
            assert_eq!(
                kept.written(),
                Default::default(),
                "a plan of kept header units and sites writes none of them"
            );
        }
        std::fs::remove_dir_all(&directory).expect("the scratch directory goes");
    }

    /// An entry read for a graph keeps the records of its items alone: read
    /// for another graph's items it holds none of the first graph's that
    /// the other lacks, and a classification from it classifies those anew.
    #[test]
    fn an_entry_read_for_a_graph_keeps_only_its_items_records() {
        if !crate::extract::home::alone(
            "classify::records::tests::an_entry_read_for_a_graph_keeps_only_its_items_records",
        ) {
            return;
        }
        let directory = scratch("wanted");
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let authority = Authority::production(&limits);
        let graph = rawr_import_model::test_fixture::iced_profile();
        let other = rawr_import_model::test_fixture::native_shapes();
        let (_, _, items) = graph
            .classify_items_on(&Policy::standard(), authority, 8, &[])
            .expect("the fixture classifies");
        super::publish(&directory, "crate", Kind::Records, &items).expect("the entry publishes");
        let whole: super::Items = super::read(
            &directory,
            "crate",
            Kind::Records,
            &Wanted::default().missing(&graph),
        )
        .expect("the entry reads back");
        assert_eq!(whole.definitions().count(), items.definitions().count());
        assert_eq!(whole.exports().count(), items.exports().count());
        let wanted = Wanted::default().missing(&other);
        let read: super::Items = super::read(&directory, "crate", Kind::Records, &wanted)
            .expect("the entry reads back for the other graph");
        let ids = other.definition_ids().collect::<BTreeSet<_>>();
        let keys = other.export_keys().collect::<BTreeSet<_>>();
        assert!(
            read.definitions().all(|id| ids.contains(id))
                && read.exports().all(|export| keys.contains(export)),
            "a record of an item the other graph lacks is skipped"
        );
        assert!(
            read.definitions().count() < items.definitions().count(),
            "the fixtures differ in their definitions"
        );
        let (_, _, carried) = graph
            .classify_items_on(&Policy::standard(), authority, 8, &[&read])
            .expect("the fixture classifies from the records read for the other graph");
        assert_eq!(
            carried.fresh().definitions,
            items.definitions().count() - read.definitions().count(),
            "each definition whose record was skipped is classified anew"
        );
        std::fs::remove_dir_all(&directory).expect("the scratch directory goes");
    }

    /// Values by name, the later layer's first, as a test's layer.
    #[derive(Clone, Debug, Default, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
    struct Named(BTreeMap<String, String>);

    impl Layer for Named {
        fn with(self, later: Self) -> Self {
            let mut joined = later.0;
            for (name, value) in self.0 {
                joined.entry(name).or_insert(value);
            }
            Self(joined)
        }

        fn read_for<'de, D: serde::de::Deserializer<'de>>(
            deserializer: D,
            _: &Wanted,
        ) -> Result<Self, D::Error> {
            serde::Deserialize::deserialize(deserializer)
        }
    }

    fn named(pairs: &[(&str, &str)]) -> Named {
        Named(
            pairs
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
        )
    }

    /// Each layer of the entry `key`: its name and its file's inode.
    fn layers(directory: &std::path::Path, key: &str) -> Vec<(String, u64)> {
        super::layers(&directory.join(key), Kind::Records)
            .into_iter()
            .map(|(_, name, _)| {
                let inode = std::fs::metadata(directory.join(key).join(&name))
                    .unwrap()
                    .ino();
                (name, inode)
            })
            .collect()
    }

    /// A registry crate no settlement names is kept in rawr's home, unless
    /// its closure reaches a path package, as a `[patch]` makes it: then it
    /// stays with the project, as a path crate does (#2235).
    #[test]
    fn a_registry_crate_reaching_a_path_package_keeps_its_records_in_the_project() {
        use rawr_import_vocabulary::api::identity::{Authority, Compilation, Package, Unit};
        let registry = "registry+https://github.com/rust-lang/crates.io-index";
        let unit = |name: &str, source: &str| {
            let id = format!("{source}#{name}@1.0.0");
            Unit::new(
                Authority::Cargo(Package::new(
                    id.into(),
                    name.into(),
                    "1.0.0".into(),
                    source.into(),
                )),
                format!("/{name}/src/lib.rs").into(),
                "lib".into(),
                name.into(),
                Compilation::Target,
                Box::default(),
                "0123456789abcdef".into(),
            )
        };
        let patched = unit("patched", registry);
        let plain = unit("plain", registry);
        let path = unit("path", "path+file:///project/path");
        let sources = super::Sources::new(
            Vec::new(),
            Box::from([patched.package().unwrap().cargo_id().into()]),
            Some(std::path::Path::new("/project/target/rawr")),
            Some(std::path::Path::new("/home/rawr/bindings")),
            super::super::flags::Flags::default(),
        );
        let shared = |unit: &Unit| {
            matches!(
                sources.unit_entry(unit),
                super::Entry::Crate { shared: true, .. }
            )
        };
        assert!(shared(&plain));
        assert!(!shared(&path));
        assert!(!shared(&patched));
        let mut joined = super::Sources::new(
            Vec::new(),
            Box::default(),
            Some(std::path::Path::new("/project/target/rawr")),
            Some(std::path::Path::new("/home/rawr/bindings")),
            super::super::flags::Flags::default(),
        );
        assert!(!joined.covers(&sources));
        joined.join(sources.clone());
        assert!(matches!(
            joined.unit_entry(&patched),
            super::Entry::Crate { shared: false, .. }
        ));
    }

    /// A path from a root the project keeps is kept in the root's entry,
    /// though the item it names is a shared crate's: no shared entry grows
    /// by one project's paths. A path from a shared crate's root is kept
    /// in the entry of the item's crate, and one naming no item in its
    /// root's.
    #[test]
    fn a_projects_own_paths_are_kept_in_its_own_entry() {
        use rawr_import_vocabulary::api::identity::{
            Authority, Compilation, Definition, Namespace, Package, Unit,
        };
        let source = "registry+https://github.com/rust-lang/crates.io-index";
        let unit = Unit::new(
            Authority::Cargo(Package::new(
                format!("{source}#iced_core@1.0.0").into(),
                "iced_core".into(),
                "1.0.0".into(),
                source.into(),
            )),
            "/iced_core/src/lib.rs".into(),
            "lib".into(),
            "iced_core".into(),
            Compilation::Target,
            Box::default(),
            "0123456789abcdef".into(),
        );
        let sources = super::Sources::new(
            Vec::new(),
            Box::default(),
            Some(std::path::Path::new("/project/target/rawr")),
            Some(std::path::Path::new("/home/rawr/bindings")),
            super::super::flags::Flags::default(),
        );
        let shared = sources.unit_entry(&unit);
        assert!(shared.shared(), "a registry crate's entry is shared");
        let item = rawr_import_vocabulary::surface::identity::of(&Definition::new(
            unit,
            "1".into(),
            Namespace::Type,
        ));
        let owners = super::Owners {
            units: HashMap::new(),
            surface: BTreeMap::from([(item, shared.clone())]),
            roots: BTreeMap::from([("program", super::Entry::Project), ("iced", shared.clone())]),
            sources: &sources,
        };
        assert_eq!(owners.export("program", Some(&item)), super::Entry::Project);
        assert_eq!(owners.export("iced", Some(&item)), shared);
        assert_eq!(owners.export("iced", None), shared);
    }

    /// A Cargo crate's entry is keyed by the flags its project compiles
    /// with, which its compiler unit doesn't name: another project's `--cfg`
    /// rustflags or profile flags read another entry, and so does a crate
    /// a package override names, while another crate keeps its key
    /// (D1153.7).
    #[test]
    fn a_crate_s_entry_is_keyed_by_its_project_s_flags() {
        use rawr_import_vocabulary::api::identity::{Authority, Compilation, Package, Unit};
        let source = "registry+https://github.com/rust-lang/crates.io-index";
        let unit = |name: &str| {
            Unit::new(
                Authority::Cargo(Package::new(
                    format!("{source}#{name}@1.0.0").into(),
                    name.into(),
                    "1.0.0".into(),
                    source.into(),
                )),
                format!("/{name}/src/lib.rs").into(),
                "lib".into(),
                name.into(),
                Compilation::Target,
                Box::default(),
                "0123456789abcdef".into(),
            )
        };
        let root = std::env::temp_dir().join(format!("rawr-records-flags-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(&root).unwrap();
        let manifest = |profile: &str| {
            std::fs::write(
                root.join("Cargo.toml"),
                format!("[package]\nname = \"own\"\nversion = \"0.1.0\"\n\n{profile}"),
            )
            .unwrap();
            rawr_location::env::Profile::new(&root, |_| None, None, "dev")
        };
        let plain = manifest("");
        let overridden = manifest("[profile.dev.package.plain]\noverflow-checks = false\n");
        let key = |name: &str, rustflags: &str, profile: &rawr_location::env::Profile| {
            let sources = super::Sources::new(
                Vec::new(),
                Box::default(),
                Some(std::path::Path::new("/project/target/rawr")),
                Some(std::path::Path::new("/home/rawr/bindings")),
                super::super::flags::Flags::new(rustflags.into(), profile.clone(), root.clone()),
            );
            match sources.unit_entry(&unit(name)) {
                super::Entry::Crate { key, .. } => key,
                super::Entry::Project => panic!("a crate has an entry"),
            }
        };
        let keys: std::collections::BTreeSet<Box<str>> = [
            key("plain", "", &plain),
            key("plain", "--cfg\nrawr_a", &plain),
            key("plain", "--cfg\nrawr_b", &plain),
            key("plain", "", &overridden),
        ]
        .into();
        assert_eq!(keys.len(), 4);
        assert_eq!(
            key("plain", "--cfg\nrawr_a", &plain),
            key("plain", "--cfg\nrawr_a", &plain)
        );
        assert_eq!(key("other", "", &plain), key("other", "", &overridden));
        drop(std::fs::remove_dir_all(&root));
    }

    /// Publishing a part smaller than the entry's newest layer adds a layer
    /// and links the others as they are: it writes only the part. A part as
    /// large as the newest layer is joined with it into one, and the entry
    /// reads as every part joined, the later ones first (#2224).
    #[test]
    fn publishing_writes_a_layer_and_links_the_rest() {
        if !crate::extract::home::alone(
            "classify::records::tests::publishing_writes_a_layer_and_links_the_rest",
        ) {
            return;
        }
        let directory = scratch("layers");
        let large = "x".repeat(4096);
        super::publish(
            &directory,
            "crate",
            Kind::Records,
            &named(&[("a", &large), ("b", "old")]),
        )
        .unwrap();
        let first = layers(&directory, "crate");
        assert_eq!(first.len(), 1);
        super::publish(&directory, "crate", Kind::Records, &named(&[("b", "new")])).unwrap();
        let second = layers(&directory, "crate");
        assert_eq!(second.len(), 2, "a small part is a layer of its own");
        assert_eq!(
            second[0], first[0],
            "the earlier layer is linked, not written"
        );
        super::publish(&directory, "crate", Kind::Records, &named(&[("c", "more")])).unwrap();
        let third = layers(&directory, "crate");
        assert_eq!(
            third.len(),
            2,
            "a part as large as the newest layer joins it"
        );
        assert_eq!(third[0], first[0]);
        let read: Named =
            super::read(&directory, "crate", Kind::Records, &Wanted::default()).unwrap();
        assert_eq!(
            read,
            named(&[("a", &large), ("b", "new"), ("c", "more")]),
            "the entry reads as its parts joined, the later ones first"
        );
        std::fs::remove_dir_all(&directory).expect("the scratch directory goes");
    }

    /// Parts each a little smaller than the one before, as a classification
    /// of the same items under other reads gives, never pile up: each layer
    /// is more than twice the one after it, so the entry holds a
    /// logarithmic number of layers, and it reads as every part joined.
    #[test]
    fn parts_of_falling_size_join_into_a_logarithmic_stack() {
        if !crate::extract::home::alone(
            "classify::records::tests::parts_of_falling_size_join_into_a_logarithmic_stack",
        ) {
            return;
        }
        let directory = scratch("falling");
        let parts = 16;
        for part in 0..parts {
            let value = "x".repeat(4096 - 64 * part);
            super::publish(
                &directory,
                "crate",
                Kind::Records,
                &named(&[(&format!("item-{part}"), &value)]),
            )
            .unwrap();
        }
        let lengths = super::layers(&directory.join("crate"), Kind::Records)
            .into_iter()
            .map(|(_, _, length)| length)
            .collect::<Vec<_>>();
        assert!(
            lengths
                .windows(2)
                .all(|pair| pair[0] > super::FANOUT * pair[1]),
            "each layer is more than twice the one after it: {lengths:?}"
        );
        let read: Named =
            super::read(&directory, "crate", Kind::Records, &Wanted::default()).unwrap();
        assert_eq!(read.0.len(), parts, "the entry reads as every part joined");
        std::fs::remove_dir_all(&directory).expect("the scratch directory goes");
    }

    /// A layer is read from its file as it parses: one of another schema
    /// is left out, its contents unread, and the entry reads as its other
    /// layers.
    #[test]
    fn a_layer_of_another_schema_is_left_out_of_its_entry() {
        if !crate::extract::home::alone(
            "classify::records::tests::a_layer_of_another_schema_is_left_out_of_its_entry",
        ) {
            return;
        }
        let directory = scratch("schema");
        super::publish(&directory, "crate", Kind::Records, &named(&[("a", "kept")])).unwrap();
        let stale = serde_json::to_vec(&super::Stored {
            schema: Kind::Records.schema() + 1,
            units: Box::default(),
            cases: None,
            facade_cases: None,
            bodies: None,
            contents: named(&[("a", "stale"), ("b", "stale")]),
        })
        .unwrap();
        std::fs::write(directory.join("crate").join(Kind::Records.layer(1)), stale).unwrap();
        assert_eq!(layers(&directory, "crate").len(), 2);
        let read: Named =
            super::read(&directory, "crate", Kind::Records, &Wanted::default()).unwrap();
        assert_eq!(read, named(&[("a", "kept")]));
        std::fs::remove_dir_all(&directory).expect("the scratch directory goes");
    }
}
