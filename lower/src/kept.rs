//! The lowerings a runner's compiler keeps from one save to the next
//! (#1646).
//!
//! A source's bodies are lowered again only when something their lowering
//! reads changed: the source's own text, the instances its own bodies'
//! calls take, or what it reads of the program (`Interface`): what every
//! source reads, and the other sources' declarations its text reaches by
//! name, their bodies and inert attributes aside (#1718). A line, a
//! comment, a lint or a declaration a save adds, or a declaration written
//! over more lines, keeps the lowering of each source that doesn't name
//! what changed. What a source's lowering read outside the program while
//! it compiled (a file `include_str!` reads, a variable `env!` reads) is
//! kept with it, and the lowering is reused only while each reads the
//! same.
//!
//! Another module's struct is read without its private fields of a plain
//! type (#1885), so a save that adds one to a screen's state keeps the
//! lowering of each module that only names the state. What such a
//! lowering holds of the struct, its schema in an op, a pattern or a
//! native call's proof, is renewed from the program when it is reused
//! (`Lowered::renewed`), and what reads its fields whole, a struct
//! pattern or a derived `Default`, is kept as a read (`Read::Fields`), so
//! a reused lowering is the one a fresh compile makes.
//!
//! A kept lowering also holds each adapter its ops call, a witnessed op's
//! among them, and is reused only while the runner admitted each one: a
//! runner whose files another runner wrote may lack one, and the part is
//! lowered again, which prepares it (#1734).
//!
//! Reveal's readings of each body for the templates it calls are kept the
//! same way, under what each pass over the program reads of it: the
//! instances the body's own calls take, not its source's other bodies',
//! and another module's struct without its private fields, which the
//! body can't name, so a save that adds one to a screen's state reads
//! again only the bodies of the module that declares it (#1755). A
//! template's instances aren't in the key: a reading keeps those of each
//! template its calls bind and is reused while each is as it was, so an
//! instance round reads again only the bodies whose calls bind a template
//! that gained one. A demand read keeps only the instances it looked up,
//! so a save that adds instances of a template it calls at other types,
//! as a new widget's `Element::from`, keeps it (D1166.3).
//!
//! An owner's check of the program, which checks it again on each save,
//! keeps the same way what each source's check found: the crates' items
//! its bodies use and the facades they depend on (`Checks`). It is kept by
//! the source's identity, not its place in the program, and its key is
//! what the source's lowering reads, so a save that changes one source's
//! private field lowers again only that source and those that name the
//! type, and a round that opens more modules lowers again only the
//! sources whose reads changed. An application the registry admits is a
//! read of the call it answers (`Read::Application`), so a proof of one
//! call lowers again only the sources that make that call (#2698).
//!
//! The kept expansion sources a lowering read are reads of their own
//! (`Read::Expansion`), kept with the lowering in memory and on disk. Each
//! lowering a compile makes or reuses names them in its lowerings'
//! [`Named`], so a check that reuses a lowering names each source the
//! lowering read as a check that lowers it again does, and a passing check
//! keeps them (`rawr_import_vocabulary::expand::kept::prune`).
//!
//! Each key is made of named inputs (`Parts`), and each kept result keeps
//! them, so under `RAWR_VERBOSE` a compile says, for each family, how
//! many it reused and the first input that differed for each that missed
//! (D1167.1).

mod replay;

pub(crate) use replay::How;
pub use replay::Revealing;

use super::constant::{included, Place};
use super::disk::{self, Disk};
use super::entry::{Body, Lowered};
use super::imported::ImplUse;
use super::instances::BodySourced;
use super::interface::{
    framed, Base, Calls, Instances, Interface, Looked, Lookups, Native, Remembered, Site, Through,
    Written,
};
use super::models::{Models, Nominal};
use super::op::ExecutableOp;
use super::parts::{Input, Parts};
use super::rebase::{Identities, Origins, Rebased as _};
use super::splice::Parsed;
use super::ty::Ty;
use super::{wave, Parser};
use rawr_import_vocabulary::expand::kept::Named;
use rawr_resolve::imported_use::ImportedUse;
use rawr_resolve::miss::{self, Family, Misses};
use rawr_resolve::Program;
use rawr_runtime::ast::{NominalEnumPattern, NominalPattern, NominalPayloadType};
use rawr_runtime::program::source;
use rawr_runtime::ImmutableString;
use rawr_runtime::{host, Engine, Scope, Span};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;

/// The part of a source a kept lowering is.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Part {
    /// Its functions' and methods' bodies.
    Bodies,
    /// The root's statements outside its items.
    Script,
}

/// The allocation one `retain_checked` charged.
pub(super) type Charge = (Option<usize>, Option<usize>);

/// What a lowering read outside the program while it compiled, a file
/// `include_str!` or `include_bytes!` read, a variable `env!` read, or
/// what it read of the program beside its key: a struct's fields whole,
/// which another module's lowering keys without its private fields of a
/// plain type (`interface::lowered`, #1885). A kept lowering is reused
/// only while each of its reads reads the same.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(super) enum Read {
    File {
        path: std::path::PathBuf,
        /// The digest of the bytes it read.
        bytes: [u8; 32],
    },
    Variable {
        place: Place,
        name: Box<str>,
        value: Option<Box<str>>,
    },
    /// The kept source of rustc's expansion of a crate macro's call
    /// (#1125), which a build of another artifact of the macro's crate
    /// retires (#2152): a lowering that read it is reused only while it
    /// is there and the same, and each lowering that read it names it
    /// (`Outside::name`), so a passing check keeps it.
    Expansion {
        path: std::path::PathBuf,
        /// The digest of the text it read.
        bytes: [u8; 32],
    },
    /// The fields of the program's struct `identity`, as its schema
    /// writes them: a struct pattern's discards, a derived `Default`'s
    /// fields.
    Fields {
        identity: rawr_runtime::type_def::Identity,
        schema: rawr_runtime::program::schema::Fingerprint,
    },
    /// Whether the program's struct `identity` has a field `name`, which
    /// the method probe asks (`own_member`).
    Field {
        identity: rawr_runtime::type_def::Identity,
        name: Box<str>,
        found: bool,
    },
    /// The proof-backed application the registry admits for the imported
    /// call `key`, by the digest of its item's contract (D650).
    Application { key: [u8; 32], item: [u8; 32] },
    /// Where the text it lowered is, a line or a column its code writes
    /// other than as a place (`Parser::places`): it reads the same while
    /// the text stays where it is, and a kept body's lowering that wrote
    /// it never moves with its body (`Session::reuse_body`).
    Place,
    /// Whether rawr's runtime runs the std trait `name`'s methods for its
    /// own values in the program (`Models::runs`), which a lowering asks
    /// of `Debug` where it formats `{:?}`, of `Clone` where it clones:
    /// a growth round whose crate module implements another such trait
    /// keeps every result that never asked of it (#2698).
    StdTrait { name: ImmutableString, runs: bool },
    /// What the functions of trait impls a lookup named were
    /// (`TraitFunctions`), by their digest (`Models::trait_functions`):
    /// a growth round or a save that adds a function to a trait impl keeps
    /// every result that never looked it up, nor named it (#2698).
    TraitFunctions {
        asked: TraitFunctions,
        found: Option<[u8; 32]>,
    },
}

thread_local! {
    /// What each kept result being made asked of the program beside its
    /// key (`Asking`), the innermost last.
    static ASKING: std::cell::RefCell<Vec<Frame>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// What one kept result being made asked so far (`Asking`).
#[derive(Default)]
struct Frame {
    /// Whether rawr's runtime runs each std trait it asked of.
    std_traits: BTreeMap<ImmutableString, bool>,
    /// The digest of the trait impls' functions each lookup found.
    trait_functions: BTreeMap<TraitFunctions, Option<[u8; 32]>>,
}

/// The asking of what a kept result reads of the program beside its key
/// while it is made: whether rawr's runtime runs a std trait
/// (`Read::StdTrait`), and the functions of trait impls it looked up
/// (`Read::TraitFunctions`). What it asks, the results made within it
/// asked too, and what it asks its enclosing result asks.
pub(super) struct Asking {
    ended: bool,
}

impl Asking {
    /// Begin a kept result's asking.
    pub(super) fn begin() -> Self {
        ASKING.with_borrow_mut(|frames| frames.push(Frame::default()));
        Self { ended: false }
    }

    /// What the result asked since it began, as its reads.
    pub(super) fn end(mut self) -> Vec<Read> {
        self.ended = true;
        let Frame {
            std_traits,
            trait_functions,
        } = end_asking();
        std_traits
            .into_iter()
            .map(|(name, runs)| Read::StdTrait { name, runs })
            .chain(
                trait_functions
                    .into_iter()
                    .map(|(asked, found)| Read::TraitFunctions { asked, found }),
            )
            .collect()
    }

    /// Note that a lowering asked whether rawr's runtime runs the std trait
    /// `name`, which it `runs`.
    pub(super) fn std_trait(name: &str, runs: bool) {
        ASKING.with_borrow_mut(|frames| {
            if let Some(frame) = frames.last_mut() {
                frame.std_traits.entry(name.into()).or_insert(runs);
            }
        });
    }

    /// Ask again what `read` names a kept result asked, as a parser that
    /// takes an earlier one's reading asks what the reading asked
    /// (`Parser::read_native_associated`).
    pub(super) fn again(read: &Read) {
        match read {
            Read::StdTrait { name, runs } => Self::std_trait(name, *runs),
            Read::TraitFunctions { asked, found } => {
                Self::trait_functions(|| asked.clone(), |_| *found);
            }
            _ => {}
        }
    }

    /// Note that a kept result looked up the functions of trait impls
    /// `asked` names, which `found` digests (`Models::trait_functions`):
    /// `found` runs only for a result being made that hasn't asked it yet.
    pub(super) fn trait_functions(
        asked: impl FnOnce() -> TraitFunctions,
        found: impl FnOnce(&TraitFunctions) -> Option<[u8; 32]>,
    ) {
        ASKING.with_borrow_mut(|frames| {
            let Some(frame) = frames.last_mut() else {
                return;
            };
            if let std::collections::btree_map::Entry::Vacant(vacant) =
                frame.trait_functions.entry(asked())
            {
                let found = found(vacant.key());
                vacant.insert(found);
            }
        });
    }
}

impl Drop for Asking {
    fn drop(&mut self) {
        if !self.ended {
            end_asking();
        }
    }
}

/// The innermost result's asking, which its enclosing result's joins.
fn end_asking() -> Frame {
    ASKING.with_borrow_mut(|frames| {
        let asked = frames.pop().unwrap_or_default();
        if let Some(enclosing) = frames.last_mut() {
            for (name, runs) in &asked.std_traits {
                enclosing.std_traits.entry(name.clone()).or_insert(*runs);
            }
            for (functions, found) in &asked.trait_functions {
                enclosing
                    .trait_functions
                    .entry(functions.clone())
                    .or_insert(*found);
            }
        }
        asked
    })
}

/// Which functions of trait impls a kept result looked up
/// (`Read::TraitFunctions`): a trait impl's functions are each a
/// declaration a text reaches by its name (`interface::named_functions`),
/// and an operator, a loop, a drop, a dispatcher or native code calls one
/// without writing it, so what the lowering looked up is a read of its
/// own (#2698).
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize)]
pub(super) enum TraitFunctions {
    /// The trait impls' functions `name` of the type `owner`.
    Of {
        owner: rawr_runtime::type_def::Id,
        name: ImmutableString,
    },
    /// Every function of the type `owner`'s trait impls, the set of them.
    Owned { owner: rawr_runtime::type_def::Id },
    /// Every type's trait impls' functions `name`.
    Named { name: ImmutableString },
    /// The trait impl's function keyed `key`.
    Keyed { key: rawr_runtime::item::Key },
}

impl Read {
    /// The read of `bytes` from the file at `path`.
    pub(super) fn file(path: std::path::PathBuf, bytes: &[u8]) -> Self {
        Self::File {
            path,
            bytes: Sha256::digest(bytes).into(),
        }
    }

    /// The read of `text` from the kept expansion source at `path`.
    pub(super) fn expansion(path: std::path::PathBuf, text: &str) -> Self {
        Self::Expansion {
            path,
            bytes: Sha256::digest(text).into(),
        }
    }

    /// The read of the variable `name` at `place`, which was `value`.
    pub(super) fn variable(place: Place, name: &str, value: Option<&str>) -> Self {
        Self::Variable {
            place,
            name: name.into(),
            value: value.map(Into::into),
        }
    }

    /// The read of the fields of the program's type `definition`.
    pub(super) fn fields(definition: &rawr_runtime::type_def::Definition) -> Self {
        Self::Fields {
            identity: rawr_runtime::type_def::Identity::Script(definition.key().clone()),
            schema: definition.schema().clone(),
        }
    }

    /// The read of whether the program's struct `definition` has a field
    /// `name`, which it `found`.
    pub(super) fn field(
        definition: &rawr_runtime::type_def::Definition,
        name: &str,
        found: bool,
    ) -> Self {
        Self::Field {
            identity: rawr_runtime::type_def::Identity::Script(definition.key().clone()),
            name: name.into(),
            found,
        }
    }

    /// The read of the application `item` the registry admits for the
    /// imported call `key`.
    pub(super) fn application(key: [u8; 32], item: &host::item::Definition) -> Self {
        Self::Application {
            key,
            item: application_digest(item),
        }
    }

    /// Whether reading again, from `models`, reads the same.
    fn holds(&self, models: &Models) -> bool {
        match self {
            Self::File { path, bytes } => included(&models.access, path)
                .is_ok_and(|read| <[u8; 32]>::from(Sha256::digest(read)) == *bytes),
            Self::Variable { place, name, value } => {
                place.variable(models, name).as_deref() == value.as_deref()
            }
            Self::Expansion { path, bytes } => std::fs::read(path)
                .is_ok_and(|read| <[u8; 32]>::from(Sha256::digest(read)) == *bytes),
            Self::Fields { identity, schema } => {
                models.schema(identity).is_some_and(|now| now == *schema)
            }
            Self::Field {
                identity,
                name,
                found,
            } => match models.by_identity.get(identity) {
                Some(Nominal::Struct { item, .. }) => {
                    item.fields.iter().any(|field| *field.name.text == **name) == *found
                }
                _ => false,
            },
            Self::Application { key, item } => models
                .host
                .applied(key)
                .is_some_and(|(applied, _)| application_digest(applied) == *item),
            Self::Place => true,
            Self::StdTrait { name, runs } => models.std_traits.contains(name) == *runs,
            Self::TraitFunctions { asked, found } => models.trait_functions_found(asked) == *found,
        }
    }
}

/// The digest of an application's item's contract (`item::Fingerprint`),
/// by its structure: each facade it names by its proof's content digest,
/// rather than by `Debug`, which writes out the facade's whole contract
/// (#2698).
fn application_digest(item: &host::item::Definition) -> [u8; 32] {
    let mut hashed = Hashed(Sha256::new());
    std::hash::Hash::hash(&item.fingerprint(), &mut hashed);
    hashed.0.finalize().into()
}

/// A hasher that writes what it hashes into a SHA-256 digest, for a
/// digest of values whose `Debug` writes out what their `Hash` reads by a
/// digest, as a facade's proof (`application_digest`, `replay::outputs`).
pub(super) struct Hashed(pub(super) Sha256);

impl std::hash::Hasher for Hashed {
    fn finish(&self) -> u64 {
        // Only the digest is read.
        0
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
}

impl Parser<'_> {
    /// Note that the lowering read `read` outside the program, in its
    /// pass's log: a pass that keeps what it lowers keeps it with it.
    pub(super) fn read(&mut self, read: Read) {
        if let Some(imported) = self.imported.as_mut() {
            imported.reads.push(read);
        }
    }

    /// Note that the lowering wrote where its text is into its code, if
    /// it did (`Parser::places`).
    pub(super) fn note_places(&mut self) {
        if self.places.get() {
            self.read(Read::Place);
        }
    }

    /// Note that the lowering read the fields of the program's type
    /// `definition` whole (`Read::Fields`).
    pub(super) fn read_fields(&mut self, definition: &rawr_runtime::type_def::Definition) {
        self.read(Read::fields(definition));
    }
}

/// What one part's lowering made, under the key it was made at.
#[derive(serde::Deserialize, serde::Serialize)]
pub(super) struct Kept {
    key: [u8; 32],
    /// The key's named inputs (D1167.1).
    #[serde(default)]
    parts: Parts,
    pub(super) lowered: Box<[Lowered]>,
    pub(super) uses: Box<[ImportedUse]>,
    pub(super) dependencies: BTreeSet<host::facade::Dependency>,
    /// Each adapter its ops call, a witnessed op's among them (#1734).
    adapters: Box<[host::structural::Definition]>,
    /// Each proof-backed application its ops call. Its identity covers
    /// the crates the proof reads, so an edit to one of them names
    /// another, which the next runner admits in its place.
    applications: Box<[[u8; 32]]>,
    pub(super) outside: Outside,
    /// Each instance its bodies' calls looked up, with its digest as they
    /// read it (`Instances::looked`): it is reused only while each is the
    /// same, whatever instances their templates gain at other types,
    /// which its key leaves out (D1167.2).
    #[serde(default)]
    looked: Box<[Looked]>,
    /// Which source each id it holds named when it was kept, which a
    /// reuse rewrites to the current compile's (D1167.4).
    #[serde(default)]
    origins: Origins,
    /// Each declaration its source's names reached, with its digest as it
    /// read it: it is reused only while its names reach each as it was,
    /// and no other, which its key leaves out (D1167.2). It shares the
    /// list its site's names reach in the compile that kept or reused it
    /// (`Interface::reached_at`), never a copy; a file holds their
    /// digest alone (`Lookups`).
    #[serde(default)]
    reached: Lookups,
    /// A body's lines when it was kept, from its name's to its body's
    /// last (`Body::lines`): a body a save moves by whole lines is read
    /// where it now is (`Kept::moved`). `None` for a part's.
    #[serde(default)]
    lines: Option<(u32, u32)>,
    /// What the compile parsed of the part's text (#1877). A runner's
    /// file holds none: its first compile parses the text again.
    #[serde(skip)]
    parsed: Option<Parsed>,
}

impl Kept {
    /// This body's lowering where the body now is, on `lines`, read
    /// against `engine` for a compile against `carrier`: each place it
    /// holds of the body moved by as many lines as the body (D1167.2).
    /// `Err` says what keeps it where it was: a place its code writes as
    /// text or a number, or a place outside the body, which the save may
    /// have moved otherwise.
    fn moved(
        &self,
        (registry, carrier): (&host::Registry, Option<[u8; 32]>),
        lines: (u32, u32),
    ) -> Result<Self, &'static str> {
        let Some(was) = self.lines else {
            return Err("where it is");
        };
        if self
            .outside
            .reads
            .iter()
            .any(|read| matches!(read, Read::Place))
        {
            return Err("where its text is, which its code writes");
        }
        if self.origins.writes_places() {
            return Err("an opaque output's place its code writes");
        }
        let by = i32::try_from(i64::from(lines.0) - i64::from(was.0)).map_err(|_| "where it is")?;
        // Its lookups hold no place: they stay shared, never written out
        // and read back.
        let mut shell = self.copied();
        shell.reached = Lookups::default();
        let (moved, outside) = Disk::in_memory(registry, carrier, || {
            let bytes = rmp_serde::to_vec(&shell).ok()?;
            Some(rawr_runtime::types::position::shifted(
                was.0..=was.1,
                by,
                || rmp_serde::from_slice::<Self>(&bytes).ok(),
            ))
        })
        .ok_or("where it is")?;
        let mut moved = moved.ok_or("where it is")?;
        if outside {
            return Err("a place outside it its code holds");
        }
        moved.reached = self.reached.clone();
        for lowered in &mut moved.lowered {
            for declared in &mut lowered.declared {
                let line = u32::try_from(declared.line).unwrap_or(0);
                if (was.0..=was.1).contains(&line) {
                    declared.line =
                        usize::try_from(i64::from(line) + i64::from(by)).unwrap_or(declared.line);
                } else if declared.line != 0 {
                    return Err("a place outside it its code holds");
                }
            }
        }
        moved.lines = Some(lines);
        Ok(moved)
    }

    /// Whether `other`, kept under the same key, is a lowering of the same
    /// reads, which this one replaces.
    fn same(&self, other: &Self) -> bool {
        self.looked == other.looked && self.reached.same(&other.reached)
    }

    /// A copy of it without what the compile parsed of its text, which no
    /// file holds.
    fn copied(&self) -> Self {
        Self {
            key: self.key,
            parts: self.parts.clone(),
            lowered: self.lowered.clone(),
            uses: self.uses.clone(),
            dependencies: self.dependencies.clone(),
            adapters: self.adapters.clone(),
            applications: self.applications.clone(),
            outside: self.outside.clone(),
            looked: self.looked.clone(),
            origins: self.origins.clone(),
            reached: self.reached.clone(),
            lines: self.lines,
            parsed: None,
        }
    }

    /// Whether `registry`'s runner admitted each adapter and application
    /// the kept ops call.
    fn admitted(&self, registry: &host::Registry) -> bool {
        self.adapters
            .iter()
            .all(|adapter| registry.admits_structural(adapter))
            && self
                .applications
                .iter()
                .all(|application| registry.admits_application(application))
    }
}

/// What one part's lowering did outside the program as it lowered it.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(super) struct Outside {
    /// The allocations it charged, in order.
    pub(super) charges: Box<[Charge]>,
    reads: Box<[Read]>,
}

impl Outside {
    /// The allocations a lowering charged, and what it read.
    pub(super) fn new(charges: Vec<Charge>, reads: Vec<Read>) -> Self {
        Self {
            charges: charges.into_boxed_slice(),
            reads: reads.into_boxed_slice(),
        }
    }

    /// What the lowering read outside the program.
    pub(super) fn reads(&self) -> &[Read] {
        &self.reads
    }

    /// Whether each of its reads reads the same again, from `models`.
    fn holds(&self, models: &Models) -> bool {
        self.reads.iter().all(|read| read.holds(models))
    }

    /// What the first of its reads that reads otherwise now reads, by
    /// what it is (D1167.1).
    fn changed(&self, models: &Models) -> &'static str {
        match self.reads.iter().find(|read| !read.holds(models)) {
            Some(Read::File { .. }) => "a file it included",
            Some(Read::Variable { .. }) => "a variable it read",
            Some(Read::Expansion { .. }) => "a crate macro's kept expansion",
            Some(Read::Fields { .. }) => "a struct's fields it read whole",
            Some(Read::Field { .. }) => "whether a struct has a field",
            Some(Read::Application { .. }) => "an application the registry admits",
            Some(Read::Place) => "where its text is",
            Some(Read::StdTrait { .. }) => "whether the runtime runs a std trait it asked of",
            Some(Read::TraitFunctions { .. }) => "the functions of a trait impl it looked up",
            None => "nothing it read outside the program",
        }
    }

    /// Name in `named` each kept expansion source the lowering read.
    pub(super) fn name(&self, named: &mut Named) {
        name(&self.reads, named);
    }

    /// Charge `allocation` again what the lowering charged.
    pub(super) fn charge(
        &self,
        allocation: &mut dyn host::ImportAllocation,
    ) -> Result<(), rawr_import_vocabulary::Error> {
        self.charges.iter().try_for_each(|&(items, bytes)| {
            allocation
                .retain_checked(items, bytes)
                .map_err(rawr_resolve::imported_refusal)
        })
    }
}

/// Name in `named` each kept expansion source among `reads`.
pub(super) fn name(reads: &[Read], named: &mut Named) {
    for read in reads {
        if let Read::Expansion { path, .. } = read {
            named.name(path);
        }
    }
}

/// What reveal's reading of one body found (`instance_round`,
/// `body_templates`).
#[derive(Clone, Default, serde::Deserialize, serde::Serialize)]
pub(super) struct Found {
    /// Each call of a template the body makes: the template, the types
    /// the call gives, and the call's span.
    pub(super) calls: Vec<(rawr_runtime::item::Key, Vec<Ty>, Span)>,
    pub(super) impl_uses: Vec<ImplUse>,
    /// Whether the body, read with its parameters erased, touches a
    /// crate's types (`reaches_host`).
    pub(super) reaches: bool,
    /// Each template whose instances the reading read: each its calls
    /// bind, the calls it keeps no record of among them (`called_templates`).
    pub(super) templates: BTreeSet<rawr_runtime::item::Key>,
    /// Each instance a demand read looked up, by its template and its
    /// types' names: it reads these of its templates' instances, not each
    /// template's whole list (D1166.3).
    #[serde(default)]
    pub(super) bound: super::demand::BoundInstances,
    /// Each opened impl of a crate trait a settled use of the trait fits,
    /// with the parameters it fixes: a demand read's seed (decision 3).
    #[serde(default)]
    pub(super) seeds: Vec<super::demand::Seed>,
    /// What a demand read of a template at fixed types found (D1166.3).
    #[serde(default)]
    pub(super) demand: Option<super::demand::Read>,
    /// The crate trait each call on a template's parameter selects
    /// through the parameter's bound, from its generic read
    /// (`select_templates`).
    #[serde(default)]
    pub(super) selections: Option<super::instances::Selections>,
    /// The native uses that generic read reached.
    #[serde(default)]
    pub(super) ahead: Vec<ImportedUse>,
    /// Each call of a crate function no facade holds that the body
    /// makes, by where it starts, with the function's path
    /// (`Import::CrateSource`): the verdict runs it from source.
    #[serde(default)]
    pub(super) crate_sources: Vec<(rawr_runtime::Position, ImmutableString)>,
    /// The native uses a body makes at type arguments, which the reveal
    /// decides each by the verdict (D1186.2).
    #[serde(default)]
    pub(super) natives: Vec<ImportedUse>,
    /// The hidden type the body binds its opaque output to, where the
    /// reading comes before the output's reveal (D1200.2).
    #[serde(default)]
    pub(super) revealing: Option<rawr_import_vocabulary::classify::representability::convert::Type>,
}

/// What reveal's reading of one body found, kept under its key with what
/// the reading did outside the program.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
struct Scanned {
    found: Found,
    outside: Outside,
    /// The digest of each of `found`'s templates' instances as the
    /// reading read them (`Instances`): it is reused only while each is
    /// the same.
    instances: Box<[(rawr_runtime::item::Key, Option<[u8; 32]>)]>,
    /// Each instance a demand read looked up, with its digest as the read
    /// read it (`Instances::looked`): it is reused only while each is the
    /// same (D1166.3).
    #[serde(default)]
    looked: Box<[Looked]>,
    /// What else it read of the program, beyond what its key names
    /// (`Pass::stamp`): it is reused only while that is the same.
    #[serde(default)]
    stamp: [u8; 32],
    /// The named inputs of `stamp` (`Pass::stamp`), which a demand read
    /// that misses under the same key in a later runner names the first
    /// of that differed by (D1167.1); none for another reading.
    #[serde(default)]
    stamped: Parts,
    /// Which source and impl each id `found` holds named when it was
    /// read, which a reuse rewrites to the current compile's (D1167.4).
    #[serde(default)]
    origins: Origins,
    /// Each declaration the names of its body's source reached, with its
    /// digest as it read it: it is reused only while they reach each as
    /// it was, and no other, which its key leaves out (D1167.2). None for
    /// a demand read, which its stamp names what it reads of. Each reading
    /// of one source in one pass shares its pass's list, and a key's file
    /// holds the list's digest alone (`Lookups`).
    #[serde(default)]
    reached: Lookups,
    /// The body's lines when it was read, from its name's to its body's
    /// last (`Body::lines`): a body a save moves by whole lines is read
    /// where it now is (`Scanned::moved`). `None` for a demand read's.
    #[serde(default)]
    lines: Option<(u32, u32)>,
    /// Whether this reveal read or reused it.
    #[serde(skip)]
    used: bool,
    /// Whether this reveal read it, or reused it while its names reached
    /// each declaration as it read them: a later round of the reveal
    /// reuses it while they still do, beside the declarations a round's
    /// pieces add (`Lookups::within`). An earlier reveal's or a file's
    /// reading is reused only while they reach those alone.
    #[serde(skip)]
    current: bool,
    /// How many reveals in a row went by since one read or reused it: one
    /// neither this reveal nor the one before used is gone once this one
    /// succeeds (`Readings::succeeded`).
    #[serde(skip)]
    unused: u8,
}

impl Scanned {
    /// Whether `other`, kept under the same key, is a reading of the same
    /// reads, which this one replaces: the same instances, lookups and
    /// stamp, and each declaration its names reached as it reached it. A
    /// round that a piece joined reaches what the round before didn't, so
    /// each round's reading is kept beside the others, and a later
    /// runner's same round finds its own (#2698).
    fn same(&self, other: &Self) -> bool {
        self.stamp == other.stamp
            && self.instances == other.instances
            && self.looked == other.looked
            && self.reached.same(&other.reached)
    }

    /// This reading where its body now is, on `lines`, read against
    /// `engine` for a compile against `carrier`: each place it holds of
    /// the body moved by as many lines as the body (D1167.2). `Err` says
    /// what keeps it where it was: a place its found code writes, or a
    /// place outside the body, which the save may have moved otherwise.
    fn moved(
        &self,
        (registry, carrier): (&host::Registry, Option<[u8; 32]>),
        lines: Option<(u32, u32)>,
    ) -> Result<Self, &'static str> {
        let (Some(was), Some(lines)) = (self.lines, lines) else {
            return Err("where it is");
        };
        if self
            .outside
            .reads
            .iter()
            .any(|read| matches!(read, Read::Place))
        {
            return Err("where its text is, which its code writes");
        }
        if self.origins.writes_places() {
            return Err("an opaque output's place its code writes");
        }
        let by = i32::try_from(i64::from(lines.0) - i64::from(was.0)).map_err(|_| "where it is")?;
        let (moved, outside) = Disk::in_memory(registry, carrier, || {
            let bytes = rmp_serde::to_vec(self).ok()?;
            Some(rawr_runtime::types::position::shifted(
                was.0..=was.1,
                by,
                || rmp_serde::from_slice::<Self>(&bytes).ok(),
            ))
        })
        .ok_or("where it is")?;
        let mut moved = moved.ok_or("where it is")?;
        if outside {
            return Err("a place outside it it holds");
        }
        moved.lines = Some(lines);
        moved.used = self.used;
        moved.current = self.current;
        moved.unused = self.unused;
        moved.reached = self.reached.clone();
        Ok(moved)
    }
}

/// A key's readings a save hands its disk's thread to write
/// (`Readings::succeeded`), each by its key, as its file holds them: each
/// one's lookups by their digest alone (`Lookups`).
#[derive(serde::Serialize)]
struct Keeping(Vec<([u8; 32], Scanned)>);

/// What a key's file of readings holds.
type Stored = Vec<([u8; 32], Scanned)>;

impl Keeping {
    /// These readings, and each of `held`, what the key's file holds, that
    /// none of these is (`Scanned::same`): a file keeps what every runner
    /// and round kept under its key, each valid by its reads, and retired
    /// only by a reading made again in its place, never by its age, so a
    /// later runner's round finds the reading an earlier runner's same
    /// round kept after a later round wrote the file (#2698).
    fn joined(mut self, held: Option<Stored>) -> Self {
        for (key, scanned) in held.unwrap_or_default() {
            if !self
                .0
                .iter()
                .any(|(kept, keeping)| *kept == key && keeping.same(&scanned))
            {
                self.0.push((key, scanned));
            }
        }
        self
    }
}

/// What a compiler keeps of its lowerings from one compile of a program to
/// the next: a runner's, in its compile cache (`resident::Cache`), or an
/// owner's check's (`import::Kept`). Its owner lends it to each compile.
pub struct Lowerings {
    /// Each part's lowering, by its source's identity, never its place in
    /// the program (D1167.4).
    kept: BTreeMap<(Box<str>, Part), Kept>,
    /// Reveal's readings, by their keys.
    scanned: BTreeMap<[u8; 32], Vec<Scanned>>,
    /// What the last interfaces made: the outlines of the sources' texts,
    /// the digests of the items (#1878) and of the instances, and the
    /// walks over the items.
    remembered: Remembered,
    /// What the last interface read of the native surface, by how many
    /// facades the compiling engine held when it was read: a runner's
    /// image doesn't change while it runs (#1725).
    native: Option<(usize, rawr_runtime::Shared<Native>)>,
    /// What the last interface read that a compile's rounds keep, by what
    /// it read that they may change (#2698).
    base: Option<(Stamp, Base)>,
    /// The identity of the native carrier of the compile they are lent
    /// to, `None` for a compile with no carrier, as a check's.
    carrier: Option<[u8; 32]>,
    /// The registry the compile they are lent to runs against, when it
    /// isn't its engine's, as a check's (`over`).
    host: Option<rawr_runtime::Shared<host::Registry>>,
    /// How many sources this compiler's compiles lowered rather than
    /// reusing what an earlier compile lowered.
    lowered: usize,
    /// Each body's lowering, by its key (`Session::body_key`), which a
    /// part lowered again reuses for each body whose own text and reads
    /// are as they were (D1152.2).
    bodies: Bodies,
    /// Under `RAWR_VERBOSE`, the inputs of each body's key the compiles
    /// before made, by the body's identity (`BodyKey`), which a body that
    /// misses is told apart from (D1167.1).
    body_parts: BTreeMap<Box<str>, Parts>,
    /// How many bodies this compiler's compiles lowered rather than
    /// reusing what an earlier compile lowered.
    bodies_lowered: usize,
    /// How many sources' bodies this compiler's reveals read rather than
    /// reusing what an earlier reveal read.
    revealed: usize,
    /// What each source's check of the program found (`Checks`), by the
    /// source's identity: a round that opens more modules moves the
    /// others' places in the program, not their identities.
    checks: BTreeMap<Box<str>, Checked>,
    /// Where each source's check is kept beyond the process, in rawr's
    /// home: a crate module's check at one configuration is made once for
    /// every start of every project (#2698).
    checks_disk: Option<Disk>,
    /// How many sources this compiler's checks lowered rather than
    /// reusing what an earlier check found.
    checked: usize,
    /// What each body's check found, by its key (`Checks::body_key`),
    /// which a source checked again reuses for each body whose own text
    /// and reads are as they were (#2736).
    checked_bodies: BTreeMap<[u8; 32], BodyChecked>,
    /// How many bodies this compiler's checks lowered rather than reusing
    /// what an earlier check found of them.
    bodies_checked: usize,
    /// Where a runner keeps them for the next runner (#1638).
    disk: Option<Disk>,
    /// What `disk` holds of each source this compiler's compiles reached,
    /// read the first time one reached it (`Loaded`).
    loaded: Loaded,
    /// Under `RAWR_VERBOSE`, the inputs of each reading's key and stamp
    /// as the reveals before read them, by the reading's identity, which
    /// a reading that misses is told apart from (D1167.1).
    readings_read: BTreeMap<[u8; 32], Vec<Parts>>,
    /// The kept expansion sources each lowering its compiles made or
    /// reused read, which its owner prunes by once a check passes.
    named: Named,
    /// The instances this compiler's successful compiles added, which each
    /// later compile adds again (D1165.1): a from-source crate item belongs
    /// to the runner, its instances included.
    carried: Vec<super::CarriedInstance>,
    /// The same instances, which a carried one is found among.
    carried_set: std::collections::HashSet<super::CarriedInstance>,
    /// The instances the last compile's rounds added, carried once that
    /// compile succeeds.
    added: Option<Vec<super::CarriedInstance>>,
    /// Each crate operation and prelude op this compiler's successful
    /// compiles registered, by its name, which each later compile registers
    /// too (D1165.1): a value a native holder keeps may call it, as a held
    /// container's class calls the `container::rounded_box` it was styled
    /// by.
    carried_ops: BTreeMap<ImmutableString, ExecutableOp>,
    /// The crate operations the last compile registered, carried once that
    /// compile succeeds.
    registered: Option<BTreeMap<ImmutableString, ExecutableOp>>,
    /// What the last successful reveal asked for, in order, which the next
    /// one replays while the program differs only inside bodies whose
    /// readings find what they found (`replay`, #2698).
    transcript: Option<replay::Transcript>,
    /// How the last reveal found what it found.
    revealing: Option<Revealing>,
    /// What each function of a crate-source module read in the last
    /// reveal's last pass (`item_keys`).
    #[cfg(any(test, feature = "test-fixtures"))]
    item_keys: Option<super::fixtures::Keys>,
    /// Each body its compiles read or lowered afresh, in order (`afresh`).
    #[cfg(any(test, feature = "test-fixtures"))]
    afresh: Vec<Box<str>>,
}

impl Lowerings {
    /// No lowering kept yet.
    pub fn new() -> Self {
        Self {
            kept: BTreeMap::new(),
            scanned: BTreeMap::new(),
            remembered: Remembered::new(),
            native: None,
            base: None,
            carrier: None,
            host: None,
            lowered: 0,
            bodies: BTreeMap::new(),
            body_parts: BTreeMap::new(),
            bodies_lowered: 0,
            revealed: 0,
            checks: BTreeMap::new(),
            checks_disk: None,
            checked: 0,
            checked_bodies: BTreeMap::new(),
            bodies_checked: 0,
            disk: None,
            loaded: Loaded::default(),
            readings_read: BTreeMap::new(),
            named: Named::new(),
            carried: Vec::new(),
            carried_set: std::collections::HashSet::new(),
            added: None,
            carried_ops: BTreeMap::new(),
            registered: None,
            transcript: None,
            revealing: None,
            #[cfg(any(test, feature = "test-fixtures"))]
            item_keys: None,
            #[cfg(any(test, feature = "test-fixtures"))]
            afresh: Vec::new(),
        }
    }

    /// What each function and method of a crate-source module read in the
    /// last reveal's last pass (`fixtures::Keys::items`).
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn item_keys(&self) -> Option<&super::fixtures::Keys> {
        self.item_keys.as_ref()
    }

    /// Each body its compiles read or lowered rather than reusing what an
    /// earlier compile kept, in order: a reading by its key, as `read
    /// <key>`, a lowering by its key and source, as `lowered <key> in
    /// <source>`.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn afresh(&self) -> &[Box<str>] {
        &self.afresh
    }

    /// How the last successful reveal lent these found what it found: by
    /// replaying the one before, or by reading its bodies (#2698).
    pub fn revealing(&self) -> Option<&Revealing> {
        self.revealing.as_ref()
    }

    /// Forget the last reveal's transcript: the next reveal reads its
    /// bodies as a full one does, as an independent compiler's whose
    /// lowerings carry the same instances.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub fn forget_reveal(&mut self) {
        self.transcript = None;
    }

    /// The instances this compiler's earlier successful compiles added
    /// (D1165.1).
    pub fn carried(&self) -> &[super::CarriedInstance] {
        &self.carried
    }

    /// Carry the instances the last compile's rounds added to the next
    /// compiles, now that the compile succeeded (D1165.1).
    pub fn carry(&mut self) {
        if let Some(registered) = self.registered.take() {
            self.carried_ops.extend(registered);
        }
        let Some(added) = self.added.take() else {
            return;
        };
        for demand in added {
            if !self.carried_set.contains(&demand) {
                self.carried_set.insert(demand.clone());
                self.carried.push(demand);
            }
        }
    }

    /// These lowerings, lent to a compile against `carrier`, its
    /// compiler's native carrier's identity, or `None` for a compile with
    /// no carrier: what each source reads and each file may name holds it.
    pub fn lend(&mut self, carrier: Option<[u8; 32]>) -> &mut Self {
        self.carrier = carrier;
        self.base = None;
        let disks = [self.disk.as_mut(), self.checks_disk.as_mut()];
        for disk in disks.into_iter().flatten() {
            disk.serve(carrier);
        }
        self
    }

    /// Lend them to a compile against `host`, the registry its program's
    /// facades are installed in: what their disks keep may name its
    /// facades and types, as a check's that installs the crates' facades
    /// in a registry of its own does (#2736).
    pub(super) fn over(&mut self, host: &rawr_runtime::Shared<host::Registry>) {
        self.host = Some(rawr_runtime::Shared::clone(host));
        let disks = [self.disk.as_mut(), self.checks_disk.as_mut()];
        for disk in disks.into_iter().flatten() {
            disk.serve_over(host);
        }
    }

    /// The registry the compile they are lent to runs against: `engine`'s
    /// unless they were lent over another (`over`).
    pub(super) fn registry(&self, engine: &Engine) -> rawr_runtime::Shared<host::Registry> {
        self.host
            .clone()
            .unwrap_or_else(|| engine.host_registry().share())
    }

    /// Keep each lowering and reading in `disk` as well, where this
    /// compiler's first compile finds what an earlier runner kept.
    pub fn store(&mut self, disk: Disk) {
        self.disk = Some(disk);
    }

    /// Keep each source's check in `disk` as well, where a check finds
    /// what an earlier one in any process kept under the same key.
    pub fn store_checks(&mut self, disk: Disk) {
        self.checks_disk.get_or_insert(disk);
    }

    /// How many sources this compiler's compiles lowered so far.
    pub fn lowered(&self) -> usize {
        self.lowered
    }

    /// How many bodies this compiler's compiles lowered so far, rather
    /// than reusing an earlier compile's lowering of the body.
    pub fn bodies_lowered(&self) -> usize {
        self.bodies_lowered
    }

    /// How many times this compiler's interfaces walked the program's
    /// declarations so far, rather than reusing an earlier walk (D1152.2).
    pub fn walks_made(&self) -> usize {
        self.remembered.walks_made()
    }

    /// How many sources' bodies this compiler's reveals read so far.
    pub fn revealed(&self) -> usize {
        self.revealed
    }

    /// How many sources this compiler's checks lowered so far.
    pub fn checked(&self) -> usize {
        self.checked
    }

    /// How many bodies its checks lowered so far, rather than reusing what
    /// an earlier check found of them (#2736).
    pub fn bodies_checked(&self) -> usize {
        self.bodies_checked
    }

    /// The kept expansion sources its compiles read since its owner last
    /// pruned by them.
    pub fn named(&mut self) -> &mut Named {
        &mut self.named
    }

    /// Count `sources` a check of the program lowered, rather than
    /// reusing an earlier check's lowering.
    pub(super) fn count_checked(&mut self, sources: usize) {
        self.checked += sources;
    }
}

impl Default for Lowerings {
    fn default() -> Self {
        Self::new()
    }
}

/// What a runner's disk holds under the keys its compiler's compiles
/// looked up, each key's file read the first time a compile looks the key
/// up, whichever compile that is (#2698): a growth round's crate module,
/// which the runner's first compile didn't hold, finds what an earlier
/// runner kept of it, and no compile reads what its source holds under
/// keys it never looks up. What it holds is valid by its keys and reads,
/// as what a compile keeps in memory is, and a compile takes what it
/// reuses out of it.
#[derive(Default)]
struct Loaded {
    /// Each key whose file was read, with what it holds.
    read: BTreeSet<(Held, [u8; 32])>,
    /// Each source whose file of an earlier format, all its readings or
    /// bodies in one, was removed, by its identity and what it held.
    retired: BTreeSet<(Box<str>, Held)>,
    /// Under `RAWR_VERBOSE`, each key whose file is there but doesn't
    /// decode, which a miss under it says (D1167.1).
    undecoded: BTreeSet<[u8; 32]>,
    /// The bodies' lowerings, by their keys, each key's read otherwise.
    bodies: BTreeMap<[u8; 32], Vec<(Box<str>, Kept)>>,
}

/// What a key's file a runner reads once holds (`Loaded::read`).
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
enum Held {
    Readings,
    Bodies,
}

impl Held {
    /// The kind of a key's file of these.
    const fn keyed(self) -> disk::Kind {
        match self {
            Self::Readings => disk::Kind::Reading,
            Self::Bodies => disk::Kind::Body,
        }
    }

    /// The kind of a source's file of these all, as an earlier format
    /// kept them.
    const fn whole(self) -> disk::Kind {
        match self {
            Self::Readings => disk::Kind::Readings,
            Self::Bodies => disk::Kind::Bodies,
        }
    }
}

impl Loaded {
    /// What `disk` holds of `held` under `key` of the source `identity`,
    /// the first time this asks: `None` after, or when it holds nothing
    /// this runner reads.
    fn read<T: serde::de::DeserializeOwned>(
        &mut self,
        (engine, disk): (&Engine, &mut Disk),
        identity: &str,
        held: Held,
        key: &[u8; 32],
    ) -> Option<T> {
        if !self.read.insert((held, *key)) {
            return None;
        }
        let entry = disk::Entry {
            identity,
            kind: held.keyed(),
            key,
        };
        let read = disk.read::<T>(engine, entry);
        if read.is_none() && rawr_resolve::miss::verbose() && disk.holds(entry) {
            self.undecoded.insert(*key);
        }
        read
    }

    /// Read `held`'s file under `key` again the next time it is asked
    /// for: memory dropped what this runner read of it.
    fn forget(&mut self, held: Held, key: &[u8; 32]) {
        self.read.remove(&(held, *key));
    }

    /// Write `value` as `held`'s file under `key` of the source
    /// `identity`, joined with what it holds (`Disk::join_later`), and
    /// remove the source's file of an earlier format the first time.
    fn write<N, O>(
        &mut self,
        (engine, disk): (&Engine, &mut Disk),
        (identity, held, key): (&str, Held, &[u8; 32]),
        value: N,
        join: impl FnOnce(N, Option<O>) -> N + Send + 'static,
    ) where
        N: serde::Serialize + Send + 'static,
        O: serde::de::DeserializeOwned,
    {
        if self.retired.insert((identity.into(), held)) {
            disk.remove_later(disk::Entry {
                identity,
                kind: held.whole(),
                key: &EACH_KEYED,
            });
        }
        let entry = disk::Entry {
            identity,
            kind: held.keyed(),
            key,
        };
        disk.join_later(engine, entry, value, join);
    }
}

/// One reveal's use of its compiler's kept readings (`Scanned`). What it
/// keeps goes back to the compiler's lowerings when it drops: on a failed
/// reveal, with what the earlier reveal kept of the bodies it didn't reach.
pub(super) struct Readings<'e> {
    engine: &'e Engine,
    lowerings: &'e mut Lowerings,
    /// The pass over the program under way; `None` when nothing is kept.
    pass: Option<Pass>,
    /// The sources of the program of the pass under way by their
    /// identities, which a kept reading's ids are rebased to.
    identities: Option<Identities>,
    /// The readings under each key, one for each set of instances the
    /// templates its calls bind had when it was read: a later round, or a
    /// later save's same round, finds the one it reads again.
    earlier: BTreeMap<[u8; 32], Vec<Scanned>>,
    kept: BTreeMap<[u8; 32], Vec<Scanned>>,
    read: BTreeSet<source::Id>,
    /// Each key a reading of this reveal was read afresh under, with its
    /// source: its file is written once the reveal succeeds.
    made: BTreeMap<[u8; 32], source::Id>,
    /// Each key whose file this reveal read again, as one whose readings
    /// an earlier reveal dropped from memory: at most once a reveal.
    reread: BTreeSet<[u8; 32]>,
    /// Under `RAWR_VERBOSE`, the inputs of each reading this reveal read,
    /// by its identity (`Lowerings::readings_read`).
    parts: BTreeMap<[u8; 32], Vec<Parts>>,
    /// What this reveal's readings reused and missed (D1167.1).
    misses: Misses,
    /// What this reveal's demand reads reused and missed.
    demand_misses: Misses,
    /// What this reveal's template selections reused and missed.
    selection_misses: Misses,
    /// The instances this reveal's rounds added (D1165.1), which the
    /// lowerings carry once the compile succeeds.
    added: Vec<super::CarriedInstance>,
    /// Each carried instance a round of this reveal found listed or
    /// added, by its place among the carried ones: a later round, whose
    /// program lists it, doesn't look at it again.
    listed: BTreeSet<usize>,
    /// What it replays of the last reveal, and what it keeps for the next.
    replay: replay::Replay,
    /// Each body's own text, with where it is ([`Self::own`]).
    owns: HashMap<rawr_runtime::item::Key, (OwnAt, std::sync::Arc<Own>)>,
    /// Each body whose last reading met a use whose item no piece declared
    /// yet: a later round reuses a reading of it only while its names
    /// reach each declaration as they did, and no other (`Self::waits`).
    waiting: BTreeSet<rawr_runtime::item::Key>,
}

/// A source's file of readings or of bodies' lowerings holds each one's
/// own key (`Readings::read`, `Session::reuse_body`).
const EACH_KEYED: [u8; 32] = [0; 32];

/// What a reveal's pass over the program reads of it.
struct Pass {
    interface: Interface,
    /// The instance each body's calls take, which its reading reads.
    calls: Calls,
    /// Each template's instances, which a reading reads of each template
    /// its calls bind.
    instances: Instances,
    /// Each site's inputs so far: what its bodies' readings read of it
    /// (`Interface::site`).
    sources: BTreeMap<Site, Parts>,
    /// Where each source's function and method bodies are, which its
    /// outline leaves out (`reading_inputs`), once asked.
    spans: Option<BTreeMap<source::Id, Vec<Span>>>,
    /// Each site's inputs so far as a demand read reads it: its text and
    /// what its bodies read of the program, not where it is in it.
    texts: BTreeMap<Site, Parts>,
}

/// What a reveal's pass reads its bodies for.
#[derive(Clone, Copy)]
pub(super) enum Purpose<'a> {
    /// The templates each calls (`instance_round`).
    Calls,
    /// Whether it touches a crate's types with its parameters erased
    /// (`body_templates`).
    Erased,
    /// A template's native uses at the runner's fixed types
    /// (`demand::read`), kept by the template and those types alone.
    Demand(&'a super::demand::Node),
    /// The crate trait each call on a template's parameter selects
    /// (`select_templates`).
    Selection,
}

/// What reading each of `bodies` with `read` finds, in their order:
/// `readings`' ([`Readings::read_each`]), or read afresh without them.
/// `read` reads the body at a place of `bodies`.
pub(super) fn read_each(
    readings: Option<&mut Readings<'_>>,
    bodies: &[(Reading<'_>, &BodySourced)],
    models: &Models,
    allocation: &mut dyn host::ImportAllocation,
    read: &(impl Fn(
        usize,
        &mut dyn host::ImportAllocation,
        &mut Vec<Read>,
    ) -> Result<Found, rawr_import_vocabulary::Error>
          + Sync),
) -> Vec<Result<Found, rawr_import_vocabulary::Error>> {
    if let Some(readings) = readings {
        return readings.read_each(bodies, models, allocation, read);
    }
    let owner = allocation.support_owner();
    let places = (0..bodies.len()).collect::<Vec<_>>();
    wave::each(&places, |&at| {
        Raw::of(owner.clone(), |allocation, reads| {
            read(at, allocation, reads)
        })
    })
    .into_iter()
    .map(|raw| {
        raw.charged(allocation, &mut Named::default())
            .map(|(found, _)| found)
    })
    .collect()
}

/// Where a body's own text is: its source and its span there.
type OwnAt = (source::Id, Option<Span>);

/// What looking a body's reading up gives (`Readings::look`).
enum Answer {
    /// What a kept reading of it found.
    Kept(Found),
    /// Nothing kept answers it: it is read, for what this says.
    Wanted(Wanted),
}

/// What a body is read for, which `Readings::commit` does with what its
/// reading finds.
enum Wanted {
    /// The reveal replays the last one, whose step this body, which the
    /// save edited, may still find.
    Edited {
        step: std::sync::Arc<replay::Step>,
        asked: (replay::Asked, [u8; 32]),
        slot: replay::Slot,
    },
    /// Nothing is kept.
    Unkept,
    /// A kept reading was reused beside a later round's pieces, which a
    /// check reads again (`checked`).
    Checked(Found),
    /// Nothing kept under its key reads the same: it is kept there.
    Missed {
        asked: (replay::Asked, [u8; 32]),
        slot: replay::Slot,
        under: Under,
    },
}

impl Wanted {
    const fn edited(&self) -> bool {
        matches!(self, Self::Edited { .. })
    }
}

/// What a reading is kept under (`Scanned`).
struct Under {
    key: [u8; 32],
    stamp: [u8; 32],
    stamped: Parts,
    reached: Lookups,
    lines: Option<(u32, u32)>,
}

/// What one body's reading, or its lowering, did and gave, apart from the
/// compile it is of: what it charges and asks are recorded, for the
/// compile's own thread to take in the program's order.
pub(super) struct Raw<T = Result<Found, rawr_import_vocabulary::Error>> {
    made: T,
    charges: Vec<Charge>,
    reads: Vec<Read>,
}

impl<T> Raw<T> {
    /// What `read` gives, charging an allocation whose support `owner`
    /// holds.
    pub(super) fn of(
        owner: Option<rawr_runtime::keep::Keep>,
        read: impl FnOnce(&mut dyn host::ImportAllocation, &mut Vec<Read>) -> T,
    ) -> Self {
        let mut charging = Charging {
            charges: Vec::new(),
            owner,
        };
        let mut reads = Vec::new();
        let asking = Asking::begin();
        let made = read(&mut charging, &mut reads);
        reads.extend(asking.end());
        Self {
            made,
            charges: charging.charges,
            reads,
        }
    }
}

impl<T> Raw<T> {
    /// What it gave, the allocations it charged and what it read outside
    /// the program, which the result being made on this thread asks too.
    pub(super) fn apart(self) -> (T, Vec<Charge>, Vec<Read>) {
        self.reads.iter().for_each(Asking::again);
        (self.made, self.charges, self.reads)
    }
}

impl Raw {
    /// What the reading found, with what it read outside the program,
    /// each kept expansion source among it named in `named`: charged to
    /// `allocation`, which refuses it as it would have while it was read.
    pub(super) fn charged(
        self,
        allocation: &mut dyn host::ImportAllocation,
        named: &mut Named,
    ) -> Result<(Found, Outside), rawr_import_vocabulary::Error> {
        let (made, charges, reads) = self.apart();
        name(&reads, named);
        let outside = Outside::new(charges, reads);
        outside.charge(allocation)?;
        Ok((made?, outside))
    }
}

/// An allocation that records what is charged to it, which the compile's
/// own thread charges its allocation ([`Raw`]).
struct Charging {
    charges: Vec<Charge>,
    owner: Option<rawr_runtime::keep::Keep>,
}

impl host::ImportAllocation for Charging {
    fn retain_checked(
        &mut self,
        items: Option<usize>,
        bytes: Option<usize>,
    ) -> Result<(), host::Error> {
        self.charges.push((items, bytes));
        Ok(())
    }

    fn support_owner(&self) -> Option<rawr_runtime::keep::Keep> {
        self.owner.clone()
    }
}

impl<'e> Readings<'e> {
    /// The readings of a reveal lent `lowerings`, a compiler's that
    /// compiles or checks the program again on each save.
    pub(super) fn open(engine: &'e Engine, lowerings: &'e mut Lowerings) -> Self {
        lowerings.remembered.begin();
        let mut earlier = std::mem::take(&mut lowerings.scanned);
        for scanned in earlier.values_mut().flatten() {
            scanned.current = false;
        }
        let replay = replay::Replay::new(lowerings.transcript.take());
        Self {
            engine,
            lowerings,
            pass: None,
            identities: None,
            earlier,
            kept: BTreeMap::new(),
            read: BTreeSet::new(),
            made: BTreeMap::new(),
            reread: BTreeSet::new(),
            parts: BTreeMap::new(),
            misses: Misses::new(Family::Reading),
            demand_misses: Misses::new(Family::Demand),
            selection_misses: Misses::new(Family::Selection),
            added: Vec::new(),
            listed: BTreeSet::new(),
            replay,
            owns: HashMap::new(),
            waiting: BTreeSet::new(),
        }
    }

    /// Start the reveal of `program`, which `models` model, before its
    /// first round, for `how`: it replays the last reveal while what it
    /// reads differs from that one's only inside bodies whose readings
    /// find what they found then (`replay`, #2698).
    pub(super) fn start(&mut self, (program, models): (&Program, &Models), how: replay::How) {
        self.replay.start((program, models), how, self.lowerings);
    }

    /// A stage revealed opaque outputs, `revealed`, while `waiting` wait:
    /// what the rounds after it read of the program.
    pub(super) fn revealed(
        &mut self,
        revealed: &[(
            rawr_resolve::instantiation::Member,
            rawr_runtime::resolved::Type,
        )],
        waiting: &[rawr_resolve::instantiation::Member],
    ) {
        self.replay.outputs(replay::outputs(revealed, waiting));
    }

    /// The instances the compiler's earlier successful compiles added,
    /// which this reveal's rounds add again (D1165.1), each by its place
    /// among them: those no round of this reveal found listed yet.
    pub(super) fn carried(&self) -> impl Iterator<Item = (usize, &super::CarriedInstance)> {
        self.lowerings
            .carried()
            .iter()
            .enumerate()
            .filter(|(at, _)| !self.listed.contains(at))
    }

    /// Note that the program lists the carried instances at `places`, or
    /// that this round adds them: no later round looks at them again.
    pub(super) fn list(&mut self, places: impl IntoIterator<Item = usize>) {
        self.listed.extend(places);
    }

    /// Note that the round adds the carried instances at `places`, which
    /// the program neither lists nor adds by the round's own uses: one the
    /// last reveal didn't carry ends its replay (`Replay::carries`).
    pub(super) fn carries(&mut self, places: &[usize]) {
        for &at in places {
            self.replay.carries(at);
        }
    }

    /// Record the instances a round added (D1165.1).
    pub(super) fn add(&mut self, added: impl IntoIterator<Item = super::CarriedInstance>) {
        self.added.extend(added);
    }

    /// Note whether the reading of the body of `key` met a use whose item
    /// no piece declares yet, which a later round's piece may declare: its
    /// next reading reuses none read beside the pieces that joined since.
    pub(super) fn waits(&mut self, key: &rawr_runtime::item::Key, waits: bool) {
        if waits {
            self.waiting.insert(key.clone());
        } else {
            self.waiting.remove(key);
        }
    }

    /// Begin a pass over `program` as it is now, whose bodies' readings
    /// read `models`.
    pub(super) fn begin(&mut self, program: &Program, models: &Models) {
        // A replay reads no pass: each body's reading is the last
        // reveal's, or read again.
        if self.replay.replaying() {
            return;
        }
        self.identities = Some(Identities::new(program));
        let lowerings = &mut *self.lowerings;
        let instances = Instances::new(
            self.engine,
            (program, models),
            &mut lowerings.remembered,
            lowerings.disk.as_mut(),
        );
        self.pass = interface(self.engine, lowerings, program, models)
            .zip(Calls::new(&models.instances))
            .zip(instances)
            .map(|((interface, calls), instances)| Pass {
                interface,
                calls,
                instances,
                sources: BTreeMap::new(),
                spans: None,
                texts: BTreeMap::new(),
            });
        #[cfg(any(test, feature = "test-fixtures"))]
        if let Some(pass) = &self.pass {
            self.lowerings.item_keys = Some(super::fixtures::Keys::items(program, &pass.interface));
        }
    }

    /// What reading `body` finds (`read`): what an earlier reading under
    /// the same key found, when each of its reads outside the program
    /// reads the same, charged again to `allocation`. The first reveal of
    /// a compiler that looks a key up finds the earlier readings under it
    /// in the key's file, a growth round's crate module's among them
    /// (#2698).
    pub(super) fn read(
        &mut self,
        body: Reading<'_>,
        models: &Models,
        allocation: &mut dyn host::ImportAllocation,
        read: impl FnOnce(
            &mut dyn host::ImportAllocation,
            &mut Vec<Read>,
        ) -> Result<Found, rawr_import_vocabulary::Error>,
    ) -> Result<Found, rawr_import_vocabulary::Error> {
        self.read_sourcing(body, &BodySourced::new(), models, allocation, read)
    }

    /// [`Self::read`] of a body read with `sourced`, its calls the verdict
    /// runs from source lowered to their declarations (D1186.2), which key
    /// the reading: a round that reads the body again with the calls an
    /// earlier compile's round read it with reuses that reading.
    pub(super) fn read_sourcing(
        &mut self,
        body: Reading<'_>,
        sourced: &BodySourced,
        models: &Models,
        allocation: &mut dyn host::ImportAllocation,
        read: impl FnOnce(
            &mut dyn host::ImportAllocation,
            &mut Vec<Read>,
        ) -> Result<Found, rawr_import_vocabulary::Error>,
    ) -> Result<Found, rawr_import_vocabulary::Error> {
        match self.look(body, sourced, models, allocation)? {
            Answer::Kept(found) => Ok(found),
            Answer::Wanted(wanted) => {
                let raw = Raw::of(allocation.support_owner(), read);
                self.commit(body, wanted, raw, models, allocation)
            }
        }
    }

    /// What reading each of `bodies` finds ([`Self::read_sourcing`]), in
    /// their order. Those nothing kept answers are read beside one another
    /// ([`wave::each`]): each is looked up before any is read, and what
    /// each finds is kept in their order, so the readings, what they
    /// charge and what the next save replays are one thread's.
    pub(super) fn read_each(
        &mut self,
        bodies: &[(Reading<'_>, &BodySourced)],
        models: &Models,
        allocation: &mut dyn host::ImportAllocation,
        read: &(impl Fn(
            usize,
            &mut dyn host::ImportAllocation,
            &mut Vec<Read>,
        ) -> Result<Found, rawr_import_vocabulary::Error>
              + Sync),
    ) -> Vec<Result<Found, rawr_import_vocabulary::Error>> {
        let owner = allocation.support_owner();
        let run = |at: usize| {
            Raw::of(owner.clone(), |allocation, reads| {
                read(at, allocation, reads)
            })
        };
        let mut found = Vec::with_capacity(bodies.len());
        let mut wanted = Vec::new();
        if !self.replay.replaying()
            && let Some(pass) = &self.pass
        {
            pass.interface
                .list_revealed(bodies.iter().map(|(body, _)| pass.site(*body)));
        }
        for (at, (body, sourced)) in bodies.iter().enumerate() {
            // What a replay reads of an edited body decides whether the
            // next body replays: each is read before the next is looked up.
            let replaying = self.replay.replaying();
            found.push(match self.look(*body, sourced, models, allocation) {
                Ok(Answer::Kept(found)) => Some(Ok(found)),
                Ok(Answer::Wanted(ticket)) if replaying && ticket.edited() => {
                    let raw = wave::each(&[at], |&at| run(at)).pop();
                    raw.map(|raw| self.commit(*body, ticket, raw, models, allocation))
                }
                Ok(Answer::Wanted(ticket)) => {
                    wanted.push((at, ticket));
                    None
                }
                Err(error) => Some(Err(error)),
            });
        }
        let places = wanted.iter().map(|(at, _)| *at).collect::<Vec<_>>();
        let raws = wave::each(&places, |&at| run(at));
        for ((at, ticket), raw) in wanted.into_iter().zip(raws) {
            found[at] = Some(self.commit(bodies[at].0, ticket, raw, models, allocation));
        }
        found
            .into_iter()
            .map(|found| {
                found.expect("each body is answered as it is looked up or once it is read")
            })
            .collect()
    }

    /// `read`'s own text, `body`'s body's. A reveal only adds bodies, each
    /// under a key of its own, so one it read is read once for all its
    /// rounds.
    fn own(&mut self, body: Reading<'_>, read: Body<'_>) -> std::sync::Arc<Own> {
        let at = (body.source, read.span());
        match self.owns.get(body.key) {
            Some((kept, own)) if *kept == at => std::sync::Arc::clone(own),
            _ => {
                let own = std::sync::Arc::new(Own::of(body.program, read));
                self.owns
                    .insert(body.key.clone(), (at, std::sync::Arc::clone(&own)));
                own
            }
        }
    }

    /// What an earlier reading of `body` found, when each of its reads
    /// reads the same, charged again to `allocation`; else what to read it
    /// for ([`Self::commit`]).
    fn look(
        &mut self,
        body: Reading<'_>,
        sourced: &BodySourced,
        models: &Models,
        allocation: &mut dyn host::ImportAllocation,
    ) -> Result<Answer, rawr_import_vocabulary::Error> {
        let own = body.body.map(|read| self.own(body, read));
        let own = own.as_deref();
        let asked = replay::Replay::asking(body, own, sourced);
        if self.replay.replaying() {
            match self.replay.step(&asked.0, asked.1) {
                // A body as it was reads what it read: the rounds before
                // saw what they saw then.
                Some(replay::Replayed::Same(step)) => match step.found() {
                    Some((found, outside)) if outside.holds(models) => {
                        let found = found.clone();
                        if let Err(error) = outside.charge(allocation) {
                            self.replay.leave("an allocation");
                            self.replay.unkept();
                            return Err(error);
                        }
                        outside.name(&mut self.lowerings.named);
                        self.replay.again(step);
                        return Ok(Answer::Kept(found));
                    }
                    _ => self.replay.leave("a read outside the program"),
                },
                // An edited body is read again: the replay holds while it
                // finds what it found.
                Some(replay::Replayed::Edited(step)) => {
                    let slot = self.replay.reserve();
                    return Ok(Answer::Wanted(Wanted::Edited { step, asked, slot }));
                }
                None => {}
            }
            // The rest of the reveal reads as a full one, from this pass.
            self.begin(body.program, models);
        }
        let (Some(pass), Some(identities)) = (&mut self.pass, &self.identities) else {
            self.replay.unkept();
            return Ok(Answer::Wanted(Wanted::Unkept));
        };
        let (key, parts, lines) = pass.key(body, own, sourced);
        let stamped = pass.stamp(body, own);
        let reached = pass.reached(body);
        let stamp = if stamped == Parts::new() {
            [0; 32]
        } else {
            stamped.key(b"rawr.reveal.demand.stamp/v3")
        };
        // By the source's name: the inline modules of one file are each
        // their own.
        let identity = identities.identity(body.source);
        if let Some(earlier) = self.earlier.remove(&key) {
            self.kept.entry(key).or_insert(earlier);
        }
        // Whether a reading kept under the key reads what this one reads:
        // one this reveal read reads it beside the declarations a later
        // round's pieces add, which its body's names never looked up
        // (`Lookups::within`). A body a round's piece gives a call it
        // missed reads its call's declaration again by its key's calls
        // (`Input::Sourced`).
        let waiting = self.waiting.contains(body.key);
        let reads = |scanned: &Scanned, beside: bool| {
            scanned.stamp == stamp
                && scanned
                    .instances
                    .iter()
                    .all(|(template, instances)| pass.instances.of(template) == *instances)
                && pass.instances.holds(&scanned.looked)
                && (scanned.reached.same(&reached)
                    || beside && !waiting && scanned.current && scanned.reached.within(&reached))
        };
        // A reveal drops from memory the readings of each key it didn't
        // look up, and the readings under a key it did that it and the
        // reveal before left unused, which the key's file still holds: a
        // key memory holds no such reading of is read again, once a
        // reveal, so the first save after a join finds a later round's
        // reading an earlier save kept (#2698).
        let held = self
            .kept
            .get(&key)
            .is_some_and(|kept| kept.iter().any(|scanned| reads(scanned, true)));
        if !held && self.reread.insert(key) {
            self.lowerings.loaded.forget(Held::Readings, &key);
        }
        // What the runners kept under the key on disk, the first time this
        // runner looks it up: its key's file alone, whichever source and
        // round it is of (#2698).
        let lowerings = &mut *self.lowerings;
        if let Some(disk) = lowerings.disk.as_mut()
            && let Some(stored) =
                lowerings
                    .loaded
                    .read::<Stored>((self.engine, disk), identity, Held::Readings, &key)
        {
            let kept = self.kept.entry(key).or_default();
            for (_, scanned) in stored {
                if !kept.iter().any(|kept| kept.same(&scanned)) {
                    kept.push(scanned);
                }
            }
        }
        let registry = self.lowerings.registry(self.engine);
        let place = (&*registry, self.lowerings.carrier);
        let found = self
            .kept
            .get_mut(&key)
            .and_then(|kept| {
                let at = (kept.iter().position(|scanned| reads(scanned, false)))
                    .or_else(|| kept.iter().position(|scanned| reads(scanned, true)))?;
                Some(&mut kept[at])
            })
            // A body a save moved by whole lines is read where it now is.
            .and_then(|scanned| {
                if scanned.lines != lines {
                    *scanned = scanned.moved(place, lines).ok()?;
                }
                Some(scanned)
            })
            .and_then(|scanned| {
                let rebase = scanned.origins.onto(identities, Some(body.program))?;
                Some((scanned, rebase))
            });
        let misses = match body.purpose {
            Purpose::Demand(_) => &mut self.demand_misses,
            Purpose::Selection => &mut self.selection_misses,
            Purpose::Calls | Purpose::Erased => &mut self.misses,
        };
        if let Some((scanned, rebase)) = found.filter(|(scanned, _)| scanned.outside.holds(models))
        {
            scanned.found.rebase(&rebase);
            scanned.origins.rebase(&rebase);
            let beside = !scanned.reached.same(&reached);
            // It reads each declaration as the pass's other readings of its
            // place do: it shares their list, so its source's readings file
            // holds the list once however many compiles kept its readings,
            // rather than once per compile that read one (#2698). One
            // reused beside a later round's pieces keeps what it reached,
            // and is kept again by what this round reaches, so a later
            // runner's each round finds its own.
            if !beside {
                scanned.reached = reached.clone();
            }
            misses.reused();
            if let Err(error) = scanned.outside.charge(allocation) {
                self.replay.unkept();
                return Err(error);
            }
            scanned.outside.name(&mut self.lowerings.named);
            scanned.used = true;
            scanned.current = true;
            self.replay
                .keep(asked, &scanned.found, scanned.outside.clone());
            let found = scanned.found.clone();
            if beside {
                let again = Scanned {
                    reached,
                    ..scanned.clone()
                };
                let kept = self.kept.entry(key).or_default();
                match kept.iter_mut().find(|kept| kept.same(&again)) {
                    Some(kept) => *kept = again,
                    None => kept.push(again),
                }
                self.made.insert(key, body.source);
                if checked() {
                    return Ok(Answer::Wanted(Wanted::Checked(found)));
                }
            }
            return Ok(Answer::Kept(found));
        }
        if miss::verbose() {
            let identity = match body.purpose {
                Purpose::Demand(_) => key,
                Purpose::Calls | Purpose::Erased | Purpose::Selection => {
                    let mut digest = Sha256::new();
                    framed(&mut digest, body.program.source().identity_at(body.source));
                    framed(&mut digest, &format!("{:?}", body.key));
                    digest.update([match body.purpose {
                        Purpose::Erased => 1,
                        Purpose::Selection => 2,
                        Purpose::Calls | Purpose::Demand(_) => 0,
                    }]);
                    digest.finalize().into()
                }
            };
            let now = parts.and(&stamped);
            let under_key = self.kept.get(&key).into_iter().flatten();
            let input = match under_key.clone().find(|scanned| scanned.stamp == stamp) {
                Some(scanned) => {
                    if scanned
                        .instances
                        .iter()
                        .any(|(template, instances)| pass.instances.of(template) != *instances)
                    {
                        "the instances of a template its calls bind".to_owned()
                    } else if !pass.instances.holds(&scanned.looked) {
                        "an instance it looked up".to_owned()
                    } else if let Some(changed) = self
                        .lowerings
                        .disk
                        .as_ref()
                        .map_or_else(
                            || scanned.reached.clone(),
                            |disk| disk.listed(&scanned.reached),
                        )
                        .changed(&reached)
                    {
                        changed
                    } else if scanned
                        .origins
                        .onto(identities, Some(body.program))
                        .is_none()
                    {
                        "a source or an impl it names".to_owned()
                    } else {
                        scanned.outside.changed(models).to_owned()
                    }
                }
                // A demand read kept under the key read otherwise beside
                // it, which any runner's kept reading names.
                None => under_key
                    .clone()
                    .filter(|scanned| scanned.stamped != Parts::new())
                    .max_by_key(|scanned| scanned.stamped.shared(&stamped))
                    .and_then(|scanned| scanned.stamped.first_difference(&stamped))
                    .or_else(|| {
                        self.lowerings
                            .readings_read
                            .get(&identity)
                            .and_then(|earlier| {
                                earlier.iter().max_by_key(|earlier| earlier.shared(&now))
                            })
                            .and_then(|earlier| earlier.first_difference(&now))
                    })
                    .map_or_else(
                        || {
                            if self.lowerings.loaded.undecoded.contains(&key) {
                                "its key's file, which this runner can't decode".to_owned()
                            } else {
                                "nothing kept of it".to_owned()
                            }
                        },
                        |input| input.to_string(),
                    ),
            };
            misses.missed(&input, &format_args!("{:?}", body.key));
            let read = self.parts.entry(identity).or_default();
            if !read.contains(&now) {
                read.push(now);
            }
        }
        #[cfg(any(test, feature = "test-fixtures"))]
        self.lowerings
            .afresh
            .push(format!("read {:?}", body.key).into());
        let slot = self.replay.reserve();
        Ok(Answer::Wanted(Wanted::Missed {
            asked,
            slot,
            under: Under {
                key,
                stamp,
                stamped,
                reached,
                lines,
            },
        }))
    }

    /// Keep what reading `body` found, `raw`, as `wanted` says it is
    /// wanted, and charge `allocation` what it charged.
    fn commit(
        &mut self,
        body: Reading<'_>,
        wanted: Wanted,
        raw: Raw,
        models: &Models,
        allocation: &mut dyn host::ImportAllocation,
    ) -> Result<Found, rawr_import_vocabulary::Error> {
        // The check's reading charges nothing: the reading it checks
        // charged it already.
        if let Wanted::Checked(kept) = wanted {
            check_beside(body.key, &kept, raw);
            return Ok(kept);
        }
        let fresh = raw.charged(allocation, &mut self.lowerings.named);
        let (asked, slot, under) = match wanted {
            Wanted::Edited { step, asked, slot } => {
                self.read.insert(body.source);
                let found = match fresh {
                    Ok((found, outside)) => {
                        // What it found then, where a save that made
                        // a line of it longer or shorter put it.
                        let registry = self.lowerings.registry(self.engine);
                        let place = (&*registry, self.lowerings.carrier);
                        let lines = body.body.and_then(|read| read.lines());
                        let same = step.found().is_some_and(|was| {
                            replay::same(&was.0, &found)
                                || self
                                    .replay
                                    .moved(was, (body.source, lines), place)
                                    .is_some_and(|moved| replay::same(&moved, &found))
                        });
                        if !same {
                            self.replay.leave("an edited body's reading");
                        }
                        self.replay.fill(slot, asked, &found, outside);
                        Ok(found)
                    }
                    Err(error) => {
                        self.replay.leave("an edited body's reading");
                        self.replay.unkept();
                        Err(error)
                    }
                };
                if !self.replay.replaying() {
                    self.begin(body.program, models);
                }
                return found;
            }
            Wanted::Missed { asked, slot, under } => (asked, slot, under),
            Wanted::Unkept | Wanted::Checked(_) => return fresh.map(|(found, _)| found),
        };
        let (found, outside) = match fresh {
            Ok(fresh) => fresh,
            Err(error) => {
                self.replay.unkept();
                return Err(error);
            }
        };
        self.read.insert(body.source);
        self.replay.fill(slot, asked, &found, outside.clone());
        let (Some(pass), Some(identities)) = (&self.pass, &self.identities) else {
            return Ok(found);
        };
        let Under {
            key,
            stamp,
            stamped,
            reached,
            lines,
        } = under;
        let instances = found
            .templates
            .iter()
            .map(|template| (template.clone(), pass.instances.of(template)))
            .collect();
        let uses = found
            .demand
            .iter()
            .flat_map(|demand| demand.uses())
            .chain(&found.ahead);
        let origins = Origins::new(identities, uses, super::rebase::found_placed(&found))
            .with_impls(
                (body.program, identities),
                found.impl_uses.iter().map(|(index, ..)| *index),
            );
        // A reading that names an impl no name finds again is not kept.
        let Some(origins) = origins else {
            return Ok(found);
        };
        let scanned = Scanned {
            found: found.clone(),
            outside,
            instances,
            looked: pass.instances.looked(&found.bound),
            stamp,
            stamped,
            origins,
            reached,
            lines,
            used: true,
            current: true,
            unused: 0,
        };
        self.made.insert(key, body.source);
        let kept = self.kept.entry(key).or_default();
        match kept.iter_mut().find(|kept| kept.same(&scanned)) {
            Some(kept) => *kept = scanned,
            None => kept.push(scanned),
        }
        Ok(found)
    }

    /// Name each kept expansion source among `reads`, what a reading
    /// nothing keeps read.
    pub(super) fn name(&mut self, reads: &[Read]) {
        name(reads, &mut self.lowerings.named);
    }

    /// The reveal succeeded: what the earlier one kept and
    /// this one didn't reuse is gone. Of a key it looked up, a reading
    /// neither it nor the reveal before it used is gone, so a round whose
    /// call binds otherwise than the round before's, as an import a round
    /// opens the module of, keeps the reading of each (#2698). Each key it
    /// read a body under again keeps its readings on disk, in its own
    /// file.
    pub(super) fn succeeded(&mut self) {
        // What a replay read of the last reveal is the readings that one
        // kept, which it left where they were.
        let began = self.replay.began();
        let replayed = self.replay.succeeded(self.lowerings);
        if began {
            for (key, earlier) in std::mem::take(&mut self.earlier) {
                self.kept.entry(key).or_insert(earlier);
            }
        }
        self.earlier.clear();
        self.lowerings.added = Some(std::mem::take(&mut self.added));
        for kept in self.kept.values_mut().filter(|_| !replayed) {
            kept.retain_mut(|scanned| {
                scanned.unused = match std::mem::take(&mut scanned.used) {
                    true => 0,
                    false => scanned.unused.saturating_add(1),
                };
                scanned.unused < 2
            });
        }
        let lowerings = &mut *self.lowerings;
        let (Some(disk), Some(identities)) = (lowerings.disk.as_mut(), &self.identities) else {
            return;
        };
        // The swap reads them in memory: the disk's thread writes the
        // files after the save is admitted (#2698).
        for (key, source) in std::mem::take(&mut self.made) {
            let readings = self
                .kept
                .get(&key)
                .into_iter()
                .flatten()
                .map(|scanned| (key, scanned.clone()))
                .collect::<Vec<_>>();
            for (_, scanned) in &readings {
                disk.keep_lookups(&scanned.reached);
            }
            lowerings.loaded.write(
                (self.engine, disk),
                (identities.identity(source), Held::Readings, &key),
                Keeping(readings),
                Keeping::joined,
            );
        }
    }
}

impl Drop for Readings<'_> {
    fn drop(&mut self) {
        // A reveal that failed leaves the last one's transcript.
        if let Some(earlier) = self.replay.earlier().take() {
            self.lowerings.transcript.get_or_insert(earlier);
        }
        let mut kept = std::mem::take(&mut self.earlier);
        kept.append(&mut self.kept);
        self.lowerings.scanned = kept;
        self.lowerings
            .readings_read
            .append(&mut std::mem::take(&mut self.parts));
        self.lowerings.revealed += self.read.len();
    }
}

/// Whether a reading a reveal reuses beside the declarations a later
/// round's pieces add (`Lookups::within`) is read again and checked to
/// find what it found: under test, and where `RAWR_KEPT_CHECK=1` asks, as
/// the crossing tests' runs do. A reuse a piece should have woken would
/// lower a body as it was, silently. A parser that would take an earlier
/// parser's reading of the crate impls' associated types reads them again
/// there too (`Parser::read_native_associated`).
pub(super) fn checked() -> bool {
    cfg!(test) || miss::checks_kept()
}

/// Panic unless `raw`, `key`'s body read again, finds `kept`, what the
/// reveal reused of it beside a later round's pieces (`checked`).
fn check_beside(key: &rawr_runtime::item::Key, kept: &Found, raw: Raw) {
    match raw.made {
        Ok(fresh) if replay::same(kept, &fresh) => {}
        Ok(_) => panic!(
            "rawr: the reading of {key:?} reused beside a later round's pieces finds otherwise \
             read again"
        ),
        Err(error) => panic!(
            "rawr: the reading of {key:?} reused beside a later round's pieces fails read \
             again: {error:?}"
        ),
    }
}

/// A body a reveal's pass reads (`Readings::read`).
#[derive(Clone, Copy)]
pub(super) struct Reading<'a> {
    pub(super) program: &'a Program,
    /// The source the body is in.
    pub(super) source: source::Id,
    /// The function's or the method's key.
    pub(super) key: &'a rawr_runtime::item::Key,
    /// The body it reads, whose own text at places counted from its first
    /// line keys it (D1167.2), and a demand read's template's, which its
    /// node names and which keys it in a crate-source module; `None` for a
    /// reading keyed by its source's whole text.
    pub(super) body: Option<Body<'a>>,
    pub(super) purpose: Purpose<'a>,
}

impl Pass {
    /// The key of `body`'s reading, with its named inputs: what it reads
    /// of the program, of its source, and the instances its own calls
    /// take, so a round that gives another body's calls their instances
    /// keeps it (#1755).
    fn key(
        &mut self,
        body: Reading<'_>,
        own: Option<&Own>,
        sourced: &BodySourced,
    ) -> ([u8; 32], Parts, Option<(u32, u32)>) {
        let Reading {
            program,
            source,
            key,
            body: read,
            purpose,
        } = body;
        let lines = read.and_then(|read| read.lines());
        // A demand read is named by what it reads, never by where its
        // template is in the program (D1166.3); one of a function of a
        // crate-source module that a round moved by whole lines is read
        // where it now is.
        if let Purpose::Demand(node) = purpose {
            let mut written = Written(Sha256::new());
            written.0.update(b"rawr.reveal.demand/v3");
            written.0.update(node.types());
            let _ = write!(written, "{key:?}");
            let lines = lines.filter(|_| matches!(self.site(body), Site::Item(_)));
            return (written.0.finalize().into(), Parts::new(), lines);
        }
        let place = self.site(body);
        let interface = &self.interface;
        let spans = self.spans.get_or_insert_with(|| body_spans(program));
        let of_source = self.sources.entry(place).or_insert_with(|| match place {
            Site::Item(_) => item_inputs(program, source, place, interface),
            Site::Source(_) => reading_inputs(
                program,
                source,
                spans.get(&source).map_or(&[], Vec::as_slice),
                interface,
            ),
        });
        // Its body's own text at places counted from its first line, so a
        // body a save moves by whole lines keeps its key; one with no body
        // reads its source's whole text (D1167.2).
        let parts = match own {
            Some(own) => of_source
                .clone()
                .written(Input::Body, |digest| own.write(digest)),
            None => of_source.clone().written(Input::Text, |digest| {
                framed(digest, program.source().text_at(source));
            }),
        };
        // The calls it runs from source, which it is read with rather than
        // the ones the pass began with, each where it starts counted from
        // the body's first line (D1186.2, D1167.2).
        let parts = parts.with(Input::BodyCalls, self.calls.instanced(key));
        let parts = if sourced.is_empty() {
            parts
        } else {
            parts.written(Input::Sourced, |digest| {
                write_sourced(digest, sourced, lines.map(|(first, _)| first));
            })
        };
        let parts = parts
            .written(Input::Purpose, |digest| {
                digest.update([match purpose {
                    Purpose::Calls => 0,
                    Purpose::Erased | Purpose::Demand(_) => 1,
                    Purpose::Selection => 2,
                }]);
            })
            .written(Input::Item, |digest| framed(digest, &format!("{key:?}")));
        // An instance of a crate-source module's template reads the
        // program's types its types name as its body reads them (D1167.2,
        // D1188.3).
        let parts = match interface.instance(key) {
            Some(digest) => parts.with(Input::InstanceTypeDeclarations, digest),
            None => parts,
        };
        (parts.key(b"rawr.reveal.source/v12"), parts, lines)
    }

    /// Each declaration the names of `body`'s source reach now, as its
    /// reading reads them (D1167.2), shared by each reading of the source
    /// in each pass and round whose walk reads as this one's does
    /// (`Interface::revealed_reached_at`); none for a demand read.
    fn reached(&self, body: Reading<'_>) -> Lookups {
        if let Purpose::Demand(_) = body.purpose {
            return Lookups::default();
        }
        self.interface.revealed_reached_at(self.site(body))
    }

    /// Where `body`'s reading reads its text and its names from: its
    /// function, when it is one of a crate-source module, else its whole
    /// source (`Interface::site`).
    fn site(&self, body: Reading<'_>) -> Site {
        match body.body.and_then(|read| read.span()) {
            Some(span) => self.interface.site(body.source, span),
            None => Site::Source(body.source),
        }
    }

    /// What `body`'s reading reads of the program beyond its key and the
    /// instances it binds, by its named inputs. A demand read reads its
    /// template's source and what its bodies read of the crate-source
    /// modules (`Interface::opened`), the declarations and impls of the
    /// program's types among its fixed types as its body reads them
    /// (`Interface::types`, D1188.3), and its
    /// node's other reads (`demand::Node`): a save that changes another of
    /// the program's declarations, as a `use` of `row` where one of
    /// `container` was, keeps it. Other readings read nothing beyond.
    fn stamp(&mut self, body: Reading<'_>, own: Option<&Own>) -> Parts {
        let Purpose::Demand(node) = body.purpose else {
            return Parts::new();
        };
        let place = self.site(body);
        let interface = &self.interface;
        let program = body.program;
        let text = self.texts.entry(place).or_insert_with(|| match place {
            Site::Item(_) => Parts::new()
                .with(Input::Outline, interface.outline(place).unwrap_or_default())
                .and(interface.opened_at(place)),
            Site::Source(_) => demand_inputs(program, body.source, interface),
        });
        // A function of a crate-source module's own text, at places
        // counted from its first line, as its readings' keys write it.
        // Its body can't name a program type, so it reads one through its
        // bounds alone unless it asks its layout (D1188.3); a program's
        // template may name it, and reads it whole.
        let (own, through) = match (place, own) {
            (Site::Item(_), Some(own)) => (
                Parts::new().written(Input::Body, |digest| own.write(digest)),
                Through::of(&own.text),
            ),
            _ => (Parts::new(), Through::Representation),
        };
        text.clone()
            .and(&own)
            .and(&node.reads())
            .written(Input::FixedTypeDeclarations, |digest| {
                for name in node.declaring() {
                    digest.update(interface.types(name, through).unwrap_or_default());
                }
            })
    }
}

/// Write `sourced`, a body's calls run from source with the declaration
/// each lowers to, each where it starts with its line counted from
/// `first`, its body's first, so a body a save moves by whole lines
/// writes the same (D1167.2).
fn write_sourced(digest: &mut Sha256, sourced: &BodySourced, first: Option<u32>) {
    for (at, declarations) in sourced {
        let line = at
            .line()
            .map(|line| line.saturating_sub(first.map_or(0, |first| first as usize)));
        for declaration in declarations {
            framed(
                digest,
                &format!("{line:?}|{:?}|{declaration:?}", at.position()),
            );
        }
    }
}

/// A body's own text and what its key writes beside it (`Body::write_key`),
/// at places counted from its first line, so a body a save moves by whole
/// lines writes the same (D1167.2). A reading makes it once for all its
/// keys.
struct Own {
    beside: [u8; 32],
    text: Box<str>,
}

impl Own {
    fn of(program: &Program, read: Body<'_>) -> Self {
        let mut written = Written(Sha256::new());
        match read.lines() {
            Some((first, _)) => read.write_moved_key(&mut written, first),
            None => read.write_key(&mut written),
        }
        Self {
            beside: written.0.finalize().into(),
            text: read.text(program).trim_start_matches('\n').into(),
        }
    }

    fn write(&self, digest: &mut Sha256) {
        digest.update(self.beside);
        framed(digest, &self.text);
    }
}

/// What a reading of a body of a function of a crate-source module,
/// `place`, reads of its module and of the program, but for the body's
/// own inputs (`Pass::key`): its item's text outside its body and its
/// impl's or trait's other functions, never its module's other items'
/// (`Interface::site`).
pub(super) fn item_inputs(
    program: &Program,
    source: source::Id,
    place: Site,
    interface: &Interface,
) -> Parts {
    Parts::new()
        .written(Input::Identity, |digest| {
            framed(digest, program.source().identity_at(source));
        })
        .with(Input::Outline, interface.outline(place).unwrap_or_default())
        .and(&interface.revealing_at(place))
}

/// The inputs of a part of `source` its own text gives: the source at its
/// place, its text and its bodies `bodies`, each by its key and place.
fn own(program: &Program, source: source::Id, bodies: &[Body<'_>]) -> Parts {
    let mut written = Written(Sha256::new());
    for body in bodies {
        body.write_key(&mut written);
    }
    Parts::new()
        .written(Input::Identity, |digest| {
            framed(digest, program.source().identity_at(source));
        })
        .written(Input::Text, |digest| {
            framed(digest, program.source().text_at(source));
        })
        .with(Input::Bodies, written.0.finalize().into())
}

/// What a reading of a body of `source` reads of it and of the program,
/// but for the body's own inputs (`Pass::key`).
///
/// Of its source's text it reads what is outside the bodies at `spans`,
/// its functions' and methods' (`entry::outline_of`): each reading reads
/// its own body's text itself (`Pass::key`), so an edit inside one body
/// keeps the other bodies' readings (D1167.2).
pub(super) fn reading_inputs(
    program: &Program,
    source: source::Id,
    spans: &[Span],
    interface: &Interface,
) -> Parts {
    Parts::new()
        .written(Input::Identity, |digest| {
            framed(digest, program.source().identity_at(source));
        })
        .with(
            Input::Outline,
            super::entry::outline_of(program.source().text_at(source), spans.to_vec()),
        )
        .and(&interface.revealing(source))
}

/// Where each source's function and method bodies are, by the source.
pub(super) fn body_spans(program: &Program) -> BTreeMap<source::Id, Vec<Span>> {
    let mut spans = BTreeMap::<source::Id, Vec<Span>>::new();
    for shell in program.items().iter() {
        match &shell.kind {
            rawr_resolve::item::Kind::Function(definition) => spans
                .entry(shell.source)
                .or_default()
                .push(definition.body.span),
            // A trait's provided bodies, whether or not an impl receives
            // one, whose method's body it is (#2698).
            rawr_resolve::item::Kind::Trait(declaration) => {
                spans.entry(shell.source).or_default().extend(
                    declaration
                        .functions
                        .iter()
                        .map(|function| function.body.span)
                        .filter(|span| !span.is_none()),
                )
            }
            _ => {}
        }
    }
    for definition in program.methods().iter() {
        spans
            .entry(definition.source())
            .or_default()
            .push(definition.body());
    }
    spans
}

/// What a demand read of a template of `source` reads of it and of the
/// program, but for its node's own reads (`Pass::stamp`).
pub(super) fn demand_inputs(program: &Program, source: source::Id, interface: &Interface) -> Parts {
    Parts::new()
        .written(Input::Text, |digest| {
            framed(digest, program.source().text_at(source));
        })
        .and(interface.opened(source))
}

/// What the lowering of `part` of `source`, whose bodies are `bodies`,
/// reads at `level` (`Session::key`).
pub(super) fn part_inputs(
    (program, interface): (&Program, &Interface),
    source: source::Id,
    bodies: &[Body<'_>],
    level: rawr_runtime::OptimizationLevel,
    part: Part,
) -> Parts {
    own(program, source, bodies)
        .written(Input::Level, |digest| {
            // A level's `Debug` can't fail to write.
            framed(digest, &format!("{level:?}"));
        })
        .written(Input::Part, |digest| {
            digest.update([u8::from(part == Part::Script)]);
        })
        .and(&interface.lowering(source))
}

/// One compile's use of its compiler's kept lowerings. What it keeps goes
/// back to them when it drops: on a failed compile, with what the earlier
/// compile kept of the sources it didn't reach.
pub(super) struct Session<'e> {
    engine: &'e Engine,
    lowerings: &'e mut Lowerings,
    /// What each source's lowering reads of the program, and each
    /// template's instances, which a lowering reads of each instance its
    /// calls look up; `None` when nothing is kept.
    interface: Option<(Interface, Instances)>,
    /// The instance each body's calls take, which a body lowered again in
    /// its part reads of its own calls alone (`body_key`).
    calls: Option<Calls>,
    /// The level the compile optimizes the text it lowers at.
    level: rawr_runtime::OptimizationLevel,
    earlier: BTreeMap<(Box<str>, Part), Kept>,
    kept: BTreeMap<(Box<str>, Part), Kept>,
    /// The program's sources by their identities, which a kept part's
    /// ids are rebased to.
    identities: Identities,
    lowered: BTreeSet<source::Id>,
    earlier_bodies: Bodies,
    bodies: Bodies,
    /// The key of each body this compile lowered, whose file it writes
    /// (`Session::drop`).
    bodies_made: BTreeSet<[u8; 32]>,
    /// The identity of each source a part of which this compile reused
    /// whole, whose bodies' kept lowerings it keeps for a later compile
    /// that lowers the part again (`succeeded`).
    reused: BTreeSet<Box<str>>,
    bodies_lowered: usize,
    /// The inputs of each body's key this compile made, by the body's
    /// identity, under `RAWR_VERBOSE` (`Lowerings::body_parts`).
    body_parts: BTreeMap<Box<str>, Parts>,
    /// What this compile's bodies reused and missed.
    body_misses: Misses,
    /// The named inputs of each part's key this compile made (D1167.1).
    parts: std::cell::RefCell<BTreeMap<(source::Id, Part), Parts>>,
    /// What this compile's parts reused and missed.
    misses: Misses,
}

/// Each kept body's lowering, by its key (`Session::body_key`), with the
/// identity of its source.
type Bodies = BTreeMap<[u8; 32], (Box<str>, Kept)>;

/// The key a body of a part lowered again is kept under
/// (`Session::body_key`), with its named inputs and the body's identity,
/// its item or instance in its source, which a miss is told by.
pub(super) struct BodyKey {
    digest: [u8; 32],
    /// The body's lines, from its name's to its body's last
    /// (`Body::lines`), which its key leaves out.
    lines: Option<(u32, u32)>,
    /// Where the body reads its names from, its source or its function of a
    /// crate-source module, whose names' lookups it reads (`Lookup`).
    site: Site,
    parts: Parts,
    identity: Box<str>,
    /// The identity of the body's source.
    source: Box<str>,
}

/// The key `part` of `source` is kept under (`Session::key`).
#[derive(Clone, Copy)]
pub(super) struct Key<'a> {
    part: Part,
    source: source::Id,
    /// The source's path, which names its file on disk.
    identity: &'a str,
    digest: [u8; 32],
}

impl Key<'_> {
    fn entry(&self) -> disk::Entry<'_> {
        disk::Entry {
            identity: self.identity,
            kind: disk::Kind::Part(self.part),
            key: &self.digest,
        }
    }
}

impl<'e> Session<'e> {
    /// The session of a compile lent `lowerings`, a compiler's that
    /// compiles the program again on each save.
    pub(super) fn open(
        engine: &'e Engine,
        lowerings: &'e mut Lowerings,
        program: &Program,
        models: &Models,
        scope: Option<&Scope>,
        optimization_level: rawr_runtime::OptimizationLevel,
    ) -> Self {
        let earlier = std::mem::take(&mut lowerings.kept);
        let earlier_bodies = std::mem::take(&mut lowerings.bodies);
        let interface = scope
            .is_none_or(Scope::is_empty)
            .then(|| {
                let interface = interface(engine, lowerings, program, models)?;
                let instances = Instances::new(
                    engine,
                    (program, models),
                    &mut lowerings.remembered,
                    lowerings.disk.as_mut(),
                )?;
                Some((interface, instances))
            })
            .flatten();
        let calls = interface
            .as_ref()
            .and_then(|_| Calls::new(&models.instances));
        Self {
            engine,
            lowerings,
            interface,
            calls,
            level: optimization_level,
            earlier,
            kept: BTreeMap::new(),
            identities: Identities::new(program),
            lowered: BTreeSet::new(),
            earlier_bodies,
            bodies: BTreeMap::new(),
            bodies_made: BTreeSet::new(),
            reused: BTreeSet::new(),
            bodies_lowered: 0,
            body_parts: BTreeMap::new(),
            body_misses: Misses::new(Family::Body),
            parts: std::cell::RefCell::new(BTreeMap::new()),
            misses: Misses::new(Family::Lowering),
        }
    }

    /// The key of `part` of `source`, whose bodies are `bodies`: `None`
    /// when nothing is kept. Their texts are the source's, by where each
    /// body is, so none is built for the key (#1850).
    pub(super) fn key<'p>(
        &self,
        part: Part,
        source: source::Id,
        program: &'p Program,
        bodies: &[Body<'_>],
    ) -> Option<Key<'p>> {
        let (interface, _) = self.interface.as_ref()?;
        let parts = part_inputs((program, interface), source, bodies, self.level, part);
        let digest = parts.key(b"rawr.lowering.source/v10");
        self.parts.borrow_mut().insert((source, part), parts);
        Some(Key {
            part,
            source,
            identity: program.source().identity_at(source),
            digest,
        })
    }

    /// What the earlier compile kept of its part under `key`, when each
    /// of its reads outside the program reads the same and the runner
    /// admitted each adapter it calls (#1734). A compile that holds none
    /// of it in memory finds it in the part's file: a growth round's crate
    /// module's, which the runner's first compile didn't hold, among them
    /// (#2698).
    pub(super) fn reuse(&mut self, key: Key<'_>, models: &Models) -> Option<&Kept> {
        let place = (
            Box::<str>::from(self.identities.identity(key.source)),
            key.part,
        );
        // What the compile before kept in memory, at the key; else what a
        // runner kept on disk at it, each key in a file of its own (#2698).
        let earlier = match self.earlier.remove(&place) {
            Some(kept) if kept.key == key.digest => Some(kept),
            held => self
                .lowerings
                .disk
                .as_mut()
                .and_then(|disk| disk.read::<Kept>(self.engine, key.entry()))
                .or(held),
        };
        let parts = self.parts.borrow();
        let rebase = earlier
            .as_ref()
            .and_then(|kept| kept.origins.onto(&self.identities, None));
        let input = match &earlier {
            None => Some("nothing kept of it".to_owned()),
            Some(kept) if kept.key != key.digest => Some(
                parts
                    .get(&(key.source, key.part))
                    .and_then(|now| kept.parts.first_difference(now))
                    .map_or_else(|| "its key".to_owned(), |input| input.to_string()),
            ),
            Some(kept) if !self.holds(&kept.looked) => {
                Some("an instance its bodies' calls look up".to_owned())
            }
            Some(kept)
                if let Some(changed) = self.changed(Site::Source(key.source), &kept.reached) =>
            {
                Some(changed)
            }
            Some(kept) if !kept.outside.holds(models) => {
                Some(kept.outside.changed(models).to_owned())
            }
            Some(kept) if !kept.admitted(&models.host) => {
                Some("an adapter or application the runner lacks".to_owned())
            }
            Some(_) if rebase.is_none() => Some("the place of a source its code writes".to_owned()),
            Some(_) => None,
        };
        drop(parts);
        if let Some(input) = input {
            self.misses.missed(&input, &key.identity);
            return None;
        }
        self.misses.reused();
        let mut kept = earlier?;
        if let Some(rebase) = &rebase {
            kept.uses.rebase(rebase);
            kept.origins.rebase(rebase);
        }
        self.share(Site::Source(key.source), &mut kept);
        kept.outside.name(&mut self.lowerings.named);
        self.reused.insert(key.identity.into());
        Some(self.kept.entry(place).or_insert(kept))
    }

    /// What first differs between `reached`, the declarations a kept
    /// lowering of `source` read, and those `source`'s names reach now
    /// (`Lookup::changed`); `None` when it reads each as it did.
    fn changed(&self, site: Site, reached: &Lookups) -> Option<String> {
        self.interface.as_ref()?;
        let now = self.reached(site);
        if reached.same(&now) {
            return None;
        }
        let listed = self
            .lowerings
            .disk
            .as_ref()
            .map_or_else(|| reached.clone(), |disk| disk.listed(reached));
        listed.changed(&now)
    }

    /// Each declaration `site`'s names reach now, as its lowering reads
    /// them: the interface's list, shared, never copied
    /// (`Interface::reached_at`).
    fn reached(&self, site: Site) -> Lookups {
        let Some((interface, _)) = &self.interface else {
            return Lookups::default();
        };
        interface.reached_at(site)
    }

    /// Let `kept`, a lowering read at `site` that reads each declaration
    /// as its names reach them now (`changed`), share the list they reach
    /// now, as a reused reading does: what holds it then holds one list,
    /// however many compiles kept it.
    fn share(&self, site: Site, kept: &mut Kept) {
        if self.interface.is_some() {
            kept.reached = self.reached(site);
        }
    }

    /// Whether each instance of `looked` is as a kept lowering read it.
    fn holds(&self, looked: &[Looked]) -> bool {
        self.interface
            .as_ref()
            .is_some_and(|(_, instances)| instances.holds(looked))
    }

    /// Each instance `lowered`'s calls looked up, with its digest now.
    fn looked(&self, lowered: &[Lowered]) -> Box<[Looked]> {
        let Some((_, instances)) = &self.interface else {
            return Box::default();
        };
        let bound = lowered
            .iter()
            .flat_map(|lowered| lowered.instances.looked.iter().cloned())
            .collect();
        instances.looked(&bound)
    }

    /// Keep what a part of `source` lowered to under `key`, when there is
    /// one, in memory and in its file, which the disk's thread writes off
    /// the save's path: a part most of whose bodies a save reused is kept
    /// whole again, and encoding it costs what its hits hold.
    pub(super) fn keep(
        &mut self,
        source: source::Id,
        key: Option<Key<'_>>,
        lowered: Vec<Lowered>,
        uses: &[ImportedUse],
        dependencies: &BTreeSet<host::facade::Dependency>,
        outside: Outside,
    ) {
        self.lowered.insert(source);
        outside.name(&mut self.lowerings.named);
        let Some(key) = key else {
            return;
        };
        let origins = Origins::new(&self.identities, uses, super::rebase::placed(&lowered));
        let kept = Kept {
            key: key.digest,
            parts: self
                .parts
                .borrow()
                .get(&(source, key.part))
                .cloned()
                .unwrap_or_default(),
            adapters: adapters(&lowered),
            applications: applications(&lowered),
            looked: self.looked(&lowered),
            lowered: lowered.into_boxed_slice(),
            uses: uses.to_vec().into_boxed_slice(),
            dependencies: dependencies.clone(),
            outside,
            origins,
            reached: self.reached(Site::Source(source)),
            lines: None,
            parsed: None,
        };
        if let Some(disk) = self.lowerings.disk.as_mut() {
            disk.keep_lookups(&kept.reached);
            disk.write_later(self.engine, key.entry(), kept.copied());
        }
        let place = (self.identities.identity(source).into(), key.part);
        self.kept.insert(place, kept);
    }

    /// What a compile parsed of the text of `part` of `source`, which this
    /// compile reused or kept (#1877).
    pub(super) fn parsed(&self, source: source::Id, part: Part) -> Option<&Parsed> {
        let identity = self.identities.identity(source);
        self.kept.get(&(identity.into(), part))?.parsed.as_ref()
    }

    /// Keep `parsed`, this compile's parse of the text of `part` of
    /// `source`, with the part, when this compile reused or kept it.
    pub(super) fn keep_parsed(&mut self, source: source::Id, part: Part, parsed: Parsed) {
        let identity = self.identities.identity(source);
        if let Some(kept) = self.kept.get_mut(&(identity.into(), part)) {
            kept.parsed = Some(parsed);
        }
    }

    /// The key of `body`, one of the bodies of `part` of `source` whose
    /// key is `part_key` (`Session::key`), at the instance `instance` when
    /// it is one: what the part's key writes, but for the other bodies'
    /// texts. So a body whose own text and place are as they were, in a
    /// part whose text outside its bodies is as it was, keeps its lowering
    /// when another body of the part changes (D1152.2). Its ops and
    /// patterns are numbered by its identity, which its item writes, not
    /// by the bodies before it (D1167.4). A function's or method's body
    /// reads the instances its own calls take, not its source's other
    /// bodies' calls, so a save that adds an instance to a crate-source
    /// module keeps each other body's lowering (D1167.2). `None` when
    /// nothing is kept.
    pub(super) fn body_key(
        &self,
        part_key: Option<Key<'_>>,
        outline: &[u8; 32],
        body: super::entry::Body<'_>,
        text: &str,
        instance: Option<&rawr_runtime::item::Key>,
    ) -> Option<BodyKey> {
        let part_key = part_key?;
        let (interface, _) = self.interface.as_ref()?;
        let item = instance.or_else(|| body.key());
        let lines = body.lines();
        // A function of a crate-source module reads its own item's text and
        // what its own names reach, not its module's other items'.
        let place = body.span().map_or(Site::Source(part_key.source), |span| {
            interface.site(part_key.source, span)
        });
        let outline = interface.outline(place).unwrap_or(*outline);
        let parts = Parts::new()
            .written(Input::Item, |digest| {
                // A key's `Debug` can't fail to write.
                framed(digest, &format!("{item:?}"));
            })
            // Its own text at places counted from its first line, so a body
            // a save moves by whole lines keeps its key (D1167.2).
            .written(Input::Body, |digest| {
                let mut written = Written(Sha256::new());
                match lines {
                    Some((first, _)) => body.write_moved_key(&mut written, first),
                    None => body.write_key(&mut written),
                }
                digest.update(written.0.finalize());
                framed(digest, text.trim_start_matches('\n'));
            })
            .with(Input::Outline, outline)
            .written(Input::Level, |digest| {
                // A level's `Debug` can't fail to write.
                framed(digest, &format!("{:?}", self.level));
            })
            .written(Input::Part, |digest| {
                digest.update([u8::from(part_key.part == Part::Script)]);
            });
        let read = interface.lowering_at(place);
        let parts = match (item, &self.calls) {
            (Some(item), Some(calls)) => parts
                .and(&read.without(Input::Calls))
                .with(Input::BodyCalls, calls.of(item)),
            // A function of a crate-source module with no calls of its own
            // read reads its module's.
            _ if matches!(place, Site::Item(_)) => parts
                .and(&read)
                .and(&interface.of(part_key.source).only(Input::Calls)),
            _ => parts.and(&read),
        };
        // An instance of a crate-source module's template reads the
        // program's types its types name as its body reads them, its
        // module's other instances aside (D1167.2, D1188.3).
        let parts = match (place, item.and_then(|item| interface.instance(item))) {
            (Site::Item(_), Some(digest)) => parts.with(Input::InstanceTypeDeclarations, digest),
            _ => parts,
        };
        Some(BodyKey {
            digest: parts.key(b"rawr.lowering.body/v8"),
            lines,
            site: place,
            identity: format!("{item:?} in {}", part_key.identity).into(),
            source: part_key.identity.into(),
            parts,
        })
    }

    /// Each crate operation an earlier successful compile registered that
    /// `ops`, the compile's own by their names, lack (D1165.1). The crate
    /// operations among both are what this compile registers, which the
    /// runner carries once it succeeds.
    pub(super) fn carried_ops<'o>(
        &mut self,
        ops: impl Iterator<Item = (&'o ImmutableString, &'o ExecutableOp)>,
    ) -> Vec<(ImmutableString, ExecutableOp)> {
        // A prelude op is named by what it does, so a callable an earlier
        // generation lowered and a native holder keeps, as the wrapper of a
        // view whose call opened a region (`scope::region`), finds it after
        // a save whose program names it nowhere (D553.5).
        let mut registered = ops
            .filter(|(_, op)| {
                matches!(
                    op,
                    ExecutableOp::Intrinsic { .. }
                        | ExecutableOp::Prelude(_)
                        | ExecutableOp::Kinded { .. }
                        | ExecutableOp::Shaped { .. }
                )
            })
            .map(|(name, op)| (name.clone(), op.clone()))
            .collect::<BTreeMap<_, _>>();
        let mut carried = Vec::new();
        for (name, op) in &self.lowerings.carried_ops {
            if !registered.contains_key(name) {
                registered.insert(name.clone(), op.clone());
                carried.push((name.clone(), op.clone()));
            }
        }
        self.lowerings.registered = Some(registered);
        carried
    }

    /// What the earlier compile kept of a body under `key`, when each of
    /// its reads outside the program reads the same and the runner
    /// admitted each adapter it calls (`Session::reuse`).
    pub(super) fn reuse_body(&mut self, key: &BodyKey, models: &Models) -> Option<&Kept> {
        self.load_body(key);
        // What this runner kept of it in memory first, then each of what
        // its runners kept of it on disk under the same key, each read
        // otherwise (#2698).
        let mut candidates = self
            .earlier_bodies
            .remove(&key.digest)
            .into_iter()
            .chain(
                self.lowerings
                    .loaded
                    .bodies
                    .remove(&key.digest)
                    .into_iter()
                    .flatten(),
            )
            .map(|(_, kept)| kept)
            .collect::<Vec<_>>();
        if rawr_resolve::miss::verbose() {
            self.body_parts
                .insert(key.identity.clone(), key.parts.clone());
        }
        let mut first_input = None;
        let mut chosen = None;
        while !candidates.is_empty() {
            let kept = candidates.remove(0);
            let rebase = kept.origins.onto(&self.identities, None);
            let input = self.body_input(key, &kept, models, rebase.is_some());
            // A body a save moved by whole lines is read where it now is.
            let found = if !input.is_empty() {
                Err(input)
            } else if kept.lines == key.lines {
                Ok(None)
            } else {
                key.lines
                    .ok_or("where it is")
                    .and_then(|lines| {
                        let registry = self.lowerings.registry(self.engine);
                        kept.moved((&*registry, self.lowerings.carrier), lines)
                    })
                    .map(Some)
                    .map_err(str::to_owned)
            };
            match found {
                Ok(moved) => {
                    chosen = Some((moved.unwrap_or(kept), rebase));
                    break;
                }
                Err(input) => {
                    first_input.get_or_insert(input);
                    self.lowerings
                        .loaded
                        .bodies
                        .entry(key.digest)
                        .or_default()
                        .push((key.source.clone(), kept));
                }
            }
        }
        // What isn't taken stays to be found under its key again.
        if !candidates.is_empty() {
            let left = candidates
                .into_iter()
                .map(|kept| (key.source.clone(), kept));
            self.lowerings
                .loaded
                .bodies
                .entry(key.digest)
                .or_default()
                .extend(left);
        }
        let Some((mut kept, rebase)) = chosen else {
            let input = first_input.unwrap_or_else(|| {
                self.lowerings
                    .body_parts
                    .get(&key.identity)
                    .and_then(|kept| kept.first_difference(&key.parts))
                    .map_or_else(
                        || "nothing kept of it".to_owned(),
                        |input| input.to_string(),
                    )
            });
            self.body_misses.missed(&input, &key.identity);
            return None;
        };
        if let Some(rebase) = &rebase {
            kept.uses.rebase(rebase);
            kept.origins.rebase(rebase);
        }
        self.share(key.site, &mut kept);
        self.body_misses.reused();
        kept.outside.name(&mut self.lowerings.named);
        let (_, kept) = self
            .bodies
            .entry(key.digest)
            .or_insert((key.source.clone(), kept));
        Some(kept)
    }

    /// What `kept`, a body's lowering under `key`, reads otherwise now,
    /// whose ids `rebases` to this compile's: empty when it reads each as
    /// it did.
    fn body_input(&self, key: &BodyKey, kept: &Kept, models: &Models, rebases: bool) -> String {
        if !self.holds(&kept.looked) {
            "an instance its calls look up".to_owned()
        } else if let Some(changed) = self.changed(key.site, &kept.reached) {
            changed
        } else if !kept.outside.holds(models) {
            kept.outside.changed(models).to_owned()
        } else if !kept.admitted(&models.host) {
            "an adapter or application the runner lacks".to_owned()
        } else if !rebases {
            "the place of a source its code writes".to_owned()
        } else {
            String::new()
        }
    }

    /// Read what the runner's disk holds of the body under `key` the
    /// first time a compile looks it up: its key's file alone (`Loaded`,
    /// #2698).
    fn load_body(&mut self, key: &BodyKey) {
        let lowerings = &mut *self.lowerings;
        let Some(disk) = lowerings.disk.as_mut() else {
            return;
        };
        let Some(bodies) = lowerings.loaded.read::<Vec<Kept>>(
            (self.engine, disk),
            &key.source,
            Held::Bodies,
            &key.digest,
        ) else {
            return;
        };
        lowerings
            .loaded
            .bodies
            .entry(key.digest)
            .or_default()
            .extend(bodies.into_iter().map(|kept| (key.source.clone(), kept)));
    }

    /// Keep what a body lowered to under `key`.
    pub(super) fn keep_body(
        &mut self,
        key: Option<BodyKey>,
        lowered: &Lowered,
        uses: &[ImportedUse],
        dependencies: &BTreeSet<host::facade::Dependency>,
        outside: Outside,
    ) {
        self.bodies_lowered += 1;
        let Some(key) = key else {
            return;
        };
        #[cfg(any(test, feature = "test-fixtures"))]
        self.lowerings
            .afresh
            .push(format!("lowered {}", key.identity).into());
        let lowered = std::slice::from_ref(lowered);
        let looked = self.looked(lowered);
        let reached = self.reached(key.site);
        let origins = Origins::new(&self.identities, uses, super::rebase::placed(lowered));
        self.bodies_made.insert(key.digest);
        let kept = Kept {
            key: key.digest,
            parts: Parts::new(),
            lowered: lowered.to_vec().into_boxed_slice(),
            uses: uses.to_vec().into_boxed_slice(),
            dependencies: dependencies.clone(),
            adapters: adapters(lowered),
            applications: applications(lowered),
            outside,
            looked,
            origins,
            reached,
            lines: key.lines,
            parsed: None,
        };
        self.bodies.insert(key.digest, (key.source, kept));
    }

    /// The compile succeeded: what the earlier one kept and this one
    /// didn't reuse is gone, but for the bodies of each part it reused
    /// whole, which a later compile that lowers the part again reuses
    /// body by body, and what its interfaces made is on disk.
    pub(super) fn succeeded(&mut self) {
        self.earlier.clear();
        let reused = &self.reused;
        self.earlier_bodies
            .retain(|_, (source, _)| reused.contains(source));
        store_interfaces(self.engine, self.lowerings);
    }
}

impl Drop for Session<'_> {
    fn drop(&mut self) {
        let mut kept = std::mem::take(&mut self.earlier);
        kept.append(&mut self.kept);
        self.lowerings.kept = kept;
        self.lowerings.lowered += self.lowered.len();
        let mut bodies = std::mem::take(&mut self.earlier_bodies);
        bodies.append(&mut self.bodies);
        self.lowerings.bodies = bodies;
        self.lowerings.bodies_lowered += self.bodies_lowered;
        self.lowerings.body_parts.append(&mut self.body_parts);
        store_bodies(self.engine, self.lowerings, &self.bodies_made);
    }
}

/// Keep on `lowerings`' disk, for the next runner, the lowering of each
/// body under a key of `made`, which a compile lowered, whether or not
/// the compile succeeded, each in its key's file (#2698). The disk's
/// thread writes them, off the save's path.
fn store_bodies(engine: &Engine, lowerings: &mut Lowerings, made: &BTreeSet<[u8; 32]>) {
    let Some(disk) = lowerings.disk.as_mut() else {
        return;
    };
    for digest in made {
        let Some((identity, kept)) = lowerings.bodies.get(digest) else {
            continue;
        };
        disk.keep_lookups(&kept.reached);
        // Each lowering the file holds that this isn't (`Kept::same`),
        // valid by its reads, stays, retired only by a lowering made again
        // in its place, never by its age (#2698).
        lowerings.loaded.write(
            (engine, disk),
            (identity, Held::Bodies, digest),
            vec![kept.copied()],
            |mut bodies: Vec<Kept>, held: Option<Vec<Kept>>| {
                for kept in held.unwrap_or_default() {
                    if !bodies.iter().any(|body| body.same(&kept)) {
                        bodies.push(kept);
                    }
                }
                bodies
            },
        );
    }
}

/// What one source's check found (`imported`): the crates' items its
/// bodies use, the facades they depend on, and what the check did outside
/// the program, under the key it was checked at.
#[derive(serde::Deserialize, serde::Serialize)]
pub(super) struct Checked {
    key: [u8; 32],
    /// The key's named inputs (D1167.1).
    #[serde(default)]
    parts: Parts,
    pub(super) uses: Box<[ImportedUse]>,
    pub(super) dependencies: BTreeSet<host::facade::Dependency>,
    pub(super) outside: Outside,
    /// Each instance its bodies' calls looked up, with its digest as they
    /// read it: it is reused only while each is the same (D1167.2).
    #[serde(default)]
    looked: Box<[Looked]>,
    /// Which source each id its uses hold named when it was kept, which a
    /// reuse rewrites to the current compile's (D1167.4).
    #[serde(default)]
    origins: Origins,
    /// Each declaration its source's names reached, with its digest as its
    /// lowering read it: it is reused only while they reach each as it
    /// was, and no other, which its key leaves out (D1167.2). It shares
    /// the interface's list (`Interface::reached`).
    #[serde(default)]
    reached: Lookups,
}

/// One check's use of its compiler's kept checks: a source is lowered
/// again only when something its check reads changed, as a runner's
/// compile lowers a source again (`Session`). What it keeps goes back to
/// the compiler's lowerings when it drops: on a failed check, with what
/// the earlier check kept of the sources it didn't reach.
pub(super) struct Checks<'e> {
    engine: &'e Engine,
    lowerings: &'e mut Lowerings,
    /// What each source's check reads of the program.
    interface: Interface,
    /// Each template's instances, which a check reads of each instance
    /// its calls look up.
    instances: Instances,
    earlier: BTreeMap<Box<str>, Checked>,
    kept: BTreeMap<Box<str>, Checked>,
    /// The program's sources by their identities, which a kept check's
    /// ids are rebased to.
    identities: Identities,
    /// The named inputs of each source's key this check made, by the
    /// source's identity (D1167.1).
    parts: std::cell::RefCell<BTreeMap<Box<str>, Parts>>,
    /// What this check's sources reused and missed.
    misses: Misses,
    /// Each body's calls, which a body's key reads in place of its
    /// source's (`Session::body_key`).
    calls: Option<Calls>,
    /// What the earlier checks found of each body, by its key.
    earlier_bodies: BTreeMap<[u8; 32], BodyChecked>,
    /// What this check found or reused of each body, by its key.
    bodies: BTreeMap<[u8; 32], BodyChecked>,
    /// The keys of the bodies this check lowered, whose files it writes.
    bodies_made: BTreeSet<[u8; 32]>,
    /// The identities of the sources this check reused whole, whose
    /// bodies' findings stay for a later check that checks them again.
    reused: BTreeSet<Box<str>>,
    /// How many bodies this check lowered.
    bodies_checked: usize,
    /// What this check's bodies reused and missed.
    body_misses: Misses,
}

/// What one body's check found (`imported`), under the key it was checked
/// at (`Checks::body_key`): the crates' items it uses, the facades they
/// depend on, what it did outside the program, the instances its calls
/// looked up, and what the check reads of it beside its uses, so a source
/// checked again reuses each body whose own text and reads are as they
/// were (#2736).
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(super) struct BodyChecked {
    key: [u8; 32],
    /// The identity of its source.
    source: Box<str>,
    pub(super) uses: Box<[ImportedUse]>,
    pub(super) dependencies: BTreeSet<host::facade::Dependency>,
    pub(super) outside: Outside,
    /// Each instance its calls looked up, which its source's check keeps.
    pub(super) bound: super::demand::BoundInstances,
    /// The same, each with its digest as it read it: it is reused only
    /// while each is the same (D1167.2).
    looked: Box<[Looked]>,
    /// Which source each id its uses hold named when it was kept.
    origins: Origins,
    /// Each declaration its names reached, with its digest.
    reached: Lookups,
    /// The method whose body runs only where native code lends, and the
    /// item that lends it, when it is one.
    pub(super) lending: Option<(rawr_runtime::item::Key, ImmutableString)>,
    /// Each call of a program trait method it makes outside the trait.
    pub(super) method_calls: Box<[(rawr_runtime::item::Key, Span)]>,
}

/// A body's check's key (`Checks::body_key`).
pub(super) struct CheckedBodyKey {
    digest: [u8; 32],
    site: Site,
    identity: Box<str>,
    /// The identity of the body's source.
    source: Box<str>,
}

impl<'e> Checks<'e> {
    /// The checks of a check lent `lowerings`; `None` when what the
    /// sources read can't be written.
    pub(super) fn open(
        engine: &'e Engine,
        lowerings: &'e mut Lowerings,
        program: &Program,
        models: &Models,
    ) -> Option<Self> {
        let interface = interface(engine, lowerings, program, models)?;
        let instances = Instances::new(
            engine,
            (program, models),
            &mut lowerings.remembered,
            lowerings.disk.as_mut(),
        )?;
        let earlier = std::mem::take(&mut lowerings.checks);
        let earlier_bodies = std::mem::take(&mut lowerings.checked_bodies);
        let calls = Calls::new(&models.instances);
        Some(Self {
            engine,
            lowerings,
            interface,
            instances,
            earlier,
            kept: BTreeMap::new(),
            identities: Identities::new(program),
            parts: std::cell::RefCell::new(BTreeMap::new()),
            misses: Misses::new(Family::Check),
            calls,
            earlier_bodies,
            bodies: BTreeMap::new(),
            bodies_made: BTreeSet::new(),
            reused: BTreeSet::new(),
            bodies_checked: 0,
            body_misses: Misses::new(Family::BodyCheck),
        })
    }

    /// The key `body` of `program`'s `source` is checked at, whose text is
    /// `text`, in a source whose text but for its bodies' is `outline`:
    /// what its source's key writes but for the other bodies' texts, as a
    /// runner's lowering keys a body (`Session::body_key`). Its places are
    /// where it is, as the uses it finds hold them, so a body another
    /// body's edit moves by lines is checked again.
    pub(super) fn body_key(
        &self,
        (program, source): (&Program, source::Id),
        outline: &[u8; 32],
        body: super::entry::Body<'_>,
        text: &str,
    ) -> CheckedBodyKey {
        let item = body.key();
        let site = body.span().map_or(Site::Source(source), |span| {
            self.interface.site(source, span)
        });
        let outline = self.interface.outline(site).unwrap_or(*outline);
        let identity = program.source().identity_at(source);
        let parts = Parts::new()
            .written(Input::Identity, |digest| framed(digest, identity))
            .written(Input::Item, |digest| {
                // A key's `Debug` can't fail to write.
                framed(digest, &format!("{item:?}"));
            })
            .written(Input::Body, |digest| {
                let mut written = Written(Sha256::new());
                body.write_key(&mut written);
                digest.update(written.0.finalize());
                framed(digest, text);
            })
            .with(Input::Outline, outline);
        let read = self.interface.lowering_at(site);
        let parts = match (item, &self.calls) {
            (Some(item), Some(calls)) => parts
                .and(&read.without(Input::Calls))
                .with(Input::BodyCalls, calls.of(item)),
            _ => parts.and(&read),
        };
        CheckedBodyKey {
            digest: parts.key(b"rawr.check.body/v1"),
            site,
            identity: format!("{item:?} in {identity}").into(),
            source: self.identities.identity(source).into(),
        }
    }

    /// What an earlier check found of a body under `key`, when each of its
    /// reads reads the same: kept in memory, else in its key's file
    /// (#2736). Its uses are rebased to this check's sources.
    pub(super) fn reuse_body(
        &mut self,
        key: &CheckedBodyKey,
        models: &Models,
    ) -> Option<&BodyChecked> {
        let earlier = self
            .earlier_bodies
            .remove(&key.digest)
            .filter(|earlier| earlier.key == key.digest)
            .or_else(|| {
                let entry = disk::Entry {
                    identity: &key.source,
                    kind: disk::Kind::CheckedBody,
                    key: &key.digest,
                };
                self.lowerings
                    .disk
                    .as_mut()?
                    .read::<BodyChecked>(self.engine, entry)
            });
        let reached = self.interface.reached_at(key.site);
        let input = match &earlier {
            None => Some("nothing kept of it".to_owned()),
            Some(earlier) if earlier.key != key.digest => Some("its key".to_owned()),
            Some(earlier) if !self.instances.holds(&earlier.looked) => {
                Some("an instance its calls look up".to_owned())
            }
            Some(earlier) if let Some(changed) = earlier.reached.changed(&reached) => Some(changed),
            Some(earlier) if !earlier.outside.holds(models) => {
                Some(earlier.outside.changed(models).to_owned())
            }
            Some(_) => None,
        };
        let rebase = earlier
            .as_ref()
            .and_then(|earlier| earlier.origins.onto(&self.identities, None));
        let input = input.or_else(|| {
            rebase
                .is_none()
                .then(|| "the source a use it found names".to_owned())
        });
        if let Some(input) = input {
            self.body_misses.missed(&input, &key.identity);
            return None;
        }
        let (mut earlier, rebase) = (earlier?, rebase?);
        earlier.uses.rebase(&rebase);
        earlier.origins.rebase(&rebase);
        earlier.reached = reached;
        self.body_misses.reused();
        earlier.outside.name(&mut self.lowerings.named);
        Some(self.bodies.entry(key.digest).or_insert(earlier))
    }

    /// Keep what the check of a body under `key` found, in memory and in
    /// its key's file, which the disk's thread writes once the check is
    /// done.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn keep_body(
        &mut self,
        key: CheckedBodyKey,
        uses: &[ImportedUse],
        dependencies: BTreeSet<host::facade::Dependency>,
        outside: Outside,
        bound: super::demand::BoundInstances,
        lending: Option<(rawr_runtime::item::Key, ImmutableString)>,
        method_calls: Box<[(rawr_runtime::item::Key, Span)]>,
    ) {
        self.bodies_checked += 1;
        let checked = BodyChecked {
            key: key.digest,
            source: key.source,
            uses: uses.to_vec().into_boxed_slice(),
            dependencies,
            outside,
            looked: self.instances.looked(&bound),
            bound,
            origins: Origins::new(&self.identities, uses, []),
            reached: self.interface.reached_at(key.site),
            lending,
            method_calls,
        };
        self.bodies_made.insert(key.digest);
        self.bodies.insert(key.digest, checked);
    }

    /// Count a body this check lowered that no key keeps.
    pub(super) fn count_body(&mut self) {
        self.bodies_checked += 1;
    }

    /// The key `source` is checked at, whose bodies are `bodies`, in the
    /// order the check lowers them: each its item's key (`None` for the
    /// source's statements outside its items) and the body, whose text is
    /// the source's by where it is (`Session::key`).
    pub(super) fn key<'b>(
        &self,
        source: source::Id,
        program: &Program,
        bodies: impl Iterator<Item = (Option<&'b rawr_runtime::item::Key>, &'b Body<'b>)>,
    ) -> [u8; 32] {
        let mut written = Written(Sha256::new());
        for (key, body) in bodies {
            // A key's `Debug` can't fail to write.
            let _ = write!(written, "{key:?}");
            body.write_key(&mut written);
        }
        let identity = program.source().identity_at(source);
        let name = self.identities.identity(source);
        let parts = Parts::new()
            .written(Input::Identity, |digest| framed(digest, identity))
            .written(Input::Text, |digest| {
                framed(digest, program.source().text_at(source));
            })
            .with(Input::Bodies, written.0.finalize().into())
            .and(&self.interface.lowering(source));
        let key = parts.key(b"rawr.check.source/v7");
        self.parts.borrow_mut().insert(name.into(), parts);
        key
    }

    /// What the earlier check found of `program`'s `source` under `key`,
    /// when each of its reads outside the program reads the same: kept in
    /// memory by the source's name, as the inline modules of one file are
    /// each their own, and on disk by its path and its key, which a check
    /// of another project shares.
    pub(super) fn reuse(
        &mut self,
        (program, source): (&Program, source::Id),
        key: [u8; 32],
        models: &Models,
    ) -> Option<&Checked> {
        let identity = program.source().identity_at(source);
        let name = Box::<str>::from(self.identities.identity(source));
        let reached = self.interface.reached(source);
        let parts = self.parts.borrow();
        let now = parts.get(&name);
        let earlier = self.earlier.remove(&name);
        let input = earlier.as_ref().map(|earlier| {
            match now.and_then(|now| earlier.parts.first_difference(now)) {
                Some(input) => input.to_string(),
                None if earlier.key != key => "its key".to_owned(),
                None if !self.instances.holds(&earlier.looked) => {
                    "an instance its bodies' calls look up".to_owned()
                }
                None if let Some(changed) = earlier.reached.changed(&reached) => changed,
                None if earlier.origins.onto(&self.identities, None).is_none() => {
                    "the source a use it found names".to_owned()
                }
                None => earlier.outside.changed(models).to_owned(),
            }
        });
        drop(parts);
        let earlier = earlier
            .filter(|earlier| earlier.key == key)
            .or_else(|| {
                let entry = disk::Entry {
                    identity,
                    kind: disk::Kind::Check,
                    key: &key,
                };
                self.lowerings
                    .checks_disk
                    .as_mut()?
                    .read::<Checked>(self.engine, entry)
            })
            .filter(|earlier| {
                earlier.key == key
                    && self.instances.holds(&earlier.looked)
                    && earlier.reached.same(&reached)
                    && earlier.outside.holds(models)
            })
            .and_then(|mut earlier| {
                let rebase = earlier.origins.onto(&self.identities, None)?;
                earlier.uses.rebase(&rebase);
                earlier.origins.rebase(&rebase);
                earlier.reached = reached.clone();
                Some(earlier)
            });
        let Some(earlier) = earlier else {
            let input = input.unwrap_or_else(|| "nothing kept of it".to_owned());
            self.misses.missed(&input, &name);
            return None;
        };
        self.misses.reused();
        earlier.outside.name(&mut self.lowerings.named);
        self.reused.insert(name.clone());
        Some(self.kept.entry(name).or_insert(earlier))
    }

    /// Keep what the check of `program`'s `source` found under `key`,
    /// whose bodies' calls looked up the instances `looked` (`reuse`).
    pub(super) fn keep(
        &mut self,
        (program, source): (&Program, source::Id),
        key: [u8; 32],
        uses: Vec<ImportedUse>,
        dependencies: BTreeSet<host::facade::Dependency>,
        outside: Outside,
        looked: Option<&super::demand::BoundInstances>,
    ) {
        let identity = program.source().identity_at(source);
        let name = Box::<str>::from(self.identities.identity(source));
        let origins = Origins::new(&self.identities, &uses, []);
        let checked = Checked {
            key,
            parts: self.parts.borrow().get(&name).cloned().unwrap_or_default(),
            uses: uses.into_boxed_slice(),
            dependencies,
            outside,
            looked: looked.map_or_else(Box::default, |looked| self.instances.looked(looked)),
            origins,
            reached: self.interface.reached(source),
        };
        if let Some(disk) = self.lowerings.checks_disk.as_mut() {
            let entry = disk::Entry {
                identity,
                kind: disk::Kind::Check,
                key: &key,
            };
            disk.keep_lookups(&checked.reached);
            disk.write(self.engine, entry, &checked);
        }
        self.kept.insert(name, checked);
    }

    /// The check succeeded: what the earlier one kept and this one didn't
    /// reuse is gone, and what its interfaces made is on disk.
    pub(super) fn succeeded(&mut self) {
        self.earlier.clear();
        let reused = &self.reused;
        self.earlier_bodies
            .retain(|_, body| reused.contains(&body.source));
        store_interfaces(self.engine, self.lowerings);
    }
}

/// A compile or a check lent `lowerings` succeeded: their disk, a
/// runner's, holds what its interfaces made for the next runner (#1899).
fn store_interfaces(engine: &Engine, lowerings: &mut Lowerings) {
    lowerings
        .remembered
        .succeeded(engine, lowerings.disk.as_mut());
}

impl Drop for Checks<'_> {
    fn drop(&mut self) {
        let mut kept = std::mem::take(&mut self.earlier);
        kept.append(&mut self.kept);
        self.lowerings.checks = kept;
        let mut bodies = std::mem::take(&mut self.earlier_bodies);
        if let Some(disk) = self.lowerings.disk.as_mut() {
            for digest in &self.bodies_made {
                let Some(body) = self.bodies.get(digest) else {
                    continue;
                };
                disk.keep_lookups(&body.reached);
                let entry = disk::Entry {
                    identity: &body.source,
                    kind: disk::Kind::CheckedBody,
                    key: digest,
                };
                disk.write_later(self.engine, entry, body.clone());
            }
        }
        bodies.append(&mut self.bodies);
        self.lowerings.checked_bodies = bodies;
        self.lowerings.bodies_checked += self.bodies_checked;
        self.body_misses.said();
    }
}

/// Each adapter the ops of `lowered` call, once.
fn adapters(lowered: &[Lowered]) -> Box<[host::structural::Definition]> {
    let mut adapters = BTreeSet::new();
    for op in lowered.iter().flat_map(|lowered| &lowered.ops) {
        op.adapters(&mut adapters);
    }
    adapters.into_iter().cloned().collect()
}

fn applications(lowered: &[Lowered]) -> Box<[[u8; 32]]> {
    let mut applications = BTreeSet::new();
    for op in lowered.iter().flat_map(|lowered| &lowered.ops) {
        op.applications(&mut applications);
    }
    applications.into_iter().copied().collect()
}

impl Lowered {
    /// This kept lowering for a new generation of the program: what an op
    /// or a pattern holds of the generation it was made in made again.
    /// `None` when one can't be, and the body is lowered again.
    /// Its ops and patterns are made once, and the rest copied only
    /// once both are.
    pub(super) fn renewed(&self, models: &Models) -> Option<Self> {
        let ops = self
            .ops
            .iter()
            .map(|op| op.renewed(models))
            .collect::<Option<_>>()?;
        let patterns = self
            .patterns
            .iter()
            .map(|pattern| models.renewed_pattern(pattern))
            .collect::<Option<_>>()?;
        Some(Self {
            source: self.source.clone(),
            locations: self.locations.clone(),
            ops,
            patterns,
            closures: self.closures.clone(),
            declared: self.declared.clone(),
            hidden: self.hidden.clone(),
            instances: self.instances.clone(),
        })
    }
}

/// An allocation that remembers what it charged, which a kept lowering
/// charges again when it is reused.
pub(super) struct Recording<'a> {
    pub(super) inner: &'a mut dyn host::ImportAllocation,
    pub(super) charges: Vec<Charge>,
}

impl host::ImportAllocation for Recording<'_> {
    fn retain_checked(
        &mut self,
        items: Option<usize>,
        bytes: Option<usize>,
    ) -> Result<(), host::Error> {
        self.inner.retain_checked(items, bytes)?;
        self.charges.push((items, bytes));
        Ok(())
    }

    fn support_owner(&self) -> Option<rawr_runtime::keep::Keep> {
        self.inner.support_owner()
    }
}

/// What each source's lowering reads of `program`; `None` when it can't
/// be written. `lowerings` keep what its interfaces made, and what they
/// read of the native surface.
pub(super) fn interface(
    engine: &Engine,
    lowerings: &mut Lowerings,
    program: &Program,
    models: &Models,
) -> Option<Interface> {
    let registered = models.host.facades().len();
    let kept = lowerings
        .native
        .take()
        .filter(|(at, native)| *at == registered && native.is_of(program.own()));
    let native = kept.map_or_else(
        || {
            rawr_runtime::Shared::new(Native::outlined(program, &models.host, |image, held| {
                outline(engine, lowerings.disk.as_mut(), image, held)
            }))
        },
        |(_, native)| native,
    );
    // What the compile's earlier rounds and passes read that its rounds
    // keep as it was (#2698).
    let stamp = Stamp::of(program, models, registered);
    let kept = lowerings
        .base
        .take()
        .filter(|_| !super::models::rebuilding());
    let base = match kept {
        Some((at, base)) if at == stamp => Some(base),
        // A round that revealed outputs since, and changed nothing else
        // the base reads, digests again only what holds those (#2698).
        Some((at, base)) => match at.revealing(&stamp, models) {
            Some(revealed) => base.revealed(
                (engine, lowerings.disk.as_mut()),
                (program, &models.instances),
                &mut lowerings.remembered,
                revealed,
            ),
            // A later round of the compile, whose pieces joined or whose
            // instances moved what a declaration holds, carries over each
            // declaration as it was (#2698).
            None if at.grows_into(&stamp) => base.extend(
                engine,
                (program, models),
                (&mut lowerings.remembered, lowerings.disk.as_mut()),
                (&native, lowerings.carrier),
            ),
            None => None,
        },
        None => None,
    };
    let base = base.or_else(|| {
        Base::new(
            engine,
            program,
            models,
            &mut lowerings.remembered,
            lowerings.disk.as_mut(),
            &native,
            lowerings.carrier,
        )
    });
    lowerings.native = Some((registered, native));
    let base = base?;
    let interface = base.finish(program, &models.instances);
    lowerings.base = Some((stamp, base));
    interface
}

/// What an interface's `Base` reads that a compile's rounds and passes may
/// change: the compile, by its models' generation, the templates and the
/// impls instanced per use, the outputs a reveal named, the calls native
/// code makes of the instances, and the facades the engine holds. A round that
/// adds only instances keeps it (`Base`, #2698).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stamp {
    generation: rawr_runtime::program::GenerationId,
    /// How many sources the program holds: a piece a round appended is
    /// one more (D1187.3).
    sources: usize,
    templates: usize,
    impls: usize,
    revealed: usize,
    natives: usize,
    registered: usize,
}

impl Stamp {
    /// Whether `now` is of a later round of this stamp's compile against
    /// the same facades: the base of this one is extended to it
    /// (`Base::extend`).
    fn grows_into(&self, now: &Self) -> bool {
        self.generation == now.generation
            && self.registered == now.registered
            && self.sources <= now.sources
    }

    /// The members whose outputs `models` revealed since this stamp, when
    /// `now` differs from it by those alone.
    fn revealing<'m>(
        &self,
        now: &Self,
        models: &'m Models,
    ) -> Option<&'m [rawr_resolve::instantiation::Member]> {
        let same = Self {
            revealed: now.revealed,
            ..*self
        };
        (same == *now && self.revealed < now.revealed)
            .then(|| models.revealed_members.get(self.revealed..now.revealed))
            .flatten()
    }

    fn of(program: &Program, models: &Models, registered: usize) -> Self {
        // A wasm32 runner records no native instances (resolve's `record`).
        #[cfg(target_arch = "wasm32")]
        let natives = 0;
        #[cfg(not(target_arch = "wasm32"))]
        let natives = if program.natives().is_empty() {
            0
        } else {
            let called = program
                .natives()
                .iter()
                .map(|native| native.path.as_str())
                .collect::<BTreeSet<_>>();
            models
                .instances
                .types
                .keys()
                .filter_map(|key| key.island_path())
                .filter(|(_, path)| called.contains(path.as_str()))
                .count()
        };
        Self {
            generation: models.runtime.generation(),
            sources: program.source().len(),
            templates: models.instances.templates.len(),
            impls: models.instances.impls.len(),
            revealed: models.revealed,
            natives,
            registered,
        }
    }
}

/// The outline of `image`'s facades at `held`: the one an earlier runner
/// of the same image kept in `disk` at its key, or one made and kept there
/// (#1755).
fn outline(
    engine: &Engine,
    mut disk: Option<&mut Disk>,
    image: &dyn host::source::Image,
    held: &[usize],
) -> host::outline::Outline {
    let key = image.outline_key(held);
    let entry = disk::Entry {
        identity: "",
        kind: disk::Kind::Outline,
        key: key.as_bytes(),
    };
    let kept = disk
        .as_deref_mut()
        .and_then(|disk| disk.read::<host::outline::Outline>(engine, entry));
    kept.unwrap_or_else(|| {
        let outline = image.outline(held);
        if let Some(disk) = disk {
            disk.write(engine, entry, &outline);
        }
        outline
    })
}

impl ExecutableOp {
    /// Each adapter the op calls into `adapters`: its own, or a witnessed
    /// op's template's, which each instance calls.
    fn adapters<'o>(&'o self, adapters: &mut BTreeSet<&'o host::structural::Definition>) {
        match self {
            Self::Imported { proof } => {
                adapters.insert(proof.definition());
            }
            Self::Witnessed(op) => op.template.adapters(adapters),
            _ => {}
        }
    }

    /// Each proof-backed application the op calls into `applications`:
    /// its own, or a witnessed op's template's.
    fn applications<'o>(&'o self, applications: &mut BTreeSet<&'o [u8; 32]>) {
        match self {
            Self::Intrinsic { proof } => applications.extend(proof.application()),
            Self::Witnessed(op) => op.template.applications(applications),
            _ => {}
        }
    }

    /// This op for a new generation of the program: each program type it
    /// holds as the program has it now, a struct that gained a private
    /// field among them (#1885), a default value made again in its model,
    /// a witnessed op with no instance yet. `None` when a type it holds is
    /// gone or the default can't be made.
    fn renewed(&self, models: &Models) -> Option<Self> {
        let schema = |identity: &rawr_runtime::type_def::Identity| models.schema(identity);
        Some(match self {
            Self::Struct { definition, .. } => match models.nominal(definition)? {
                Nominal::Struct { definition, item } => Self::Struct {
                    definition: definition.clone(),
                    item: item.clone(),
                },
                Nominal::Enum { .. } => return None,
            },
            Self::Enum {
                definition,
                variant,
                ..
            } => match models.nominal(definition)? {
                Nominal::Enum { definition, item } => Self::Enum {
                    definition: definition.clone(),
                    item: item.clone(),
                    variant: *variant,
                },
                Nominal::Struct { .. } => return None,
            },
            Self::MatchSubject { definition, .. } => match models.nominal(definition)? {
                Nominal::Enum { definition, item } => Self::MatchSubject {
                    definition: definition.clone(),
                    item: item.clone(),
                },
                Nominal::Struct { .. } => return None,
            },
            Self::Clone { definition } => Self::Clone {
                definition: models.nominal(definition)?.definition().clone(),
            },
            Self::Debug { definition } => Self::Debug {
                definition: models.nominal(definition)?.definition().clone(),
            },
            Self::Equal { definition } => Self::Equal {
                definition: models.nominal(definition)?.definition().clone(),
            },
            Self::Validate { definition } => Self::Validate {
                definition: models.nominal(definition)?.definition().clone(),
            },
            Self::Default { definition } => Self::Default {
                definition: models.nominal(definition)?.definition().clone(),
            },
            Self::Intrinsic { proof } => Self::Intrinsic {
                proof: proof.renewed(&schema)?,
            },
            Self::Imported { proof } => Self::Imported {
                proof: proof.renewed(&schema)?,
            },
            Self::Projection { proof } => Self::Projection {
                proof: Box::new(proof.renewed(&schema)?),
            },
            Self::Sequence(constructor) => Self::Sequence(constructor.renewed(&schema)?),
            Self::CallableObject(coercion) => Self::CallableObject(coercion.renewed(&schema)?),
            Self::ExportedStatic(read) => Self::ExportedStatic(read.renewed(&schema)?),
            Self::StandIn(_) | Self::BoxedCallable => self.clone(),
            Self::Witnessed(op) => Self::Witnessed(Box::new(super::op::WitnessedOp::new(
                op.template.renewed(models)?,
                op.witnesses,
            ))),
            Self::Symbolic { .. }
            | Self::Prelude(_)
            | Self::Kinded { .. }
            | Self::Shaped { .. } => self.clone(),
        })
    }
}

impl Models {
    /// `pattern` with each program type it checks a part against as the
    /// program has it now (`ExecutableOp::renewed`).
    fn renewed_pattern(&self, pattern: &NominalPattern) -> Option<NominalPattern> {
        let each = |patterns: &[NominalPattern]| -> Option<Box<[NominalPattern]>> {
            patterns
                .iter()
                .map(|pattern| self.renewed_pattern(pattern))
                .collect()
        };
        let boxed = |pattern: &NominalPattern| Some(Box::new(self.renewed_pattern(pattern)?));
        Some(match pattern {
            NominalPattern::Binding { name, expected } => NominalPattern::Binding {
                name: name.clone(),
                expected: self.renewed_payload(expected)?,
            },
            NominalPattern::Part { name, expected } => NominalPattern::Part {
                name: name.clone(),
                expected: self.renewed_payload(expected)?,
            },
            NominalPattern::Discard { expected } => NominalPattern::Discard {
                expected: self.renewed_payload(expected)?,
            },
            NominalPattern::Enum(pattern) => NominalPattern::Enum(NominalEnumPattern {
                schema: self.schema(&pattern.identity)?,
                payload: each(&pattern.payload)?,
                ..pattern.clone()
            }),
            NominalPattern::Option(pattern) => NominalPattern::Option(match pattern {
                Some(pattern) => Some(boxed(pattern)?),
                None => None,
            }),
            NominalPattern::Result(pattern) => NominalPattern::Result(match pattern {
                Ok(pattern) => Ok(boxed(pattern)?),
                Err(pattern) => Err(boxed(pattern)?),
            }),
            NominalPattern::Cow { owned, payload } => NominalPattern::Cow {
                owned: *owned,
                payload: boxed(payload)?,
            },
            NominalPattern::Tuple(members) => NominalPattern::Tuple(each(members)?),
            NominalPattern::Struct(members) => NominalPattern::Struct(each(members)?),
            NominalPattern::Slice {
                before,
                rest,
                after,
            } => NominalPattern::Slice {
                before: each(before)?,
                rest: match rest {
                    Some(rest) => Some(boxed(rest)?),
                    None => None,
                },
                after: each(after)?,
            },
            NominalPattern::Or(alternatives) => NominalPattern::Or(each(alternatives)?),
            NominalPattern::At {
                name,
                pattern,
                part,
            } => NominalPattern::At {
                name: name.clone(),
                pattern: boxed(pattern)?,
                part: *part,
            },
            NominalPattern::Literal(_) | NominalPattern::Range { .. } => pattern.clone(),
        })
    }

    /// `payload` as the program has it now (`ExecutableOp::renewed`).
    fn renewed_payload(&self, payload: &NominalPayloadType) -> Option<NominalPayloadType> {
        Some(match payload {
            NominalPayloadType::Script { identity, .. } => NominalPayloadType::Script {
                identity: identity.clone(),
                schema: self.schema(identity)?,
            },
            NominalPayloadType::Unit | NominalPayloadType::Host(_) | NominalPayloadType::Any => {
                payload.clone()
            }
        })
    }
}

impl Models {
    /// The program's type `definition` names, by its key, as the program
    /// has it now.
    fn nominal(&self, definition: &rawr_runtime::type_def::Definition) -> Option<&Nominal> {
        self.by_identity
            .get(&rawr_runtime::type_def::Identity::Script(
                definition.key().clone(),
            ))
    }

    /// The schema the program's type `identity` has now.
    fn schema(
        &self,
        identity: &rawr_runtime::type_def::Identity,
    ) -> Option<rawr_runtime::program::schema::Fingerprint> {
        Some(
            self.by_identity
                .get(identity)?
                .definition()
                .schema()
                .clone(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{adapters, applications, Kept, Outside};
    use super::{Keeping, Scanned, Stored};
    use crate::interface::{Lookup, Lookups};

    /// A reading of nothing that read `reached`.
    fn scanned(reached: &Lookups) -> Scanned {
        Scanned {
            found: super::Found::default(),
            outside: Outside::new(Vec::new(), Vec::new()),
            instances: Box::default(),
            looked: Box::default(),
            stamp: [0; 32],
            stamped: super::Parts::new(),
            origins: crate::rebase::Origins::default(),
            reached: reached.clone(),
            lines: Some((4, 6)),
            used: false,
            current: false,
            unused: 0,
        }
    }

    /// Of a key a reveal looks up, a reading the reveal before used stays
    /// kept though this one didn't use it, and one neither used is gone
    /// (#2698): two rounds whose calls bind otherwise each keep the
    /// reading of theirs, as a round that opens an import's module.
    #[test]
    fn a_reading_the_reveal_before_used_stays_kept() {
        let engine = rawr_runtime::Engine::new();
        let mut lowerings = super::Lowerings::new();
        let reached = Lookups::default();
        let reading = |stamp: u8, used: bool| Scanned {
            stamp: [stamp; 32],
            used,
            ..scanned(&reached)
        };
        // One reveal that looks the key up, with the readings it then holds
        // marked by whether it used each, and the stamps it keeps.
        let mut reveal = |looked: &dyn Fn(Vec<Scanned>) -> Vec<Scanned>| {
            let mut readings = super::Readings::open(&engine, &mut lowerings);
            let earlier = readings.earlier.remove(&[0; 32]).unwrap_or_default();
            readings.kept.insert([0; 32], looked(earlier));
            readings.succeeded();
            readings.kept[&[0; 32]]
                .iter()
                .map(|scanned| scanned.stamp[0])
                .collect::<Vec<_>>()
        };
        let using = |stamp: u8| {
            move |mut kept: Vec<Scanned>| {
                for scanned in &mut kept {
                    scanned.used = scanned.stamp[0] == stamp;
                }
                kept
            }
        };
        assert_eq!(reveal(&|_| vec![reading(1, true)]), [1]);
        assert_eq!(
            reveal(&|mut kept| {
                kept.push(reading(2, true));
                kept
            }),
            [1, 2],
            "the first round's reading stays while the round after it reads another"
        );
        assert_eq!(
            reveal(&using(2)),
            [2],
            "a reading two reveals left unused is gone"
        );
    }

    /// A key's file of readings holds the digest of the declarations
    /// each reached, never their list, and reads back each reading alike;
    /// the list is in a file of its own at its digest, which a miss reads
    /// to name the declaration that differs (#2698).
    #[test]
    fn a_keys_readings_on_disk_hold_their_lookups_by_digest() {
        let directory =
            std::env::temp_dir().join(format!("rawr-kept-lookups-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let mut disk = super::Disk::new(directory.clone(), "a build");
        let shared = Lookups::new(
            [
                Lookup::new([1; 32], "app::Tone"),
                Lookup::new([2; 32], "app::tint"),
            ]
            .into(),
        );
        let keeping = Keeping(vec![
            ([7; 32], scanned(&shared)),
            ([8; 32], scanned(&shared)),
        ]);
        disk.keep_lookups(&shared);
        disk.settle();
        let bytes = rmp_serde::to_vec(&keeping).unwrap();
        assert!(
            !bytes.windows(9).any(|window| window == b"app::Tone"),
            "the file names no declaration"
        );
        let read = rmp_serde::from_slice::<Stored>(&bytes).unwrap();
        assert_eq!(read.len(), 2);
        assert!(read
            .iter()
            .all(|(_, scanned)| scanned.reached.same(&shared)));
        assert!(
            read[0].1.reached.list().is_none(),
            "a file holds the digest alone"
        );
        let now = Lookups::new([Lookup::new([2; 32], "app::tint")].into());
        assert_eq!(
            disk.listed(&read[0].1.reached).changed(&now).as_deref(),
            Some("the declaration app::Tone it reads"),
            "a miss names the declaration from the list's own file"
        );
        assert_eq!(
            read[0].1.reached.changed(&now).as_deref(),
            Some("the declarations its names reach"),
            "with no list, a miss names the declarations together"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A reading's declarations are within those a later round reaches
    /// when it reaches each as it was, beside new ones a piece added; a
    /// changed or a missing one, or a list a file held, is not (#2698).
    #[test]
    fn a_reading_is_within_a_later_round_that_adds_declarations() {
        let lookups = |digests: &[u8]| {
            Lookups::new(
                digests
                    .iter()
                    .map(|digest| Lookup::new([*digest; 32], "app::item"))
                    .collect(),
            )
        };
        let read = lookups(&[2, 4]);
        assert!(read.within(&lookups(&[1, 2, 3, 4, 5])));
        assert!(
            !read.within(&lookups(&[1, 2, 3])),
            "a declaration it read is gone"
        );
        assert!(
            !read.within(&lookups(&[2, 6])),
            "a declaration it read changed"
        );
        let stored = rmp_serde::from_slice::<Stored>(
            &rmp_serde::to_vec(&Keeping(vec![([7; 32], scanned(&read))])).unwrap(),
        )
        .unwrap();
        assert!(!stored[0].1.reached.within(&lookups(&[2, 3, 4])));
    }
    use crate::entry::{Hidden, Lowered};
    use crate::op::{ExecutableOp, WitnessedOp};
    use rawr_runtime::host::{self, facade, structural};
    use std::collections::BTreeSet;

    /// A kept part whose one op is a witnessed op over a template that
    /// calls `adapter`.
    fn witnessed(adapter: &structural::Definition) -> Kept {
        let proof = structural::Proof::transform(
            adapter.clone(),
            Box::default(),
            host::runtime::type_ref::Type::unit(),
            None,
            rawr_runtime::Span::NONE,
        )
        .expect("an adapter of no operands takes none");
        let op = ExecutableOp::Witnessed(Box::new(WitnessedOp::new(
            ExecutableOp::Imported { proof },
            1,
        )));
        let lowered = [Lowered {
            source: String::new(),
            locations: Vec::new(),
            ops: vec![op],
            patterns: Vec::new(),
            closures: Vec::new(),
            declared: Vec::new(),
            hidden: Hidden::default(),
            instances: crate::instance::Uses::default(),
        }];
        Kept {
            key: [0; 32],
            parts: super::Parts::new(),
            adapters: adapters(&lowered),
            applications: applications(&lowered),
            lowered: lowered.into(),
            uses: Box::default(),
            dependencies: BTreeSet::new(),
            outside: Outside::new(Vec::new(), Vec::new()),
            looked: Box::default(),
            origins: super::Origins::default(),
            reached: crate::interface::Lookups::default(),
            lines: None,
            parsed: None,
        }
    }

    /// A kept body on lines 4 to 6 whose lowering locates its one step at
    /// `step`, having read `reads`.
    fn placed(step: rawr_runtime::Span, reads: Vec<super::Read>) -> Kept {
        let lowered = [Lowered {
            source: String::new(),
            locations: vec![crate::location::Output {
                generated: 0..1,
                original: step,
                nesting: 0,
                written: false,
            }],
            ops: Vec::new(),
            patterns: Vec::new(),
            closures: Vec::new(),
            declared: Vec::new(),
            hidden: Hidden::default(),
            instances: crate::instance::Uses::default(),
        }];
        Kept {
            key: [0; 32],
            parts: super::Parts::new(),
            adapters: Box::default(),
            applications: Box::default(),
            lowered: lowered.into(),
            uses: Box::default(),
            dependencies: BTreeSet::new(),
            outside: Outside::new(Vec::new(), reads),
            looked: Box::default(),
            origins: super::Origins::default(),
            reached: crate::interface::Lookups::default(),
            lines: Some((4, 6)),
            parsed: None,
        }
    }

    /// A body a save moves by whole lines is read where it now is, each
    /// place of it moved as far; one whose code holds a place outside it,
    /// or writes where its text is, stays where it was and is lowered
    /// again (D1167.2, #2698).
    #[test]
    fn a_kept_body_moves_with_its_lines_unless_its_code_holds_a_place_outside_them() {
        use rawr_runtime::{Position, Span};
        let engine = rawr_runtime::Engine::new();
        let at = |line| Span::new(Position::new(line, 5), Position::new(line, 14));
        let moved = placed(at(5), Vec::new())
            .moved((engine.host_registry(), None), (6, 8))
            .unwrap_or_else(|why| panic!("the body moves: {why}"));
        assert_eq!(moved.lowered[0].locations[0].original, at(7));
        assert_eq!(moved.lines, Some((6, 8)));
        assert!(placed(at(2), Vec::new())
            .moved((engine.host_registry(), None), (6, 8))
            .is_err());
        assert!(placed(at(5), vec![super::Read::Place])
            .moved((engine.host_registry(), None), (6, 8))
            .is_err());
    }

    /// A body a compile reuses and one it lowers afresh share one list of
    /// the declarations their source's names reach, the interface's, never
    /// a copy each; and a later compile whose names reach a declaration
    /// otherwise names it in the miss (D1167.1, #2698).
    #[test]
    fn a_reused_body_and_a_fresh_one_share_their_lookups_and_a_miss_names_the_declaration() {
        let engine = rawr_runtime::Engine::new();
        let resolve = |text: &str| {
            let program =
                rawr_resolve::resolve(engine.parse_unit(text).unwrap(), engine.host_registry())
                    .unwrap();
            let runtime =
                rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
            let models = super::Models::new(
                &program,
                &Default::default(),
                runtime,
                engine.host_registry().share(),
                &engine,
            );
            (program, models)
        };
        let text = |level: &str| {
            format!(
                "struct Tone {{ level: {level} }}\n\
                 fn f(tone: Tone) {{ let _ = tone.level; }}\n\
                 fn g(tone: Tone) {{ let _ = tone.level; }}\n\
                 fn main() {{}}\n"
            )
        };
        let mut lowerings = super::Lowerings::new();
        // The lookups `f`'s and `g`'s bodies read in one compile: each
        // reused when the lowerings keep it under its key, and lowered
        // afresh when it is `fresh`, whose text is another.
        let mut compile = |(program, models): &(rawr_resolve::Program, super::Models),
                           fresh: &str| {
            let source = program.source().entry();
            let mut session = super::Session::open(
                &engine,
                &mut lowerings,
                program,
                models,
                None,
                rawr_runtime::OptimizationLevel::default(),
            );
            let part = session.key(super::Part::Bodies, source, program, &[]);
            let mut reached = Vec::new();
            for name in ["f", "g"] {
                let (shell, definition) = program
                    .items()
                    .iter()
                    .find_map(|shell| match (&shell.key, &shell.kind) {
                        (Some(key), rawr_resolve::item::Kind::Function(definition))
                            if key.name() == name =>
                        {
                            Some((shell, definition))
                        }
                        _ => None,
                    })
                    .unwrap();
                let body = crate::entry::Body::Function(shell, definition);
                let text = if name == fresh { "again" } else { "kept" };
                let key = session
                    .body_key(part, &[0; 32], body, text, None)
                    .expect("a session that keeps lowerings keys each body");
                let reused = session
                    .reuse_body(&key, models)
                    .map(|kept| kept.reached.clone());
                let was_reused = reused.is_some();
                let list = reused.unwrap_or_else(|| {
                    let digest = key.digest;
                    let lowered = placed(rawr_runtime::Span::NONE, Vec::new()).lowered[0].clone();
                    session.keep_body(
                        Some(key),
                        &lowered,
                        &[],
                        &BTreeSet::new(),
                        Outside::new(Vec::new(), Vec::new()),
                    );
                    session.bodies[&digest].1.reached.clone()
                });
                reached.push((was_reused, list));
            }
            session.succeeded();
            reached
        };
        let first = resolve(&text("i32"));
        let made = compile(&first, "");
        assert!(format!("{:?}", made[0].1).contains("Tone"), "{made:#?}");
        let again = compile(&first, "g");
        assert_eq!(
            (again[0].0, again[1].0),
            (true, false),
            "f is reused, g lowered"
        );
        assert!(
            std::sync::Arc::ptr_eq(
                again[0].1.list().expect("a list in memory"),
                again[1].1.list().expect("a list in memory")
            ),
            "the reused body and the fresh one share one list"
        );
        let wider = resolve(&text("i64"));
        let mut session = super::Session::open(
            &engine,
            &mut lowerings,
            &wider.0,
            &wider.1,
            None,
            rawr_runtime::OptimizationLevel::default(),
        );
        let miss = session
            .changed(super::Site::Source(wider.0.source().entry()), &again[0].1)
            .expect("a declaration it reads changed");
        assert!(miss.contains("Tone"), "{miss}");
        session.succeeded();
    }

    #[test]
    fn a_kept_witnessed_op_is_reused_only_while_the_runner_admits_its_template_s_adapter() {
        let definition = facade::Builder::new("structure", facade::Abi::new(1).unwrap())
            .unwrap()
            .finish()
            .unwrap();
        let owner = facade::Dependency::new(
            &host::path::Path::parse("structure").unwrap(),
            definition.fingerprint().clone(),
        );
        let mut engine = rawr_runtime::Engine::new();
        engine.register_host_facade(definition).unwrap();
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
        let kept = witnessed(&adapter);
        assert!(
            !kept.admitted(engine.host_registry()),
            "a runner that lacks the adapter lowers the part again"
        );
        engine
            .host_registry_mut()
            .admit_structural(adapter, &mut host::TestImportAllocation::default())
            .unwrap();
        assert!(kept.admitted(engine.host_registry()));
    }

    /// A demand read is kept by its template and its fixed types (D1166.3):
    /// a later reveal of the same program reuses it, and one whose
    /// template's source changed reads it again.
    #[test]
    fn a_kept_demand_read_is_reused_until_its_templates_source_changes() {
        let engine = rawr_runtime::Engine::new();
        let mut lowerings = super::Lowerings::new();
        // What a reveal of `text` finds of `f` at no fixed types, given a
        // fresh read finds `fresh`.
        let mut reveal = |text: &str, fresh: &str| {
            let program =
                rawr_resolve::resolve(engine.parse_unit(text).unwrap(), engine.host_registry())
                    .unwrap();
            let runtime =
                rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
            let models = super::Models::new(
                &program,
                &Default::default(),
                runtime,
                engine.host_registry().share(),
                &engine,
            );
            let key = program
                .items()
                .iter()
                .find_map(|shell| shell.key.clone().filter(|key| key.name() == "f"))
                .unwrap();
            let node =
                crate::demand::Node::new((&Default::default(), &models), &key, &[], &[], [0; 32]);
            let mut readings = super::Readings::open(&engine, &mut lowerings);
            readings.begin(&program, &models);
            let reading = super::Reading {
                program: &program,
                source: program.source().entry(),
                key: &key,
                body: None,
                purpose: super::Purpose::Demand(&node),
            };
            let found = readings
                .read(
                    reading,
                    &models,
                    &mut host::TestImportAllocation::default(),
                    |_, _| {
                        Ok(super::Found {
                            templates: BTreeSet::from([key.renamed(fresh.into())]),
                            ..super::Found::default()
                        })
                    },
                )
                .unwrap();
            readings.succeeded();
            found
                .templates
                .into_iter()
                .map(|key| key.name().to_string())
                .collect::<Vec<_>>()
        };
        let text = "fn f() {}\nfn main() {}\n";
        assert_eq!(reveal(text, "first"), ["first"]);
        assert_eq!(reveal(text, "second"), ["first"], "nothing it read changed");
        let edited = "fn f() { let _ = 1; }\nfn main() {}\n";
        assert_eq!(
            reveal(edited, "third"),
            ["third"],
            "its source's text changed"
        );
    }

    /// A template's selection is kept by the template and valid by what
    /// its reading reads (#2698): a later reveal of the same program
    /// reuses what it selected, which is what a fresh selection gives, and
    /// one whose template's source changed selects again.
    #[test]
    fn a_kept_template_selection_is_reused_until_its_templates_source_changes() {
        let engine = rawr_runtime::Engine::new();
        let mut lowerings = super::Lowerings::new();
        // The trait a reveal of `text` finds `f` selects, given a fresh
        // selection finds `fresh`.
        let mut reveal = |text: &str, fresh: &str| {
            let program =
                rawr_resolve::resolve(engine.parse_unit(text).unwrap(), engine.host_registry())
                    .unwrap();
            let runtime =
                rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
            let models = super::Models::new(
                &program,
                &Default::default(),
                runtime,
                engine.host_registry().share(),
                &engine,
            );
            let key = program
                .items()
                .iter()
                .find_map(|shell| shell.key.clone().filter(|key| key.name() == "f"))
                .unwrap();
            let mut readings = super::Readings::open(&engine, &mut lowerings);
            readings.begin(&program, &models);
            let reading = super::Reading {
                program: &program,
                source: program.source().entry(),
                key: &key,
                body: None,
                purpose: super::Purpose::Selection,
            };
            let found = readings
                .read(
                    reading,
                    &models,
                    &mut host::TestImportAllocation::default(),
                    |_, _| {
                        Ok(super::Found {
                            selections: Some(Box::new([(
                                rawr_runtime::Position::new(1, 1),
                                fresh.into(),
                            )])),
                            ..super::Found::default()
                        })
                    },
                )
                .unwrap();
            found
                .selections
                .unwrap_or_default()
                .iter()
                .map(|(_, selected)| selected.to_string())
                .collect::<Vec<_>>()
        };
        let text = "fn f<T: Clone>(value: T) -> T { value.clone() }\nfn main() {}\n";
        assert_eq!(reveal(text, "first"), ["first"]);
        assert_eq!(reveal(text, "second"), ["first"], "nothing it read changed");
        let edited = "fn f<T: Clone>(value: T) -> T { let _ = 1; value.clone() }\nfn main() {}\n";
        assert_eq!(
            reveal(edited, "third"),
            ["third"],
            "its source's text changed"
        );
    }

    /// A reading is keyed by its body's own text at places counted from
    /// its first line, and by its source's text outside its bodies
    /// (D1167.2, #2698): an edit inside another item's body keeps it, read
    /// where a body that grew by a line moved it, and an edit to its own
    /// body reads it again.
    #[test]
    fn an_edit_to_one_item_keeps_the_other_items_readings_where_they_now_are() {
        use rawr_runtime::Position;
        let engine = rawr_runtime::Engine::new();
        let mut lowerings = super::Lowerings::new();
        // What a reveal of `text` selects in `g`, and where, given a fresh
        // selection finds `fresh` at the line `g`'s body is on.
        let mut reveal = |text: &str, fresh: &str| {
            let program =
                rawr_resolve::resolve(engine.parse_unit(text).unwrap(), engine.host_registry())
                    .unwrap();
            let runtime =
                rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
            let models = super::Models::new(
                &program,
                &Default::default(),
                runtime,
                engine.host_registry().share(),
                &engine,
            );
            let (shell, definition) = program
                .items()
                .iter()
                .find_map(|shell| match (&shell.key, &shell.kind) {
                    (Some(key), rawr_resolve::item::Kind::Function(definition))
                        if key.name() == "g" =>
                    {
                        Some((shell, definition))
                    }
                    _ => None,
                })
                .unwrap();
            let line = definition.body.span.start().line().unwrap();
            let line = u32::try_from(line).unwrap();
            let mut readings = super::Readings::open(&engine, &mut lowerings);
            readings.begin(&program, &models);
            let reading = super::Reading {
                program: &program,
                source: program.source().entry(),
                key: shell.key.as_ref().unwrap(),
                body: Some(crate::entry::Body::Function(shell, definition)),
                purpose: super::Purpose::Selection,
            };
            let found = readings
                .read(
                    reading,
                    &models,
                    &mut host::TestImportAllocation::default(),
                    |_, _| {
                        Ok(super::Found {
                            selections: Some(Box::new([(Position::new(line, 40), fresh.into())])),
                            ..super::Found::default()
                        })
                    },
                )
                .unwrap();
            readings.succeeded();
            found
                .selections
                .unwrap_or_default()
                .iter()
                .map(|(at, selected)| (at.line().unwrap_or_default(), selected.to_string()))
                .collect::<Vec<_>>()
        };
        let g = "fn g<T: Clone>(value: T) -> T {\n    value.clone()\n}\nfn main() {}\n";
        let text = format!("fn f() {{}}\n{g}");
        assert_eq!(reveal(&text, "first"), [(2, "first".to_owned())]);
        let grown = format!("fn f() {{\n    let _ = 1;\n}}\n{g}");
        assert_eq!(
            reveal(&grown, "second"),
            [(4, "first".to_owned())],
            "an edit inside another body keeps it, where it now is"
        );
        let edited = grown.replace("value.clone()", "let _ = 1;\n    value.clone()");
        assert_eq!(
            reveal(&edited, "third"),
            [(4, "third".to_owned())],
            "its own body changed"
        );
    }

    #[test]
    fn a_reused_check_keeps_the_expansion_sources_its_lowering_read() {
        let project =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
                .join(format!("rawr-kept-reuse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&project);
        let directory = rawr_import_vocabulary::expand::directory(&project);
        std::fs::create_dir_all(&directory).unwrap();
        let read = directory.join("call-a.rs");
        let unread = directory.join("call-b.rs");
        let text = "// call a1 {}\n((3) * 2)\n";
        for path in [&read, &unread] {
            std::fs::write(path, text).unwrap();
        }
        let engine = rawr_runtime::Engine::new();
        let program =
            rawr_resolve::resolve(engine.parse_unit("").unwrap(), engine.host_registry()).unwrap();
        let runtime =
            rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
        let models = super::Models::new(
            &program,
            &Default::default(),
            runtime,
            engine.host_registry().share(),
            &engine,
        );
        let mut lowerings = super::Lowerings::new();
        let source = program.source().entry();
        // An earlier check lowered the source, reading `read`; this one
        // reuses what it found and lowers nothing.
        let mut checks = super::Checks::open(&engine, &mut lowerings, &program, &models).unwrap();
        let key = checks.key(source, &program, std::iter::empty());
        checks.earlier.insert(
            checks.identities.identity(source).into(),
            super::Checked {
                key,
                parts: super::Parts::new(),
                uses: Box::default(),
                dependencies: BTreeSet::new(),
                outside: Outside::new(Vec::new(), vec![super::Read::expansion(read.clone(), text)]),
                looked: Box::default(),
                origins: super::Origins::default(),
                reached: crate::interface::Lookups::default(),
            },
        );
        assert!(checks.reuse((&program, source), key, &models).is_some());
        drop(checks);
        rawr_import_vocabulary::expand::kept::prune(&project, lowerings.named()).unwrap();
        assert!(read.is_file(), "the reused lowering's source stays");
        assert!(!unread.exists());
        let _ = std::fs::remove_dir_all(&project);
    }

    /// A runner keeps a source's readings, demand reads, template
    /// selections and bodies' lowerings on disk, and another runner, of
    /// fresh process state, reuses each the first time a compile reaches
    /// the source, though its first compile reached none of them, as a
    /// growth round's crate module is reached (#2698): what it reuses is
    /// what the first runner's fresh read and lowering of the same program
    /// made.
    #[test]
    fn a_later_runner_reuses_what_an_earlier_one_kept_of_a_source_its_first_compile_left() {
        let directory =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
                .join(format!("rawr-kept-runners-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let engine = rawr_runtime::Engine::new();
        let text = "fn f<T: Clone>(value: T) -> T {\n    value.clone()\n}\nfn main() {}\n";
        let program =
            rawr_resolve::resolve(engine.parse_unit(text).unwrap(), engine.host_registry())
                .unwrap();
        let runtime =
            rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
        let models = super::Models::new(
            &program,
            &Default::default(),
            runtime,
            engine.host_registry().share(),
            &engine,
        );
        let item = |name: &str| {
            program
                .items()
                .iter()
                .find_map(|shell| match (&shell.key, &shell.kind) {
                    (Some(key), rawr_resolve::item::Kind::Function(definition))
                        if key.name() == name =>
                    {
                        Some((shell, definition))
                    }
                    _ => None,
                })
                .unwrap()
        };
        let (shell, definition) = item("f");
        let key = shell.key.as_ref().unwrap();
        let body = crate::entry::Body::Function(shell, definition);
        let node = crate::demand::Node::new((&Default::default(), &models), key, &[], &[], [0; 32]);
        let source = program.source().entry();
        let runner = || {
            let mut lowerings = super::Lowerings::new();
            lowerings.store(super::Disk::new(directory.clone(), "a build"));
            lowerings
        };
        // What one reveal of `f`, `fresh` where it reads afresh, finds: its
        // reading's templates, its demand read's and its selection.
        let reveal = |lowerings: &mut super::Lowerings, fresh: &str| {
            let mut readings = super::Readings::open(&engine, lowerings);
            readings.begin(&program, &models);
            let mut found = Vec::new();
            for purpose in [
                super::Purpose::Calls,
                super::Purpose::Demand(&node),
                super::Purpose::Selection,
            ] {
                let reading = super::Reading {
                    program: &program,
                    source,
                    key,
                    body: match purpose {
                        super::Purpose::Demand(_) => None,
                        _ => Some(body),
                    },
                    purpose,
                };
                let read = readings
                    .read(
                        reading,
                        &models,
                        &mut host::TestImportAllocation::default(),
                        |_, _| {
                            Ok(super::Found {
                                templates: BTreeSet::from([key.renamed(fresh.into())]),
                                ..super::Found::default()
                            })
                        },
                    )
                    .unwrap();
                found.extend(read.templates.iter().map(|key| key.name().to_string()));
            }
            readings.succeeded();
            found
        };
        // A reveal that reads `main` alone, as a runner's first compile
        // reads none of a crate module a later round makes.
        let first_compile = |lowerings: &mut super::Lowerings| {
            let (main, definition) = item("main");
            let mut readings = super::Readings::open(&engine, lowerings);
            readings.begin(&program, &models);
            let reading = super::Reading {
                program: &program,
                source,
                key: main.key.as_ref().unwrap(),
                body: Some(crate::entry::Body::Function(main, definition)),
                purpose: super::Purpose::Calls,
            };
            readings
                .read(
                    reading,
                    &models,
                    &mut host::TestImportAllocation::default(),
                    |_, _| Ok(super::Found::default()),
                )
                .unwrap();
            readings.succeeded();
        };
        // What one lowering of `f`'s body finds, `fresh` where it lowers it
        // afresh.
        let lower = |lowerings: &mut super::Lowerings, fresh: &str| {
            let mut session = super::Session::open(
                &engine,
                lowerings,
                &program,
                &models,
                None,
                rawr_runtime::OptimizationLevel::default(),
            );
            let part = session.key(super::Part::Bodies, source, &program, &[body]);
            let body_key = session
                .body_key(part, &[0; 32], body, "value.clone()", None)
                .expect("a session that keeps lowerings keys each body");
            if let Some(kept) = session.reuse_body(&body_key, &models) {
                return kept.lowered[0].source.clone();
            }
            let mut lowered = placed(rawr_runtime::Span::NONE, Vec::new()).lowered[0].clone();
            lowered.source = fresh.to_owned();
            session.keep_body(
                Some(body_key),
                &lowered,
                &[],
                &BTreeSet::new(),
                Outside::new(Vec::new(), Vec::new()),
            );
            fresh.to_owned()
        };
        let settle = |lowerings: &mut super::Lowerings| {
            lowerings.disk.as_mut().unwrap().settle();
        };

        let mut earlier = runner();
        assert_eq!(reveal(&mut earlier, "first"), ["first"; 3]);
        assert_eq!(lower(&mut earlier, "first"), "first");
        settle(&mut earlier);
        drop(earlier);

        let mut later = runner();
        first_compile(&mut later);
        assert_eq!(lower(&mut later, "later").as_str(), "first");
        assert_eq!(
            reveal(&mut later, "later"),
            ["first"; 3],
            "the reading, the demand read and the selection are the earlier runner's"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A source's file of readings, demand reads and selections, and its
    /// file of bodies' lowerings, keep what each round of each runner kept
    /// of it (#2698): a later runner reuses what an earlier runner's first
    /// round made of a program though a later round, at another program,
    /// wrote the file since.
    #[test]
    fn a_later_runner_reuses_an_earlier_rounds_results_after_a_later_round_wrote_the_file() {
        let directory =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
                .join(format!("rawr-kept-rounds-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let engine = rawr_runtime::Engine::new();
        let runner = || {
            let mut lowerings = super::Lowerings::new();
            lowerings.store(super::Disk::new(directory.clone(), "a build"));
            lowerings
        };
        // What one compile of `text` finds of `f`, `fresh` where it reads
        // or lowers afresh: its reading's, demand read's and selection's
        // templates, then its body's lowering.
        let compile = |lowerings: &mut super::Lowerings, text: &str, fresh: &str| {
            let program =
                rawr_resolve::resolve(engine.parse_unit(text).unwrap(), engine.host_registry())
                    .unwrap();
            let runtime =
                rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
            let models = super::Models::new(
                &program,
                &Default::default(),
                runtime,
                engine.host_registry().share(),
                &engine,
            );
            let (shell, definition) = program
                .items()
                .iter()
                .find_map(|shell| match (&shell.key, &shell.kind) {
                    (Some(key), rawr_resolve::item::Kind::Function(definition))
                        if key.name() == "f" =>
                    {
                        Some((shell, definition))
                    }
                    _ => None,
                })
                .unwrap();
            let key = shell.key.as_ref().unwrap();
            let body = crate::entry::Body::Function(shell, definition);
            let node =
                crate::demand::Node::new((&Default::default(), &models), key, &[], &[], [0; 32]);
            let source = program.source().entry();
            let mut found = Vec::new();
            let mut readings = super::Readings::open(&engine, lowerings);
            readings.begin(&program, &models);
            for purpose in [
                super::Purpose::Calls,
                super::Purpose::Demand(&node),
                super::Purpose::Selection,
            ] {
                let reading = super::Reading {
                    program: &program,
                    source,
                    key,
                    body: match purpose {
                        super::Purpose::Demand(_) => None,
                        _ => Some(body),
                    },
                    purpose,
                };
                let read = readings
                    .read(
                        reading,
                        &models,
                        &mut host::TestImportAllocation::default(),
                        |_, _| {
                            Ok(super::Found {
                                templates: BTreeSet::from([key.renamed(fresh.into())]),
                                ..super::Found::default()
                            })
                        },
                    )
                    .unwrap();
                found.extend(read.templates.iter().map(|key| key.name().to_string()));
            }
            readings.succeeded();
            drop(readings);
            let mut session = super::Session::open(
                &engine,
                lowerings,
                &program,
                &models,
                None,
                rawr_runtime::OptimizationLevel::default(),
            );
            let part = session.key(super::Part::Bodies, source, &program, &[body]);
            let body_key = session
                .body_key(part, &[0; 32], body, "value.clone()", None)
                .expect("a session that keeps lowerings keys each body");
            let lowered = match session.reuse_body(&body_key, &models) {
                Some(kept) => kept.lowered[0].source.clone(),
                None => {
                    let mut lowered =
                        placed(rawr_runtime::Span::NONE, Vec::new()).lowered[0].clone();
                    lowered.source = fresh.to_owned();
                    session.keep_body(
                        Some(body_key),
                        &lowered,
                        &[],
                        &BTreeSet::new(),
                        Outside::new(Vec::new(), Vec::new()),
                    );
                    fresh.to_owned()
                }
            };
            drop(session);
            found.push(lowered);
            found
        };
        let first = "fn f<T: Clone>(value: T) -> T {\n    value.clone()\n}\nfn main() {}\n";
        let grown = "fn f<T: Clone>(value: T) -> T {\n    value.clone()\n}\nfn main() {}\n\
            struct Grown;\n";

        let mut earlier = runner();
        assert_eq!(compile(&mut earlier, first, "first"), ["first"; 4]);
        assert_eq!(
            compile(&mut earlier, grown, "second"),
            ["second"; 4],
            "the grown program's text outside f's body is another"
        );
        earlier.disk.as_mut().unwrap().settle();
        drop(earlier);

        let mut later = runner();
        assert_eq!(
            compile(&mut later, first, "later"),
            ["first"; 4],
            "the first round's results stay in the file the second round wrote"
        );
        assert_eq!(compile(&mut later, grown, "later"), ["second"; 4]);
        assert_eq!(
            compile(&mut later, first, "again"),
            ["first"; 4],
            "a key the reveal before dropped from memory is read from its file again"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// Each key's readings are a file of their own, which a later runner
    /// reads the first time it looks the key up (#2698): a file that
    /// doesn't decode loses its own key's readings alone, and the readings
    /// of the source's other bodies are the earlier runner's.
    #[test]
    fn a_key_s_file_that_does_not_decode_loses_that_key_s_readings_alone() {
        let directory =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
                .join(format!("rawr-kept-keyed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let engine = rawr_runtime::Engine::new();
        let text = "fn f<T: Clone>(value: T) -> T {\n    value.clone()\n}\n\
            fn g<T: Clone>(value: T) -> T {\n    value\n}\nfn main() {}\n";
        let program =
            rawr_resolve::resolve(engine.parse_unit(text).unwrap(), engine.host_registry())
                .unwrap();
        let runtime =
            rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
        let models = super::Models::new(
            &program,
            &Default::default(),
            runtime,
            engine.host_registry().share(),
            &engine,
        );
        let runner = || {
            let mut lowerings = super::Lowerings::new();
            lowerings.store(super::Disk::new(directory.clone(), "a build"));
            lowerings
        };
        // What one reveal of `f` and `g` finds of each, `fresh` and its
        // name where it reads afresh.
        let reveal = |lowerings: &mut super::Lowerings, fresh: &str| {
            let mut readings = super::Readings::open(&engine, lowerings);
            readings.begin(&program, &models);
            let mut found = Vec::new();
            for shell in program.items().iter() {
                let (Some(key), rawr_resolve::item::Kind::Function(definition)) =
                    (&shell.key, &shell.kind)
                else {
                    continue;
                };
                if key.name() == "main" {
                    continue;
                }
                let reading = super::Reading {
                    program: &program,
                    source: shell.source,
                    key,
                    body: Some(crate::entry::Body::Function(shell, definition)),
                    purpose: super::Purpose::Calls,
                };
                let named = format!("{fresh} {}", key.name());
                let read = readings
                    .read(
                        reading,
                        &models,
                        &mut host::TestImportAllocation::default(),
                        |_, _| {
                            Ok(super::Found {
                                templates: BTreeSet::from([key.renamed(named.as_str().into())]),
                                ..super::Found::default()
                            })
                        },
                    )
                    .unwrap();
                found.extend(read.templates.iter().map(|key| key.name().to_string()));
            }
            readings.succeeded();
            found
        };

        let mut earlier = runner();
        assert_eq!(reveal(&mut earlier, "first"), ["first f", "first g"]);
        earlier.disk.as_mut().unwrap().settle();
        drop(earlier);
        let keyed = directory.join("keyed");
        let files = std::fs::read_dir(&keyed)
            .unwrap()
            .map(|file| file.unwrap().path())
            .collect::<Vec<_>>();
        assert_eq!(files.len(), 2, "one file per key: {files:?}");
        let f = files
            .iter()
            .find(|file| {
                let bytes = std::fs::read(file).unwrap();
                bytes.windows(7).any(|window| window == b"first f")
            })
            .expect("f's reading is in its key's file");
        std::fs::write(f, b"not a file of readings").unwrap();

        let mut later = runner();
        assert_eq!(
            reveal(&mut later, "later"),
            ["later f", "first g"],
            "g's reading is the earlier runner's"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A lookup of a trait impl's functions while a kept result is made is
    /// a read of the result (`Read::TraitFunctions`, #2698): it reads the
    /// same while the impl's functions of that name are as they were, and
    /// otherwise once the impl overrides the trait's provided function,
    /// which an operator, a loop or native code would call without its
    /// name. A lookup of another name reads the same across it.
    #[test]
    fn a_lookup_of_a_trait_impls_functions_is_a_read_of_the_result_that_made_it() {
        let engine = rawr_runtime::Engine::new();
        let models = |text: &str| {
            let program =
                rawr_resolve::resolve(engine.parse_unit(text).unwrap(), engine.host_registry())
                    .unwrap();
            let runtime =
                rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
            let owner = program.types()[0].id();
            let models = super::Models::new(
                &program,
                &Default::default(),
                runtime,
                engine.host_registry().share(),
                &engine,
            );
            (models, owner)
        };
        let shape = "struct S;\ntrait Shape {\n    fn area(&self) -> i64;\n    \
            fn double(&self) -> i64 { self.area() * 2 }\n}\n";
        let main = "fn main() {}\n";
        let (before, owner) = models(&format!(
            "{shape}impl Shape for S {{\n    fn area(&self) -> i64 {{ 1 }}\n}}\n{main}"
        ));
        let (after, moved) = models(&format!(
            "{shape}impl Shape for S {{\n    fn area(&self) -> i64 {{ 1 }}\n    \
             fn double(&self) -> i64 {{ 4 }}\n}}\n{main}"
        ));
        assert_eq!(owner, moved, "a type's id is its key's");
        let asking = super::Asking::begin();
        assert!(before.trait_functions(owner, "double").is_some());
        assert!(before.trait_functions(owner, "area").is_some());
        let reads = asking.end();
        let read = |name: &str| {
            reads
                .iter()
                .find(|read| {
                    matches!(read, super::Read::TraitFunctions {
                        asked: super::TraitFunctions::Of { name: asked, .. },
                        ..
                    } if asked.as_str() == name)
                })
                .unwrap_or_else(|| panic!("the lookup of `{name}` is a read"))
        };
        assert!(read("double").holds(&before));
        assert!(
            !read("double").holds(&after),
            "the impl overrides the trait's provided `double`"
        );
        assert!(read("area").holds(&after), "`area` is as it was");
        assert!(
            super::Asking::begin().end().is_empty(),
            "a lookup outside a result being made is no read"
        );
    }

    /// A check keeps what it found of a source in rawr's home, where
    /// another compiler's check, in another process, reuses it (#2698).
    #[test]
    fn a_check_reuses_what_another_compilers_check_kept_in_rawrs_home() {
        let home =
            std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
                .join(format!("rawr-kept-checks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let engine = rawr_runtime::Engine::new();
        let program =
            rawr_resolve::resolve(engine.parse_unit("").unwrap(), engine.host_registry()).unwrap();
        let runtime =
            rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
        let models = super::Models::new(
            &program,
            &Default::default(),
            runtime,
            engine.host_registry().share(),
            &engine,
        );
        let source = program.source().entry();
        let mut first = super::Lowerings::new();
        first.store_checks(super::Disk::new(home.clone(), "a build"));
        let mut checks = super::Checks::open(&engine, &mut first, &program, &models).unwrap();
        let key = checks.key(source, &program, std::iter::empty());
        checks.keep(
            (&program, source),
            key,
            Vec::new(),
            BTreeSet::new(),
            Outside::new(Vec::new(), Vec::new()),
            None,
        );
        drop(checks);
        let mut second = super::Lowerings::new();
        second.store_checks(super::Disk::new(home.clone(), "a build"));
        let mut checks = super::Checks::open(&engine, &mut second, &program, &models).unwrap();
        assert!(checks.reuse((&program, source), key, &models).is_some());
        let _ = std::fs::remove_dir_all(&home);
    }
}
