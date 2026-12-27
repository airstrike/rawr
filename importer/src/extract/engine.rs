//! Extraction as a traversal over units of work that depend on the crate
//! alone (D609.3).
//!
//! The driver's extraction of a selected crate walks definitions, trait
//! obligations and implementations from the paths Rawr demands. Each step
//! of that walk, a unit, reads the compiler and produces emissions: more
//! work to schedule and the protocol values it found. A unit's emissions
//! are a function of the crate and the unit alone. Every decision that
//! depends on what else the walk reached is the engine's: which units run,
//! in which order, and how their values combine.
//!
//! So the driver answers units from the compiler and records them in the
//! crate's table, and the same engine replays any demand whose units the
//! table holds with no compiler at all. The two produce the same body,
//! because they are the same walk over the same answers. A crate's table
//! holds its whole walk, so any later demand of it replays (#281). iced's
//! whole walk is about 36,000 units, 8 s in a debug driver; only a crate
//! whose whole walk fails grows its table with each demand instead.

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

#[path = "engine/interned.rs"]
pub(crate) mod interned;
#[path = "engine/model.rs"]
pub(crate) mod model;

use model::{
    Binding, ExportTarget, Id, Implementation, ModuleBinding, Namespace, Reexport, RootModule,
    ScalarPredicateProof, Span,
};

/// The format of a recorded unit table. A table of another format is not
/// read; it is extracted again. A table of 7 could name implementations of
/// crates outside its key (#1097). A table of 8 records whether the
/// crate's whole walk failed; no walk is whole unless nothing is demanded
/// (#1665). A table of 9 names a crate's segment without its package's
/// version, so two locked versions of one crate were one. A table of 10
/// wrote each object of its answers in full wherever it occurred; one of
/// 11 writes each distinct object once (`interned`). A table of 11 named
/// a nested module without its crate, so a names-only walk's binding of
/// another crate's module named a crate the walk never registered. A table
/// of 12 lacks the segment and root module of each other crate a demanded
/// walk reached, which the walk now reaches from its own root (D1211.2).
pub(crate) const TABLE_SCHEMA: u32 = 13;

/// The compiler kind of a derive macro's public path, as serde's
/// `Serialize`: its export is unsupported with this kind, and the facade
/// lists it as a derive a program may name (`rawr_import_vocabulary::api::ledger::DERIVE_MACRO`).
pub(crate) const DERIVE_MACRO: &str = "derive-macro";

/// The deepest module nesting a walk follows: the walk recurses per module,
/// so this guards the stack against a malformed module graph, never a size.
const MAX_DEPTH: usize = 256;

/// A macro's `$crate`: the leading segment of a demanded path that names the
/// root of the crate the macro is defined in.
pub(crate) const CRATE_SEGMENT: &str = "__rawr_crate_";

/// A definition's def-path hash, unique across crates.
pub(crate) type Hash = [u8; 16];

/// A definition in one namespace: the order the walk takes work in.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) struct Key {
    #[serde(with = "hex16")]
    pub(crate) hash: Hash,
    pub(crate) namespace: Namespace,
}

/// How much of a definition the walk needs: its shape; its shape and its
/// trait impl headers, as a crate module's demand reads it (D1127.1); or
/// its shape with its impl tables and public surface.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Level {
    Shape,
    Headers,
    Selected,
}

/// One path a request demands, its crate's alias first, and the level
/// the walk reads what it names at.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Demanded {
    pub(crate) path: Vec<String>,
    pub(crate) level: Level,
}

/// A request for a definition at a level, with its owner as the compiler
/// gives it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Request {
    pub(crate) key: Key,
    pub(crate) owner: Box<RawValue>,
    pub(crate) level: Level,
}

/// A type that an alias passing its parameters on names: where its crate's
/// root is, for naming it under that crate's `$crate` segment.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct AliasTarget {
    pub(crate) target: Key,
    pub(crate) krate: String,
    pub(crate) selected: bool,
    pub(crate) sysroot: bool,
    #[serde(with = "hex16")]
    pub(crate) root: Hash,
    pub(crate) segment: String,
}

/// What one unit of work produced.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) enum Emission {
    Inventory {
        inventory: model::Inventory,
    },
    InherentInventory {
        inventory: model::Inherent,
    },
    /// Schedule a definition. A struct or enum with an alias that passes its
    /// parameters on asks for the alias's shape first, when the alias is not
    /// scheduled yet.
    Request {
        request: Request,
        alias: Option<Request>,
    },
    /// A trait obligation, selected when the walk is at a selected root.
    Obligation {
        key: String,
        class: Class,
    },
    /// An implementation, relevant to `owner`, with an associated member
    /// obligation.
    Implementation {
        #[serde(with = "hex16")]
        implementation: Hash,
        #[serde(with = "hex16")]
        owner: Hash,
        associated: Option<String>,
    },
    /// A definition's protocol value. A type alias says what type it passes
    /// its parameters on to.
    Definition {
        key: Key,
        id: Id,
        value: Box<RawValue>,
        alias: Option<AliasTarget>,
    },
    /// A crate the extraction reached.
    Register {
        sysroot: bool,
        crate_name: String,
        stable_crate_id: String,
        /// The segment a path through the crate's root is named by where no
        /// root re-exports it (`segment::crate_segment`).
        segment: String,
    },
    /// An implementation's fixed fields; a reservation implementation has
    /// none.
    Base {
        implementation: Option<Box<Implementation>>,
    },
    /// Definitions an implementation is relevant to.
    Relevance {
        ids: Vec<Id>,
    },
    /// An implementation's selected associated definitions.
    Associated {
        ids: Vec<Id>,
    },
    /// A blanket implementation applied to one concrete type.
    Application {
        implementation: Box<Implementation>,
    },
    /// A scalar predicate's outcome.
    Scalar {
        key: String,
        proof: ScalarPredicateProof,
    },
    /// The names a struct or enum's inherent impls give.
    Inherent {
        names: Vec<String>,
    },
}

/// What a trait obligation's self type is, which decides whether being
/// selected matters to it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Class {
    /// A concrete type: its candidates, selected or not.
    Concrete,
    /// A generic parameter: its relations and scalar proofs, when selected;
    /// nothing otherwise.
    Parameter,
    /// A bound variable, placeholder, inference variable or alias: nothing.
    Inert,
}

/// One unit of work: everything it emits depends on the crate and the unit.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) enum Unit {
    /// All trait implementations owned by this crate, with full members.
    Inventory(#[serde(with = "hex16")] Hash),
    InventoryShape(Key),
    /// A definition's shape.
    Shape(Key),
    /// A selected definition's impl tables.
    Implementations(#[serde(with = "hex16")] Hash),
    /// A definition's trait impl headers and its inherent names, as the
    /// middle level reads them (D1127.1): no inherent member.
    Headers(#[serde(with = "hex16")] Hash),
    /// Every inherent item of a type named `name`, for a demanded
    /// `Type::name` at the middle level, which reads no other inherent
    /// member (D1127.2).
    InherentMember {
        #[serde(with = "hex16")]
        owner: Hash,
        name: String,
    },
    /// A selected definition's public surface.
    Surface(#[serde(with = "hex16")] Hash),
    /// A trait obligation's candidate implementations: those of a concrete
    /// self type, or a selected parameter's relations.
    Obligation {
        key: String,
    },
    /// An implementation's own fields and their requests.
    Base(#[serde(with = "hex16")] Hash),
    /// An implementation's relevance to a requesting definition.
    Owner {
        #[serde(with = "hex16")]
        implementation: Hash,
        #[serde(with = "hex16")]
        owner: Hash,
    },
    /// An implementation's associated members an obligation selects.
    Associated {
        #[serde(with = "hex16")]
        implementation: Hash,
        obligation: String,
    },
    /// A demanded `Type::member` that a trait provides, among the traits of
    /// the crates the walked crate reaches. That crate keys it
    /// (`session`), so another selected crate never changes it (#672).
    Member {
        #[serde(with = "hex16")]
        owner: Hash,
        name: String,
        session: String,
    },
    /// A demanded `Trait::member`, for the trait's impls on `&str` in the
    /// crates the walked crate reaches (`session`).
    TraitMember {
        #[serde(with = "hex16")]
        owner: Hash,
        name: String,
        session: String,
    },
}

/// One public child of a module, as both walks read it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Child {
    pub(crate) name: String,
    /// What a demanded path landing here selects, when the child is a
    /// definition with a namespace; an error the compiler raised for it.
    pub(crate) landing: Option<Result<Landing, String>>,
    /// What a public walk names here; `None` for a variant's constructor.
    pub(crate) export: Option<ChildExport>,
}

/// Each `$crate::a::b` path the rules of a `macro_rules!` definition,
/// `value` as the driver emits it, name, under the segment its `$crate`
/// reads as (`__rawr_crate_<name>_<id>`), as Rust resolves `$crate` to the
/// macro's own crate. None for any other definition.
fn macro_crate_paths(value: &str) -> Vec<Vec<String>> {
    #[derive(Deserialize)]
    struct Defined {
        shape: Shape,
    }
    #[derive(Deserialize)]
    #[serde(tag = "kind", rename_all = "snake_case")]
    enum Shape {
        MacroRules {
            source: String,
            krate: String,
        },
        #[serde(other)]
        Other,
    }
    if !value.contains("macro_rules") {
        return Vec::new();
    }
    let Ok(Defined {
        shape: Shape::MacroRules { source, krate },
    }) = serde_json::from_str::<Defined>(value)
    else {
        return Vec::new();
    };
    let mut paths = BTreeSet::new();
    for (at, _) in source.match_indices("$crate") {
        let mut rest = &source[at + "$crate".len()..];
        let mut path = vec![krate.clone()];
        while let Some(after) = rest.trim_start().strip_prefix("::") {
            let after = after.trim_start();
            let end = after
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(after.len());
            if end == 0 {
                break;
            }
            path.push(after[..end].to_owned());
            rest = &after[end..];
        }
        if path.len() > 1 {
            paths.insert(path);
        }
    }
    paths.into_iter().collect()
}

/// A demanded path's segment landing on a definition.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Landing {
    pub(crate) requests: Vec<(Request, Option<Request>)>,
    pub(crate) next: Next,
}

/// Where a demanded path goes after a segment.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) enum Next {
    Module(#[serde(with = "hex16")] Hash),
    Nominal(#[serde(with = "hex16")] Hash),
    Trait(#[serde(with = "hex16")] Hash),
    Other,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct ChildExport {
    pub(crate) binding: Binding,
    pub(crate) variant: Option<String>,
    pub(crate) span: Span,
    pub(crate) reexports: Vec<Reexport>,
    /// Re-export hops through crates other than the selected one.
    pub(crate) hops: Vec<Crate>,
    pub(crate) target: ChildTarget,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) enum ChildTarget {
    Definition {
        key: Key,
        id: Id,
        /// Raised when the child is walked: an anonymous associated item or
        /// an anonymous import without trait evidence.
        error: Option<String>,
        /// The request a public walk makes, at the level its binding gives.
        request: Box<Result<(Request, Option<Request>), String>>,
        /// A nested module, and whether it is another crate's root.
        module: Option<Nested>,
    },
    /// A definition with no namespace.
    Unnamespaced {
        error: String,
    },
    Primitive {
        compiler_kind: String,
    },
    /// A derive macro, as serde's `Serialize`: a path a program's
    /// `#[derive(..)]` names, with no item Rawr can call.
    Derive,
    Other {
        error: String,
    },
}

/// A nested module, and whether it is another crate's root.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Nested {
    #[serde(with = "hex16")]
    pub(crate) module: Hash,
    pub(crate) foreign: bool,
    /// The module's crate when it is another crate than the selected one.
    /// A names-only walk extracts nothing of it, so its binding of the
    /// module registers the crate it names.
    pub(crate) krate: Option<Box<Crate>>,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) struct Crate {
    pub(crate) sysroot: bool,
    pub(crate) crate_name: String,
    pub(crate) stable_crate_id: String,
    /// The segment a path through the crate's root is named by where no
    /// root re-exports it, its package's version among its parts
    /// (`segment::crate_segment`).
    pub(crate) segment: String,
}

/// A crate's root as a macro's `$crate` names it.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Segment {
    #[serde(with = "hex16")]
    pub(crate) root: Hash,
    pub(crate) krate: String,
}

/// Why a unit had no answer.
#[derive(Debug)]
pub(crate) enum Fault {
    /// The recorded table does not hold it; only the compiler can answer.
    Missing(String),
    Error(String),
}

impl From<String> for Fault {
    fn from(error: String) -> Self {
        Self::Error(error)
    }
}

/// Answers units: the compiler in the driver, a recorded table elsewhere.
pub(crate) trait Oracle {
    fn unit(&mut self, unit: &Unit) -> Result<Rc<[Emission]>, Fault>;
    fn module(&mut self, module: Hash) -> Result<Rc<[Child]>, Fault>;
    fn segment(&mut self, name: &str) -> Result<Option<Segment>, Fault>;
    fn index(&mut self) -> Result<Rc<[Box<RawValue>]>, Fault>;
}

/// What a walk of a selected crate starts from.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Seed<'a> {
    /// Every public path of the crate, as a request that demands nothing
    /// extracts each of its crates.
    Whole,
    /// The paths a request names below the crate, its alias first. A
    /// request that demands anything extracts each crate from its own
    /// paths alone: one it names nothing of gives its names and nothing
    /// else, and a type the paths' signatures reach comes with them.
    Paths(&'a [Demanded]),
}

impl<'a> Seed<'a> {
    /// The seed of a selected crate whose paths, of every path the request
    /// demands in `requested`, are `paths`.
    pub(crate) const fn of<T>(requested: &[T], paths: &'a [Demanded]) -> Self {
        if requested.is_empty() {
            Self::Whole
        } else {
            Self::Paths(paths)
        }
    }

    /// The paths this seed names: none for a whole walk.
    pub(crate) const fn paths(self) -> &'a [Demanded] {
        match self {
            Self::Whole => &[],
            Self::Paths(paths) => paths,
        }
    }
}

/// The selected crate a walk starts from.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(crate) struct Root {
    #[serde(with = "hex16")]
    pub(crate) module: Hash,
    pub(crate) krate: String,
}

/// Everything units answered for one crate, kept to be replayed.
#[derive(Default)]
pub(crate) struct Memo {
    /// Every public path of the crate was walked, as a request that
    /// demands nothing walks it. Otherwise the table holds what demand
    /// reached, and grows with each demand it lacks (#1665).
    pub(crate) whole: bool,
    pub(crate) units: BTreeMap<Unit, Answer<Emission>>,
    pub(crate) modules: BTreeMap<Hash, Answer<Child>>,
    pub(crate) segments: BTreeMap<String, Option<Segment>>,
    pub(crate) index: Option<Rc<[Box<RawValue>]>>,
}

/// One recorded answer: what a walk recorded, or a table's text for it,
/// read the first time a walk asks. A replay reads only the answers its
/// demand reaches, not the whole table: iced's is 89 MB (#420).
#[derive(Clone)]
pub(crate) struct Answer<T> {
    parsed: std::cell::OnceCell<Rc<[T]>>,
    text: Option<Recorded>,
}

/// An answer's text as its table wrote it, with the table's objects its
/// references name.
#[derive(Clone)]
struct Recorded {
    text: Box<RawValue>,
    objects: Rc<interned::Objects>,
}

impl<T> From<Rc<[T]>> for Answer<T> {
    fn from(parsed: Rc<[T]>) -> Self {
        Self {
            parsed: std::cell::OnceCell::from(parsed),
            text: None,
        }
    }
}

impl<T> Answer<T> {
    /// An answer a table wrote as `text`, naming `objects`.
    fn recorded(text: Box<RawValue>, objects: &Rc<interned::Objects>) -> Self {
        Self {
            parsed: std::cell::OnceCell::new(),
            text: Some(Recorded {
                text,
                objects: Rc::clone(objects),
            }),
        }
    }
}

impl<T: serde::de::DeserializeOwned> Answer<T> {
    /// The answer, read from the table's text once. Text that does not
    /// read is missing, so the compiler answers it again.
    pub(crate) fn get(&self) -> Result<Rc<[T]>, Fault> {
        if let Some(parsed) = self.parsed.get() {
            return Ok(Rc::clone(parsed));
        }
        let recorded = self
            .text
            .as_ref()
            .ok_or_else(|| Fault::Missing("an empty recorded answer".to_owned()))?;
        let text = recorded
            .objects
            .expand(recorded.text.get())
            .ok_or_else(|| {
                Fault::Missing("a recorded answer names an object its table lacks".to_owned())
            })?;
        let parsed = serde_json::from_str::<Vec<T>>(&text)
            .map_err(|error| Fault::Missing(format!("a recorded answer: {error}")))?;
        Ok(Rc::clone(self.parsed.get_or_init(|| Rc::from(parsed))))
    }
}

impl<T: Serialize> Answer<T> {
    /// The answer as `writer`'s table writes it.
    fn written(
        &self,
        writer: &mut interned::Writer,
    ) -> Result<Box<RawValue>, interned::Unrecordable> {
        let text = match (&self.text, self.parsed.get()) {
            (Some(recorded), _) => recorded
                .objects
                .expand(recorded.text.get())
                .ok_or(interned::Unrecordable)?,
            (None, Some(parsed)) => {
                serde_json::to_string(&**parsed).map_err(|_| interned::Unrecordable)?
            }
            (None, None) => "[]".to_owned(),
        };
        writer.intern(&text)
    }
}

/// One module's public children.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Module {
    #[serde(with = "hex16")]
    pub(crate) module: Hash,
    pub(crate) children: Box<RawValue>,
}

/// A memo as it is written to disk.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Table {
    pub(crate) schema: u32,
    /// The nightly artifact the recorded answers came from. This validates
    /// local reuse; it is not part of the machine-wide crate key.
    pub(crate) crate_hash: String,
    pub(crate) root: Root,
    pub(crate) whole: bool,
    /// Each distinct object of the answers below, once (`interned`).
    pub(crate) objects: Box<RawValue>,
    pub(crate) units: Vec<(Unit, Box<RawValue>)>,
    pub(crate) modules: Vec<Module>,
    pub(crate) segments: Vec<(String, Option<Segment>)>,
    pub(crate) index: Option<Vec<Box<RawValue>>>,
}

impl Memo {
    /// The memo `table` records; `None` when its objects do not read.
    pub(crate) fn from_table(table: Table) -> Option<Self> {
        let objects = Rc::new(interned::Objects::read(table.objects)?);
        Some(Self {
            whole: table.whole,
            units: table
                .units
                .into_iter()
                .map(|(unit, text)| (unit, Answer::recorded(text, &objects)))
                .collect(),
            modules: table
                .modules
                .into_iter()
                .map(|module| (module.module, Answer::recorded(module.children, &objects)))
                .collect(),
            segments: table.segments.into_iter().collect(),
            index: table.index.map(Rc::from),
        })
    }

    /// The table that records this memo, each distinct object of its
    /// answers written once.
    pub(crate) fn to_table(&self, root: Root) -> Result<Table, interned::Unrecordable> {
        let mut writer = interned::Writer::default();
        let units = self
            .units
            .iter()
            .map(|(unit, emissions)| Ok((unit.clone(), emissions.written(&mut writer)?)))
            .collect::<Result<Vec<_>, _>>()?;
        let modules = self
            .modules
            .iter()
            .map(|(module, children)| {
                Ok(Module {
                    module: *module,
                    children: children.written(&mut writer)?,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Table {
            schema: TABLE_SCHEMA,
            crate_hash: String::new(),
            root,
            whole: self.whole,
            objects: writer.objects()?,
            units,
            modules,
            segments: self
                .segments
                .iter()
                .map(|(name, segment)| (name.clone(), segment.clone()))
                .collect(),
            index: self.index.as_ref().map(|index| index.to_vec()),
        })
    }

    /// Take every answer `other` holds that this memo lacks.
    pub(crate) fn absorb(&mut self, other: &Self) {
        self.whole |= other.whole;
        for (unit, emissions) in &other.units {
            self.units
                .entry(unit.clone())
                .or_insert_with(|| emissions.clone());
        }
        for (module, children) in &other.modules {
            self.modules
                .entry(*module)
                .or_insert_with(|| children.clone());
        }
        for (name, segment) in &other.segments {
            self.segments
                .entry(name.clone())
                .or_insert_with(|| segment.clone());
        }
        if self.index.is_none() {
            self.index.clone_from(&other.index);
        }
    }
}

/// Answers only from a memo: a unit it lacks is missing.
pub(crate) struct Replay<'memo>(pub(crate) &'memo Memo);

impl Oracle for Replay<'_> {
    fn unit(&mut self, unit: &Unit) -> Result<Rc<[Emission]>, Fault> {
        self.0
            .units
            .get(unit)
            .ok_or_else(|| Fault::Missing(format!("{unit:?}")))?
            .get()
    }

    fn module(&mut self, module: Hash) -> Result<Rc<[Child]>, Fault> {
        self.0
            .modules
            .get(&module)
            .ok_or_else(|| Fault::Missing(format!("module {}", hex(&module))))?
            .get()
    }

    fn segment(&mut self, name: &str) -> Result<Option<Segment>, Fault> {
        self.0
            .segments
            .get(name)
            .cloned()
            .ok_or_else(|| Fault::Missing(format!("segment {name}")))
    }

    fn index(&mut self) -> Result<Rc<[Box<RawValue>]>, Fault> {
        self.0
            .index
            .clone()
            .ok_or_else(|| Fault::Missing("name index".to_owned()))
    }
}

/// Answers from a memo first, and records what `live` answers.
pub(crate) struct Record<'a, O: Oracle> {
    pub(crate) live: &'a mut O,
    pub(crate) memo: &'a mut Memo,
}

impl<O: Oracle> Oracle for Record<'_, O> {
    fn unit(&mut self, unit: &Unit) -> Result<Rc<[Emission]>, Fault> {
        if let Some(Ok(emissions)) = self.memo.units.get(unit).map(Answer::get) {
            return Ok(emissions);
        }
        let emissions = self.live.unit(unit)?;
        self.memo
            .units
            .insert(unit.clone(), Answer::from(Rc::clone(&emissions)));
        Ok(emissions)
    }

    fn module(&mut self, module: Hash) -> Result<Rc<[Child]>, Fault> {
        if let Some(Ok(children)) = self.memo.modules.get(&module).map(Answer::get) {
            return Ok(children);
        }
        let children = self.live.module(module)?;
        self.memo
            .modules
            .insert(module, Answer::from(Rc::clone(&children)));
        Ok(children)
    }

    fn segment(&mut self, name: &str) -> Result<Option<Segment>, Fault> {
        if let Some(segment) = self.memo.segments.get(name) {
            return Ok(segment.clone());
        }
        let segment = self.live.segment(name)?;
        self.memo.segments.insert(name.to_owned(), segment.clone());
        Ok(segment)
    }

    fn index(&mut self) -> Result<Rc<[Box<RawValue>]>, Fault> {
        if let Some(index) = &self.memo.index {
            return Ok(Rc::clone(index));
        }
        let index = self.live.index()?;
        self.memo.index = Some(Rc::clone(&index));
        Ok(index)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    Queued,
    Active,
    Complete(Level),
}

struct Scheduled {
    owner: Box<RawValue>,
    level: Level,
    state: State,
}

struct Defined {
    id: Id,
    value: Box<RawValue>,
    alias: Option<AliasTarget>,
}

struct Pending {
    class: Class,
    selected: bool,
    /// The highest level a requester read at ([`Engine::cap`]).
    cap: Level,
    complete: bool,
}

/// A demanded `Owner::name`, and the level its path asks for it at.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Member {
    owner: Hash,
    name: String,
    level: Level,
}

impl Member {
    /// `members`, sorted, each owner and name once at the highest level
    /// it is demanded at.
    fn joined(mut members: Vec<Self>) -> Vec<Self> {
        members.sort_unstable();
        members.dedup_by(|later, kept| {
            if (later.owner, &later.name) != (kept.owner, &kept.name) {
                return false;
            }
            kept.level = kept.level.max(later.level);
            true
        });
        members
    }
}

struct Requested {
    owners: Vec<Hash>,
    associated: BTreeSet<String>,
    /// The highest level a requester read at ([`Engine::cap`]).
    cap: Level,
}

struct ForeignRoot {
    module: Hash,
    depth: usize,
}

/// What one walk produced.
pub(crate) struct Extracted {
    /// Each public binding the walk named or passed through, once, in the
    /// module it binds in (D1207.2).
    pub(crate) bindings: Vec<ModuleBinding>,
    /// The roots the walk started from, in order.
    pub(crate) roots: Vec<RootModule>,
    definitions: Vec<Defined>,
    implementations: Vec<Implementation>,
    scalar_predicate_proofs: Vec<ScalarPredicateProof>,
    index: Rc<[Box<RawValue>]>,
    /// The crates it reached, sysroot and external, in order.
    pub(crate) crates: BTreeSet<Crate>,
    inventory: Option<model::Inventory>,
    /// The definitions whose own crate's trait impls it read whole, at
    /// either level, sorted (`model::Body::implemented`).
    implemented: Vec<Id>,
}

impl Extracted {
    /// The protocol body, exactly as the sidecar carries it: each id written
    /// once (`sidecar::intern`).
    pub(crate) fn body(&self) -> Result<Vec<u8>, String> {
        serde_json::to_vec(&model::Body {
            bindings: &self.bindings,
            roots: &self.roots,
            definitions: self
                .definitions
                .iter()
                .map(|definition| &*definition.value)
                .collect(),
            implementations: self.implementations.iter().collect(),
            scalar_predicate_proofs: self.scalar_predicate_proofs.iter().collect(),
            index: &self.index,
            inventory: self.inventory.as_ref(),
            implemented: &self.implemented,
        })
        .map(|body| super::sidecar::intern(&body))
        .map_err(|error| format!("failed to encode compiler sidecar: {error}"))
    }
}

/// One walk of a selected crate.
pub(crate) struct Engine<'o, O: Oracle> {
    oracle: &'o mut O,
    root: Root,
    aliases: Vec<String>,
    session: String,
    inventory: Option<model::Inventory>,
    scheduler: BTreeMap<Key, Scheduled>,
    ready: BTreeSet<Key>,
    definitions: BTreeMap<Key, Defined>,
    implemented: BTreeSet<Hash>,
    /// The definitions whose trait impl headers were read at the middle
    /// level.
    headed: BTreeSet<Hash>,
    surfaced: BTreeSet<Hash>,
    obligations: BTreeMap<String, Pending>,
    queued: usize,
    draining: bool,
    requests: BTreeMap<Hash, Requested>,
    implementations: BTreeMap<Hash, Implementation>,
    applications: BTreeMap<String, Implementation>,
    scalars: BTreeMap<String, ScalarPredicateProof>,
    crates: BTreeSet<Crate>,
    external: BTreeSet<String>,
    bindings: Vec<ModuleBinding>,
    roots: Vec<RootModule>,
    foreign_roots: Vec<ForeignRoot>,
    crate_roots: Vec<(Hash, String, String)>,
    /// The `$crate` paths of each `macro_rules!` the walk extracted, each
    /// under the segment naming the macro's crate, not selected yet: an
    /// expansion names them though no program path does, as iced's
    /// `column!` names `$crate::Column::with_children`.
    macro_paths: Vec<Vec<String>>,
    members: Vec<Member>,
    trait_members: Vec<Member>,
    inherent: BTreeMap<Hash, Vec<String>>,
    /// The definition whose impl tables are being applied.
    current: Option<Hash>,
    active: Level,
    /// The highest level the unit being applied reads at: `Headers` for a
    /// unit a middle-level path or definition asked for, whose requests at
    /// `Selected` it makes at `Headers` (D1127.1); `Selected` otherwise.
    cap: Level,
    only_names: Option<BTreeSet<Key>>,
    /// The segment a `$crate` of a macro defined in the selected crate reads
    /// as, which a whole walk records too (#404).
    own_segment: Option<String>,
    /// The modules walked with every name the walk holds, and those walked
    /// for only some names (`only_names`) since those names were set.
    walked: BTreeSet<Hash>,
    walked_for_some: BTreeSet<Hash>,
}

impl<'o, O: Oracle> Engine<'o, O> {
    /// A walk of `root`'s crate under `aliases`, whose member units
    /// `session` keys: the crate's own unit key (`session_key`).
    pub(crate) fn new(
        oracle: &'o mut O,
        root: Root,
        aliases: Vec<String>,
        session: String,
    ) -> Self {
        Self {
            oracle,
            root,
            aliases,
            session,
            inventory: None,
            scheduler: BTreeMap::new(),
            ready: BTreeSet::new(),
            definitions: BTreeMap::new(),
            implemented: BTreeSet::new(),
            headed: BTreeSet::new(),
            surfaced: BTreeSet::new(),
            obligations: BTreeMap::new(),
            queued: 0,
            draining: false,
            requests: BTreeMap::new(),
            implementations: BTreeMap::new(),
            applications: BTreeMap::new(),
            scalars: BTreeMap::new(),
            crates: BTreeSet::new(),
            external: BTreeSet::new(),
            bindings: Vec::new(),
            roots: Vec::new(),
            foreign_roots: Vec::new(),
            crate_roots: Vec::new(),
            macro_paths: Vec::new(),
            members: Vec::new(),
            trait_members: Vec::new(),
            inherent: BTreeMap::new(),
            current: None,
            active: Level::Shape,
            cap: Level::Selected,
            only_names: None,
            own_segment: None,
            walked: BTreeSet::new(),
            walked_for_some: BTreeSet::new(),
        }
    }

    /// This walk with the segment that names the selected crate's own root
    /// in its macros' `$crate` paths, so a whole walk records it.
    pub(crate) fn own_segment(mut self, segment: String) -> Self {
        self.own_segment = Some(segment);
        self
    }

    /// Walk the crate from `seed`.
    pub(crate) fn run(mut self, seed: Seed<'_>) -> Result<Extracted, Fault> {
        let root = self.root.module;
        // A complete table must also answer a later named demand. Capture
        // the index on whole-crate walks, not only on already-demanded ones.
        let index = self.oracle.index()?;
        if let Seed::Whole = seed {
            // Whole-crate seeding: every public binding of the selected crate.
            self.root(root, Vec::new());
            self.walk(root, 0, false)?;
            self.drain()?;
            for foreign in std::mem::take(&mut self.foreign_roots) {
                self.walk(foreign.module, foreign.depth, true)?;
            }
            // A later program may call any macro this crate reaches, whose
            // `$crate` names its own crate: each crate's root under the
            // segment a macro reads it as, so the whole table answers
            // those paths as a demanded walk would (#281).
            // The selected crate's own macros name it the same way (#404).
            let segments = self
                .own_segment
                .clone()
                .into_iter()
                .chain(
                    self.crates
                        .iter()
                        .filter(|krate| !krate.sysroot)
                        .map(|krate| krate.segment.clone()),
                )
                .collect::<Vec<_>>();
            let mut roots = Vec::new();
            for name in segments {
                let Some(segment) = self.oracle.segment(&name)? else {
                    continue;
                };
                if self
                    .crate_roots
                    .iter()
                    .any(|(known, _, _)| *known == segment.root)
                {
                    continue;
                }
                self.crate_roots
                    .push((segment.root, name.clone(), segment.krate));
                roots.push((segment.root, vec![name]));
            }
            self.walk_roots(roots, None)?;
        } else {
            for demanded in seed.paths() {
                self.cap = demanded.level;
                let selected =
                    self.select_path(root, demanded.path.get(1..).unwrap_or_default(), 0);
                self.cap = Level::Selected;
                selected?;
            }
            self.drain()?;
            self.resolve_members()?;
            self.drain()?;
            // Each extracted macro's `$crate` paths, at the middle level,
            // as a demanded path through the segment selects them: a macro
            // they reach brings its own.
            while !self.macro_paths.is_empty() {
                for path in std::mem::take(&mut self.macro_paths) {
                    self.cap = Level::Headers;
                    let selected = self.select_path(root, &path, 0);
                    self.cap = Level::Selected;
                    selected?;
                }
                self.drain()?;
                self.resolve_members()?;
                self.drain()?;
            }
            self.root(root, Vec::new());
            self.walk(root, 0, true)?;
            let hidden = self.hidden_alias_targets();
            // A macro's `$crate` paths, under the segment naming its crate.
            let roots = std::mem::take(&mut self.crate_roots)
                .into_iter()
                .map(|(module, segment, _)| (module, vec![segment]))
                .collect::<Vec<_>>();
            self.walk_roots(roots, None)?;
            // Each type only an alias names, under the segment naming its
            // crate; nothing else of that crate.
            if !hidden.is_empty() {
                let mut roots = hidden
                    .iter()
                    .map(|target| (target.root, target.segment.clone()))
                    .collect::<Vec<_>>();
                roots.sort_unstable();
                roots.dedup();
                let roots = roots
                    .into_iter()
                    .map(|(module, segment)| (module, vec![segment]))
                    .collect::<Vec<_>>();
                let only = hidden.iter().map(|target| target.target).collect();
                self.walk_roots(roots, Some(only))?;
            }
            // Each type a reached signature names that no public path of the
            // selected crate reaches, as `Widget::map`'s `Map`: rustc lets a
            // program use it without naming it, so the bindings name it
            // under the segment naming its crate.
            let unnamed = self.unnamed_types();
            if !unnamed.is_empty() {
                let mut segments = unnamed
                    .iter()
                    .map(|(segment, _)| segment.clone())
                    .collect::<Vec<_>>();
                segments.dedup();
                let mut roots = Vec::new();
                for name in segments {
                    if let Some(segment) = self.oracle.segment(&name)? {
                        roots.push((segment.root, vec![name]));
                    }
                }
                let only = unnamed.into_iter().map(|(_, key)| key).collect();
                self.walk_roots(roots, Some(only))?;
            }
            self.walk_other_crates()?;
        }
        // A definition whose impl tables a unit read, at `Selected` or the
        // middle level, has every trait impl of its own crate that names it
        // among the implementations (D1190).
        let mut implemented = self
            .definitions
            .iter()
            .filter(|(key, _)| {
                self.implemented.contains(&key.hash) || self.headed.contains(&key.hash)
            })
            .map(|(_, defined)| defined.id.clone())
            .collect::<Vec<_>>();
        implemented.sort_unstable();
        implemented.dedup();
        let mut definitions = std::mem::take(&mut self.definitions)
            .into_values()
            .collect::<Vec<_>>();
        definitions.sort_unstable_by(|left, right| left.id.cmp(&right.id));
        let mut implementations = std::mem::take(&mut self.implementations)
            .into_values()
            .chain(std::mem::take(&mut self.applications).into_values())
            .collect::<Vec<_>>();
        implementations.sort_unstable_by(|left, right| left.key.cmp(&right.key));
        let mut scalar_predicate_proofs = std::mem::take(&mut self.scalars)
            .into_values()
            .collect::<Vec<_>>();
        scalar_predicate_proofs.sort_unstable();
        // Walks for only some names may pass through or name a binding
        // another walk named: it is named if any walk named it.
        let mut bindings = std::mem::take(&mut self.bindings);
        // A module holds several anonymous imports of one name (`pub use
        // Trait as _;`), so a binding is its name, its target and the `use`
        // items it is through.
        let key = |bound: &ModuleBinding| {
            (
                bound.module.clone(),
                bound.name.clone(),
                bound.namespace,
                bound.target.clone(),
                bound.reexports.clone(),
            )
        };
        bindings.sort_unstable_by(|left, right| {
            (key(left), left.passage).cmp(&(key(right), right.passage))
        });
        bindings.dedup_by(|later, kept| key(later) == key(kept));
        if let Some(inventory) = &mut self.inventory {
            inventory.inherent.sort_unstable();
        }
        Ok(Extracted {
            bindings,
            roots: std::mem::take(&mut self.roots),
            definitions,
            implementations,
            scalar_predicate_proofs,
            index,
            crates: std::mem::take(&mut self.crates),
            inventory: self.inventory,
            implemented,
        })
    }

    /// A complete intrinsic domain never executes contextual method,
    /// obligation, or surface units. Raw shapes retain their full predicates.
    pub(crate) fn inventory(mut self) -> Result<Extracted, Fault> {
        let emissions = self.oracle.unit(&Unit::Inventory(self.root.module))?;
        let mut manifest = None;
        for emission in emissions.iter() {
            if let Emission::Inventory { inventory } = emission
                && manifest.replace(inventory.clone()).is_some()
            {
                return Err(Fault::Error(
                    "duplicate intrinsic completion manifest".into(),
                ));
            }
        }
        self.inventory = Some(
            manifest.ok_or_else(|| Fault::Error("missing intrinsic completion manifest".into()))?,
        );
        self.apply_emissions(&emissions)?;
        self.run(Seed::Whole)
    }

    fn apply(&mut self, unit: &Unit) -> Result<Vec<Id>, Fault> {
        let emissions = self.oracle.unit(unit)?;
        self.apply_emissions(&emissions)
    }

    /// Apply a unit's emissions; the ids an implementation's relevance and
    /// associated emissions name, in order.
    fn apply_emissions(&mut self, emissions: &[Emission]) -> Result<Vec<Id>, Fault> {
        let mut ids = Vec::new();
        for emission in emissions.iter() {
            match emission {
                Emission::Request { request, alias } => self.request(request, alias.as_ref())?,
                Emission::Obligation { key, class } if self.inventory.is_none() => {
                    self.obligation(key, *class)?
                }
                Emission::Obligation { .. } | Emission::Inventory { .. } => {}
                Emission::InherentInventory { inventory } => {
                    self.inventory
                        .as_mut()
                        .ok_or_else(|| {
                            Fault::Error("intrinsic domain outside inventory acquisition".into())
                        })?
                        .inherent
                        .push(inventory.clone());
                }
                Emission::Implementation {
                    implementation,
                    owner,
                    associated,
                } => {
                    let cap = self.cap;
                    let requested =
                        self.requests
                            .entry(*implementation)
                            .or_insert_with(|| Requested {
                                owners: Vec::new(),
                                associated: BTreeSet::new(),
                                cap,
                            });
                    requested.cap = requested.cap.max(cap);
                    if !requested.owners.contains(owner) {
                        requested.owners.push(*owner);
                    }
                    if let Some(associated) = associated {
                        requested.associated.insert(associated.clone());
                    }
                }
                Emission::Definition {
                    key,
                    id,
                    value,
                    alias,
                } => {
                    // A blanket application's associated type is emitted
                    // with the application each time a member demands it,
                    // and is the same value each time.
                    if let Some(existing) = self.definitions.get(key) {
                        if existing.value.get() == value.get() && existing.id == *id {
                            continue;
                        }
                        return Err(Fault::Error(
                            "duplicate external definition identity".to_owned(),
                        ));
                    }
                    self.macro_paths.extend(macro_crate_paths(value.get()));
                    self.definitions.insert(
                        *key,
                        Defined {
                            id: id.clone(),
                            value: value.clone(),
                            alias: alias.clone(),
                        },
                    );
                }
                Emission::Register {
                    sysroot,
                    crate_name,
                    stable_crate_id,
                    segment,
                } => self.register(Crate {
                    sysroot: *sysroot,
                    crate_name: crate_name.clone(),
                    stable_crate_id: stable_crate_id.clone(),
                    segment: segment.clone(),
                })?,
                Emission::Relevance { ids: values } | Emission::Associated { ids: values } => {
                    ids.extend(values.iter().cloned());
                }
                Emission::Base { implementation } => {
                    if self.inventory.is_some()
                        && let Some(implementation) = implementation
                        && self
                            .implementations
                            .insert(
                                parse_hash(&implementation.id.def_path_hash)?,
                                (**implementation).clone(),
                            )
                            .is_some()
                    {
                        return Err(Fault::Error("duplicate intrinsic implementation".into()));
                    }
                }
                Emission::Inherent { names } => {
                    if let Some(hash) = self.current {
                        self.inherent.insert(hash, names.clone());
                    }
                }
                Emission::Application { implementation } => {
                    match self.applications.get_mut(&implementation.key) {
                        Some(existing) => {
                            existing
                                .associated
                                .extend(implementation.associated.iter().cloned());
                            existing.associated.sort_unstable();
                            existing.associated.dedup();
                        }
                        None => {
                            self.applications
                                .insert(implementation.key.clone(), (**implementation).clone());
                        }
                    }
                }
                Emission::Scalar { key, proof } => match self.scalars.get(key) {
                    Some(existing) if existing != proof => {
                        return Err(Fault::Error(
                            "scalar predicate proof identity collision".to_owned(),
                        ));
                    }
                    Some(_) => {}
                    None => {
                        self.scalars.insert(key.clone(), proof.clone());
                    }
                },
            }
        }
        Ok(ids)
    }

    fn register(&mut self, krate: Crate) -> Result<(), Fault> {
        if !krate.sysroot && !self.external.contains(&krate.stable_crate_id) {
            self.external.insert(krate.stable_crate_id.clone());
        }
        self.crates.insert(krate);
        Ok(())
    }

    fn request(&mut self, request: &Request, alias: Option<&Request>) -> Result<(), Fault> {
        if let Some(alias) = alias
            && !self.scheduler.contains_key(&alias.key)
        {
            self.request_one(alias)?;
        }
        self.request_one(request)
    }

    fn request_one(&mut self, request: &Request) -> Result<(), Fault> {
        let level = if self.inventory.is_some() {
            Level::Shape
        } else {
            request.level.min(self.cap)
        };
        match self.scheduler.get_mut(&request.key) {
            Some(entry) => {
                if entry.owner.get() != request.owner.get() {
                    return Err(Fault::Error(
                        "stable definition owner traversal identity collision".to_owned(),
                    ));
                }
                entry.level = entry.level.max(level);
                if let State::Complete(completed) = entry.state
                    && entry.level > completed
                {
                    entry.state = State::Queued;
                    self.ready.insert(request.key);
                }
            }
            None => {
                self.scheduler.insert(
                    request.key,
                    Scheduled {
                        owner: request.owner.clone(),
                        level,
                        state: State::Queued,
                    },
                );
                self.ready.insert(request.key);
            }
        }
        Ok(())
    }

    fn obligation(&mut self, key: &str, class: Class) -> Result<(), Fault> {
        if self.draining {
            return Err(Fault::Error(
                "trait obligation traversal recursively enqueued work".to_owned(),
            ));
        }
        let selected = self.active == Level::Selected;
        let cap = self.cap;
        match self.obligations.get_mut(key) {
            Some(existing) => {
                if selected {
                    existing.selected = true;
                }
                existing.cap = existing.cap.max(cap);
            }
            None => {
                self.obligations.insert(
                    key.to_owned(),
                    Pending {
                        class,
                        selected,
                        cap,
                        complete: false,
                    },
                );
                self.queued += 1;
            }
        }
        Ok(())
    }

    fn drain(&mut self) -> Result<(), Fault> {
        loop {
            if let Some(key) = self.ready.pop_first() {
                let entry = self.scheduler.get_mut(&key).ok_or_else(|| {
                    Fault::Error("traversal scheduler lost a queued identity".to_owned())
                })?;
                if entry.state != State::Queued {
                    return Err(Fault::Error(
                        "traversal scheduler selected a non-queued identity".to_owned(),
                    ));
                }
                entry.state = State::Active;
                let level = entry.level;
                let previous = self.active;
                self.active = level;
                self.cap = if level == Level::Headers {
                    Level::Headers
                } else {
                    Level::Selected
                };
                let result = self.process(key, level);
                self.active = previous;
                self.cap = Level::Selected;
                result?;
                let entry = self.scheduler.get_mut(&key).ok_or_else(|| {
                    Fault::Error("traversal scheduler lost an active identity".to_owned())
                })?;
                if entry.level > level {
                    entry.state = State::Queued;
                    self.ready.insert(key);
                } else {
                    entry.state = State::Complete(level);
                }
                continue;
            }
            if self.queued != 0 {
                self.drain_obligations()?;
                continue;
            }
            if let Some((implementation, requested)) = self.requests.pop_first() {
                self.implementation(implementation, requested)?;
                continue;
            }
            break;
        }
        Ok(())
    }

    fn process(&mut self, key: Key, level: Level) -> Result<(), Fault> {
        if !self.definitions.contains_key(&key) {
            self.apply(&if self.inventory.is_some() {
                Unit::InventoryShape(key)
            } else {
                Unit::Shape(key)
            })?;
        }
        if level == Level::Selected {
            if self.implemented.insert(key.hash) {
                self.current = Some(key.hash);
                let applied = self.apply(&Unit::Implementations(key.hash));
                self.current = None;
                applied?;
            }
            if self.surfaced.insert(key.hash) {
                self.apply(&Unit::Surface(key.hash))?;
            }
        } else if level == Level::Headers
            && !self.implemented.contains(&key.hash)
            && self.headed.insert(key.hash)
        {
            self.current = Some(key.hash);
            let applied = self.apply(&Unit::Headers(key.hash));
            self.current = None;
            applied?;
        }
        Ok(())
    }

    fn drain_obligations(&mut self) -> Result<(), Fault> {
        let pending = self
            .obligations
            .iter()
            .filter(|(_, pending)| !pending.complete)
            .map(|(key, pending)| (key.clone(), pending.class, pending.selected, pending.cap))
            .collect::<Vec<_>>();
        self.draining = true;
        let mut result = Ok(());
        for (key, class, selected, cap) in pending {
            // An unselected parameter, or an inert self type, has no
            // candidates to read: the unit would emit nothing.
            let work = match class {
                Class::Concrete => true,
                Class::Parameter => selected,
                Class::Inert => false,
            };
            self.cap = cap;
            let applied = if work {
                self.apply(&Unit::Obligation { key: key.clone() })
            } else {
                Ok(Vec::new())
            };
            self.cap = Level::Selected;
            if let Err(error) = applied {
                result = Err(error);
                break;
            }
            if let Some(pending) = self.obligations.get_mut(&key) {
                pending.complete = true;
            }
            self.queued = self.queued.saturating_sub(1);
        }
        self.draining = false;
        result
    }

    fn implementation(&mut self, implementation: Hash, requested: Requested) -> Result<(), Fault> {
        self.cap = requested.cap;
        let applied = self.implementation_at(implementation, &requested);
        self.cap = Level::Selected;
        applied
    }

    fn implementation_at(
        &mut self,
        implementation: Hash,
        requested: &Requested,
    ) -> Result<(), Fault> {
        let mut relevance = Vec::new();
        let mut associated = Vec::new();
        let existing = self.implementations.remove(&implementation);
        let mut record = match existing {
            Some(existing) => Some(existing),
            None => {
                let emissions = self.oracle.unit(&Unit::Base(implementation))?;
                let base = emissions.iter().find_map(|emission| match emission {
                    Emission::Base { implementation } => Some(implementation.clone()),
                    _ => None,
                });
                let base = base.ok_or_else(|| {
                    Fault::Error("an implementation unit carried no base".to_owned())
                })?;
                self.apply_emissions(&emissions)?;
                base.map(|base| *base)
            }
        };
        for owner in &requested.owners {
            relevance.extend(self.apply(&Unit::Owner {
                implementation,
                owner: *owner,
            })?);
        }
        for obligation in &requested.associated {
            let emissions = self.oracle.unit(&Unit::Associated {
                implementation,
                obligation: obligation.clone(),
            })?;
            for emission in emissions.iter() {
                match emission {
                    Emission::Relevance { ids } => relevance.extend(ids.iter().cloned()),
                    Emission::Associated { ids } => associated.extend(ids.iter().cloned()),
                    _ => {}
                }
            }
            self.apply_emissions(&emissions)?;
        }
        if let Some(record) = &mut record {
            record.relevance.extend(relevance);
            record.relevance.sort_unstable();
            record.relevance.dedup();
            record.associated.extend(associated);
            record.associated.sort_unstable();
            record.associated.dedup();
        }
        if let Some(record) = record {
            self.implementations.insert(implementation, record);
        }
        Ok(())
    }

    fn resolve_members(&mut self) -> Result<(), Fault> {
        for Member { owner, name, level } in Member::joined(std::mem::take(&mut self.members)) {
            // An inherent member needs no trait. A type read at `Selected`
            // read every inherent member; one read at the middle level reads
            // each item of the demanded name (D1127.2).
            let inherent = self
                .inherent
                .get(&owner)
                .is_some_and(|names| names.binary_search(&name).is_ok());
            if inherent && self.implemented.contains(&owner) {
                continue;
            }
            self.cap = level;
            let applied = if inherent {
                self.apply(&Unit::InherentMember { owner, name })
            } else {
                let session = self.session.clone();
                self.apply(&Unit::Member {
                    owner,
                    name,
                    session,
                })
            };
            self.cap = Level::Selected;
            applied?;
        }
        for Member { owner, name, level } in Member::joined(std::mem::take(&mut self.trait_members))
        {
            let session = self.session.clone();
            self.cap = level;
            let applied = self.apply(&Unit::TraitMember {
                owner,
                name,
                session,
            });
            self.cap = Level::Selected;
            applied?;
        }
        Ok(())
    }

    /// Select what one demanded path names, as the driver's `select_path`
    /// documents.
    fn select_path(&mut self, module: Hash, path: &[String], depth: usize) -> Result<(), Fault> {
        if depth > MAX_DEPTH {
            return Err(Fault::Error(
                "demanded path traversal depth exceeded".to_owned(),
            ));
        }
        let Some((name, rest)) = path.split_first() else {
            return Ok(());
        };
        if depth == 0 && name.starts_with(CRATE_SEGMENT) {
            if let Some(segment) = self.oracle.segment(name)? {
                if !self
                    .crate_roots
                    .iter()
                    .any(|(known, _, _)| *known == segment.root)
                {
                    self.crate_roots
                        .push((segment.root, name.clone(), segment.krate));
                }
                return self.select_path(segment.root, rest, depth.saturating_add(1));
            }
            return Ok(());
        }
        let children = self.oracle.module(module)?;
        for child in children.iter() {
            if name != "*" && child.name != *name {
                continue;
            }
            let Some(landing) = &child.landing else {
                continue;
            };
            let landing = landing
                .as_ref()
                .map_err(|error| Fault::Error(error.clone()))?;
            for (request, alias) in &landing.requests {
                self.request(request, alias.as_ref())?;
            }
            match (&landing.next, rest) {
                (Next::Module(module), rest) if !rest.is_empty() => {
                    self.select_path(*module, rest, depth.saturating_add(1))?;
                }
                (Next::Nominal(owner), [member]) if member != "*" => {
                    self.members.push(Member {
                        owner: *owner,
                        name: member.clone(),
                        level: self.cap,
                    });
                }
                (Next::Trait(owner), [member]) if member != "*" => {
                    self.trait_members.push(Member {
                        owner: *owner,
                        name: member.clone(),
                        level: self.cap,
                    });
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Record `module` as a root the walk starts from at `path`.
    fn root(&mut self, module: Hash, path: Vec<String>) {
        self.roots.push(RootModule {
            path,
            module: hex(&module),
        });
    }

    /// Walk the root of each other crate the walk reached, under its
    /// segment, naming what the extraction holds, so the crate's own table
    /// holds each item it defines whatever crate's path reached it first,
    /// as iced's `widget` reaches `iced_widget`'s modules (D1211.2). A
    /// crate of the sysroot has no table of its own.
    fn walk_other_crates(&mut self) -> Result<(), Fault> {
        let own = self.root.krate.clone();
        let segments = self
            .crates
            .iter()
            .filter(|krate| !krate.sysroot && krate.stable_crate_id != own)
            .map(|krate| krate.segment.clone())
            .collect::<Vec<_>>();
        for name in segments {
            let Some(segment) = self.oracle.segment(&name)? else {
                continue;
            };
            let module = hex(&segment.root);
            let path = vec![name];
            if !self
                .roots
                .iter()
                .any(|root| root.module == module && root.path == path)
            {
                self.root(segment.root, path);
            }
            self.walk(segment.root, 1, true)?;
        }
        Ok(())
    }

    /// Walk each of `roots`, a crate's root under its segment, in segment
    /// order, naming only `only` where given.
    fn walk_roots(
        &mut self,
        mut roots: Vec<(Hash, Vec<String>)>,
        only: Option<BTreeSet<Key>>,
    ) -> Result<(), Fault> {
        roots.sort_unstable_by(|left, right| left.1.cmp(&right.1));
        if only.is_some() {
            self.walked_for_some.clear();
        }
        self.only_names = only;
        for (module, path) in roots {
            self.root(module, path);
            let walked = self.walk(module, 1, true);
            if walked.is_err() {
                self.only_names = None;
                return walked;
            }
        }
        self.only_names = None;
        Ok(())
    }

    /// Walk one public module once, whatever paths reach it, as the driver's
    /// `collect_external_exports` documents: each of its bindings is held in
    /// it (D1207.2). With `names_only`, the walk extracts nothing: it names
    /// only definitions the extraction already holds.
    fn walk(&mut self, module: Hash, depth: usize, names_only: bool) -> Result<(), Fault> {
        if depth > MAX_DEPTH {
            return Err(Fault::Error(
                "external public module traversal depth exceeded".to_owned(),
            ));
        }
        if self.walked.contains(&module) {
            return Ok(());
        }
        let first = if self.only_names.is_some() {
            self.walked_for_some.insert(module)
        } else {
            self.walked.insert(module)
        };
        if !first {
            return Ok(());
        }
        self.walk_children(module, depth, names_only)
    }

    fn walk_children(&mut self, module: Hash, depth: usize, names_only: bool) -> Result<(), Fault> {
        let module_hash = hex(&module);
        let children = self.oracle.module(module)?;
        for child in children.iter() {
            let Some(export) = &child.export else {
                continue;
            };
            if names_only {
                match &export.target {
                    ChildTarget::Definition {
                        module: Some(_), ..
                    } => {}
                    ChildTarget::Definition { key, .. }
                        if self
                            .only_names
                            .as_ref()
                            .is_some_and(|only| !only.contains(key)) =>
                    {
                        continue;
                    }
                    ChildTarget::Definition { key, .. } if self.definitions.contains_key(key) => {}
                    // A derive has no definition to extract, so naming it
                    // extracts nothing: serde's `Serialize` beside its trait.
                    ChildTarget::Derive if self.only_names.is_none() => {}
                    _ => continue,
                }
            }
            let (namespace, target, nested, named) = match &export.target {
                ChildTarget::Definition {
                    key,
                    id,
                    error,
                    request,
                    module,
                } => {
                    if let Some(error) = error {
                        return Err(Fault::Error(error.clone()));
                    }
                    // A walk for only some names passes through modules
                    // another walk of the crate may have named already.
                    let named = !names_only
                        || self.definitions.contains_key(key)
                            && self
                                .only_names
                                .as_ref()
                                .is_none_or(|only| only.contains(key));
                    if !names_only {
                        let (request, alias) = request
                            .as_ref()
                            .as_ref()
                            .map_err(|error| Fault::Error(error.clone()))?;
                        self.request(request, alias.as_ref())?;
                    }
                    (
                        key.namespace,
                        ExportTarget::Definition { id: id.clone() },
                        module.as_ref(),
                        named,
                    )
                }
                ChildTarget::Primitive { compiler_kind } => (
                    Namespace::Type,
                    ExportTarget::Unsupported {
                        compiler_kind: compiler_kind.clone(),
                    },
                    None,
                    true,
                ),
                ChildTarget::Derive => (
                    Namespace::Macro,
                    ExportTarget::Unsupported {
                        compiler_kind: DERIVE_MACRO.to_owned(),
                    },
                    None,
                    true,
                ),
                ChildTarget::Unnamespaced { error } | ChildTarget::Other { error } => {
                    return Err(Fault::Error(error.clone()));
                }
            };
            if export.binding == Binding::AnonymousImport
                && !matches!(target, ExportTarget::Definition { .. })
            {
                return Err(Fault::Error(
                    "anonymous import target is not a definition".to_owned(),
                ));
            }
            // Each hop's crate registers, since the re-export names it. A
            // sysroot crate's authority comes only from registration, so its
            // hop registers on any walk, a derive's too: serde's
            // `__private::fmt::Debug` passes through alloc, whose items a
            // walk may extract none of (#1710). A Cargo crate's comes from
            // its unit, so its hop registers only where the walk extracts
            // nothing, and never a derive's: the crates a derive passes
            // through, a proc macro's among them, aren't loaded.
            let derive = matches!(export.target, ChildTarget::Derive);
            for hop in &export.hops {
                if hop.sysroot || names_only && !derive {
                    self.register(hop.clone())?;
                }
            }
            // A names-only walk's binding of another crate's module names
            // that crate though the walk extracts nothing of it, as rand's
            // `pub use rand_core;` names one locked rand_core of several.
            if names_only
                && let Some(Nested {
                    krate: Some(krate), ..
                }) = nested
            {
                self.register(Crate::clone(krate))?;
            }
            if named || nested.is_some() {
                self.bindings.push(ModuleBinding {
                    module: module_hash.clone(),
                    name: child.name.clone(),
                    namespace,
                    binding: export.binding,
                    target,
                    opens: nested.map(|nested| hex(&nested.module)),
                    reexports: export.reexports.clone(),
                    span: export.span.clone(),
                    variant: export.variant.clone(),
                    passage: !named,
                });
            }
            let depth = depth.saturating_add(1);
            match nested {
                // A re-exported foreign crate root such as `pub use wgpu;`
                // is not extracted; it is only named after extraction drains.
                Some(Nested {
                    module,
                    foreign: true,
                    ..
                }) if !names_only => {
                    self.foreign_roots.push(ForeignRoot {
                        module: *module,
                        depth,
                    });
                }
                Some(Nested { module, .. }) => {
                    self.walk(*module, depth, names_only)?;
                }
                None => {}
            }
        }
        Ok(())
    }

    /// The definitions the walk's bindings name, by definition path hash.
    fn exported(&self) -> BTreeSet<&str> {
        self.bindings
            .iter()
            .filter(|bound| !bound.passage)
            .filter_map(|bound| match &bound.target {
                ExportTarget::Definition { id } => Some(id.def_path_hash.as_str()),
                ExportTarget::Unsupported { .. } => None,
            })
            .collect()
    }

    /// The types exported aliases pass their parameters on to that no
    /// public path of the root reaches, as the driver's
    /// `hidden_alias_targets` documents.
    fn hidden_alias_targets(&self) -> Vec<AliasTarget> {
        let exported = self.exported();
        let mut targets = Vec::new();
        for (key, definition) in &self.definitions {
            let Some(target) = &definition.alias else {
                continue;
            };
            if key.namespace != Namespace::Type || !exported.contains(hex(&key.hash).as_str()) {
                continue;
            }
            if !target.selected
                && self.definitions.contains_key(&target.target)
                && !exported.contains(hex(&target.target.hash).as_str())
                && !self
                    .crate_roots
                    .iter()
                    .any(|(_, _, krate)| *krate == target.krate)
                && !target.sysroot
            {
                targets.push(target.clone());
            }
        }
        targets
    }

    /// The types the walk reached that no export names yet, outside the
    /// sysroot, each beside the segment naming its crate's root, in segment
    /// order.
    fn unnamed_types(&self) -> Vec<(String, Key)> {
        let exported = self.exported();
        let mut unnamed = self
            .definitions
            .iter()
            .filter(|(key, _)| {
                key.namespace == Namespace::Type && !exported.contains(hex(&key.hash).as_str())
            })
            .filter_map(|(key, definition)| {
                let model::Authority::Compiler {
                    stable_crate_id, ..
                } = &definition.id.authority;
                let krate = self
                    .crates
                    .iter()
                    .find(|krate| krate.stable_crate_id == *stable_crate_id)
                    .filter(|krate| !krate.sysroot)?;
                Some((krate.segment.clone(), *key))
            })
            .collect::<Vec<_>>();
        unnamed.sort_unstable();
        unnamed
    }
}

/// What keys a walk's member units: the walked crate's unit key, which
/// covers every crate it reaches. Its members see only those crates, so the
/// key holds in any program that selects the crate (#672).
pub(crate) fn session_key<'a>(unit_keys: impl IntoIterator<Item = &'a str>) -> String {
    use sha2::{Digest as _, Sha256};
    let mut keys = unit_keys.into_iter().collect::<Vec<_>>();
    keys.sort_unstable();
    keys.dedup();
    let mut digest = Sha256::new();
    for key in keys {
        digest.update((key.len() as u64).to_le_bytes());
        digest.update(key.as_bytes());
    }
    hex(&digest.finalize())
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 15)]));
    }
    text
}

fn parse_hash(text: &str) -> Result<Hash, Fault> {
    let mut bytes = [0; 16];
    if text.len() != 32 || !text.is_ascii() {
        return Err(Fault::Error("a hash is 32 hexadecimal digits".into()));
    }
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
            .map_err(|error| Fault::Error(error.to_string()))?;
    }
    Ok(bytes)
}

mod hex16 {
    use serde::{Deserialize, Deserializer, Serializer};

    pub(crate) fn serialize<S: Serializer>(
        bytes: &[u8; 16],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&super::hex(bytes))
    }

    pub(crate) fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<[u8; 16], D::Error> {
        let text = String::deserialize(deserializer)?;
        let mut bytes = [0; 16];
        if text.len() != 32 {
            return Err(serde::de::Error::custom("a hash is 32 hexadecimal digits"));
        }
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
                .map_err(serde::de::Error::custom)?;
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    /// A toy crate's `macro_rules!` names its own items through `$crate`,
    /// which an expansion names though no program path does: each path is
    /// selected under the segment naming the macro's crate, a macro it
    /// calls among them, and any other definition names none.
    #[test]
    fn a_macros_crate_paths_are_under_its_crates_segment() {
        let source = "macro_rules! row { ($($x:expr),*) => { \
            $crate::Row::with_children([$($crate::Element::from($x)),*]) }; \
            () => { $crate :: support :: empty!() }; }";
        let value = serde_json::json!({
            "shape": {"kind": "macro_rules", "source": source, "krate": "__rawr_crate_toy_00000000000000ab"},
        })
        .to_string();
        let path = |segments: &[&str]| {
            std::iter::once("__rawr_crate_toy_00000000000000ab")
                .chain(segments.iter().copied())
                .map(str::to_owned)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            super::macro_crate_paths(&value),
            [
                path(&["Element", "from"]),
                path(&["Row", "with_children"]),
                path(&["support", "empty"]),
            ]
        );
        let other = serde_json::json!({"shape": {"kind": "struct"}}).to_string();
        assert!(super::macro_crate_paths(&other).is_empty());
    }
    use std::collections::BTreeMap;
    use std::rc::Rc;

    use serde_json::value::RawValue;

    use super::model::{Authority, Binding, Id, Implementation, Namespace, Span};
    use super::{
        Child, ChildExport, ChildTarget, Class, Demanded, Emission, Engine, Fault, Hash, Key,
        Level, Memo, Nested, Oracle, Record, Replay, Request, Root, Seed, Segment, Unit,
    };

    /// Units a test spells out; counts how often each is asked.
    #[derive(Default)]
    struct Fixture {
        units: BTreeMap<Unit, Vec<Emission>>,
        modules: BTreeMap<Hash, Vec<Child>>,
        segments: BTreeMap<String, Segment>,
        asked: BTreeMap<Unit, usize>,
    }

    impl Oracle for Fixture {
        fn unit(&mut self, unit: &Unit) -> Result<Rc<[Emission]>, Fault> {
            *self.asked.entry(unit.clone()).or_default() += 1;
            Ok(Rc::from(self.units.get(unit).cloned().unwrap_or_default()))
        }

        fn module(&mut self, module: Hash) -> Result<Rc<[Child]>, Fault> {
            Ok(Rc::from(
                self.modules.get(&module).cloned().unwrap_or_default(),
            ))
        }

        fn segment(&mut self, name: &str) -> Result<Option<Segment>, Fault> {
            Ok(self.segments.get(name).cloned())
        }

        fn index(&mut self) -> Result<Rc<[Box<RawValue>]>, Fault> {
            Ok(Rc::from(Vec::new()))
        }
    }

    fn hash(byte: u8) -> Hash {
        [byte; 16]
    }

    fn key(byte: u8) -> Key {
        Key {
            hash: hash(byte),
            namespace: Namespace::Type,
        }
    }

    fn id(byte: u8) -> Id {
        Id {
            authority: Authority::Compiler {
                crate_name: "fixture".to_owned(),
                stable_crate_id: "0123456789abcdef".to_owned(),
            },
            def_path_hash: super::hex(&hash(byte)),
            namespace: Namespace::Type,
        }
    }

    fn raw(text: &str) -> Box<RawValue> {
        RawValue::from_string(text.to_owned()).unwrap()
    }

    fn request(byte: u8, level: Level) -> Emission {
        Emission::Request {
            request: Request {
                key: key(byte),
                owner: raw(r#"{"kind":"free"}"#),
                level,
            },
            alias: None,
        }
    }

    fn definition(byte: u8) -> Emission {
        Emission::Definition {
            key: key(byte),
            id: id(byte),
            value: raw(&format!(r#"{{"name":{byte}}}"#)),
            alias: None,
        }
    }

    fn span() -> Span {
        Span {
            file: "lib.rs".to_owned(),
            byte_start: 0,
            byte_end: 1,
            line_start: 1,
            column_start: 1,
            line_end: 1,
            column_end: 2,
        }
    }

    /// The root module exports one definition, `1`, which the walk selects.
    fn exporting(fixture: &mut Fixture) {
        fixture.modules.insert(
            hash(0),
            vec![Child {
                name: "One".to_owned(),
                landing: None,
                export: Some(ChildExport {
                    binding: Binding::Nameable,
                    variant: None,
                    span: span(),
                    reexports: Vec::new(),
                    hops: Vec::new(),
                    target: ChildTarget::Definition {
                        key: key(1),
                        id: id(1),
                        error: None,
                        request: Box::new(Ok((
                            Request {
                                key: key(1),
                                owner: raw(r#"{"kind":"free"}"#),
                                level: Level::Selected,
                            },
                            None,
                        ))),
                        module: None::<Nested>,
                    },
                }),
            }],
        );
    }

    /// `segments`, demanded as a program demands it.
    fn selected(segments: &[&str]) -> Demanded {
        Demanded {
            path: segments
                .iter()
                .map(|segment| (*segment).to_owned())
                .collect(),
            level: Level::Selected,
        }
    }

    fn root() -> Root {
        Root {
            module: hash(0),
            krate: "0123456789abcdef".to_owned(),
        }
    }

    /// Each path the walk's named bindings are spelled at, sorted, and
    /// each module alias, as a reader spells them (`spelling`).
    fn spelled(extracted: &super::Extracted) -> (Vec<String>, Vec<(String, String)>) {
        // No root opens a crate at its own alias, so no module's crate is
        // read.
        let module = |id| rawr_import_model::api::spelling::Module { id, krate: "" };
        let edges = extracted
            .bindings
            .iter()
            .map(|bound| rawr_import_model::api::spelling::Edge {
                module: &bound.module,
                name: &bound.name,
                opens: bound.opens.as_deref().map(module),
            })
            .collect::<Vec<_>>();
        let roots = extracted
            .roots
            .iter()
            .map(|root| (root.path.clone(), module(root.module.as_str())))
            .collect::<Vec<_>>();
        let spelled = rawr_import_model::api::spelling::spell(&roots, 0, &edges);
        let mut paths = extracted
            .bindings
            .iter()
            .zip(spelled.bindings)
            .filter(|(bound, _)| !bound.passage)
            .filter_map(|(_, at)| at.map(|(path, _)| path.join("::")))
            .collect::<Vec<_>>();
        paths.sort_unstable();
        let aliases = spelled
            .aliases
            .iter()
            .map(|(path, to)| (path.join("::"), to.join("::")))
            .collect();
        (paths, aliases)
    }

    #[test]
    fn a_shape_only_definition_upgraded_to_a_root_expands_once() {
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        // `1` asks for `2`'s shape, `2` for `3`'s, and `3` selects `2`
        // after `2` completed as a shape.
        fixture.units.insert(
            Unit::Shape(key(1)),
            vec![definition(1), request(2, Level::Shape)],
        );
        fixture.units.insert(
            Unit::Shape(key(2)),
            vec![
                definition(2),
                request(3, Level::Shape),
                request(1, Level::Shape),
            ],
        );
        fixture.units.insert(
            Unit::Shape(key(3)),
            vec![definition(3), request(2, Level::Selected)],
        );
        let extracted = Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Whole)
        .unwrap();
        assert_eq!(extracted.definitions.len(), 3);
        assert_eq!(spelled(&extracted).0.len(), 1);
        for unit in [
            Unit::Shape(key(1)),
            Unit::Shape(key(2)),
            Unit::Shape(key(3)),
            Unit::Implementations(hash(2)),
            Unit::Surface(hash(2)),
        ] {
            assert_eq!(fixture.asked.get(&unit), Some(&1), "{unit:?}");
        }
        assert!(!fixture.asked.contains_key(&Unit::Surface(hash(3))));
    }

    /// A crate a request that demands other crates names nothing of asks
    /// no unit: it gives its root's names and no definition, where a whole
    /// walk of it asks each unit its export reaches.
    #[test]
    fn a_crate_a_demanding_request_names_nothing_of_asks_no_unit() {
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        fixture.units.insert(
            Unit::Shape(key(1)),
            vec![definition(1), request(2, Level::Shape)],
        );
        fixture
            .units
            .insert(Unit::Shape(key(2)), vec![definition(2)]);
        let walk = |fixture: &mut Fixture, seed| {
            fixture.asked.clear();
            Engine::new(fixture, root(), vec!["fixture".to_owned()], String::new())
                .run(seed)
                .unwrap()
        };
        let whole = walk(&mut fixture, Seed::Whole);
        assert_eq!(whole.definitions.len(), 2);
        assert!(fixture.asked.contains_key(&Unit::Shape(key(2))));
        let named = walk(&mut fixture, Seed::of(&["other"], &[]));
        assert!(named.definitions.is_empty());
        assert!(fixture.asked.is_empty(), "{:?}", fixture.asked);
    }

    #[test]
    fn an_obligation_runs_only_where_selection_gives_it_work() {
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        fixture.units.insert(
            Unit::Shape(key(1)),
            vec![
                definition(1),
                Emission::Obligation {
                    key: "concrete".to_owned(),
                    class: Class::Concrete,
                },
                Emission::Obligation {
                    key: "inert".to_owned(),
                    class: Class::Inert,
                },
                Emission::Obligation {
                    key: "parameter".to_owned(),
                    class: Class::Parameter,
                },
                request(2, Level::Shape),
            ],
        );
        fixture.units.insert(
            Unit::Shape(key(2)),
            vec![
                definition(2),
                Emission::Obligation {
                    key: "unselected".to_owned(),
                    class: Class::Parameter,
                },
            ],
        );
        Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Whole)
        .unwrap();
        let asked = |key: &str| {
            fixture.asked.contains_key(&Unit::Obligation {
                key: key.to_owned(),
            })
        };
        assert!(asked("concrete"));
        assert!(asked("parameter"), "a selected root's parameter has work");
        assert!(!asked("inert"));
        assert!(!asked("unselected"), "a shape's parameter has none");
    }

    #[test]
    fn an_implementation_gathers_every_request_into_one_record() {
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        let implementation = hash(9);
        fixture.units.insert(
            Unit::Shape(key(1)),
            vec![
                definition(1),
                Emission::Implementation {
                    implementation,
                    owner: hash(1),
                    associated: Some("member".to_owned()),
                },
                Emission::Implementation {
                    implementation,
                    owner: hash(3),
                    associated: None,
                },
            ],
        );
        fixture.units.insert(
            Unit::Base(implementation),
            vec![Emission::Base {
                implementation: Some(Box::new(Implementation {
                    key: super::hex(&implementation),
                    id: id(9),
                    relevance: vec![id(4)],
                    trait_ref: raw(r#"{"kind":"inherent"}"#),
                    self_type: raw("null"),
                    safety: raw(r#""safe""#),
                    polarity: raw(r#""positive""#),
                    const_impl: false,
                    default_impl: false,
                    generics: raw("null"),
                    associated: Vec::new(),
                    span: raw("null"),
                    origin: raw(r#"{"kind":"source"}"#),
                })),
            }],
        );
        fixture.units.insert(
            Unit::Owner {
                implementation,
                owner: hash(1),
            },
            vec![Emission::Relevance { ids: vec![id(1)] }],
        );
        fixture.units.insert(
            Unit::Owner {
                implementation,
                owner: hash(3),
            },
            vec![Emission::Relevance {
                ids: vec![id(3), id(1)],
            }],
        );
        fixture.units.insert(
            Unit::Associated {
                implementation,
                obligation: "member".to_owned(),
            },
            vec![
                Emission::Relevance { ids: vec![id(5)] },
                Emission::Associated { ids: vec![id(6)] },
            ],
        );
        let extracted = Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Whole)
        .unwrap();
        assert_eq!(extracted.implementations.len(), 1);
        let record = &extracted.implementations[0];
        assert_eq!(record.relevance, [id(1), id(3), id(4), id(5)]);
        assert_eq!(record.associated, [id(6)]);
        assert_eq!(fixture.asked.get(&Unit::Base(implementation)), Some(&1));
    }

    #[test]
    fn a_replay_of_recorded_units_gives_the_same_body_and_misses_what_it_lacks() {
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        fixture.units.insert(
            Unit::Shape(key(1)),
            vec![definition(1), request(2, Level::Shape)],
        );
        fixture
            .units
            .insert(Unit::Shape(key(2)), vec![definition(2)]);
        let mut memo = Memo::default();
        let live = {
            let mut record = Record {
                live: &mut fixture,
                memo: &mut memo,
            };
            Engine::new(
                &mut record,
                root(),
                vec!["fixture".to_owned()],
                String::new(),
            )
            .run(Seed::Whole)
            .unwrap()
            .body()
            .unwrap()
        };
        let table = serde_json::to_vec(&memo.to_table(root()).unwrap()).unwrap();
        let memo = Memo::from_table(serde_json::from_slice(&table).unwrap()).unwrap();
        let replayed = Engine::new(
            &mut Replay(&memo),
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Whole)
        .unwrap()
        .body()
        .unwrap();
        assert_eq!(live, replayed);
        let partial = Memo {
            modules: memo.modules.clone(),
            ..Memo::default()
        };
        let missing = Engine::new(
            &mut Replay(&partial),
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Whole);
        assert!(matches!(missing, Err(Fault::Missing(_))));
    }

    /// A type `One` whose middle level gives its inherent names and one
    /// trait impl header, and whose inherent `new` is one impl's item,
    /// whose signature names `2` at `Selected`.
    fn middle_level() -> Fixture {
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        fixture.modules.get_mut(&hash(0)).unwrap()[0].landing = Some(Ok(super::Landing {
            requests: vec![(
                Request {
                    key: key(1),
                    owner: raw(r#"{"kind":"free"}"#),
                    level: Level::Selected,
                },
                None,
            )],
            next: super::Next::Nominal(hash(1)),
        }));
        fixture
            .units
            .insert(Unit::Shape(key(1)), vec![definition(1)]);
        fixture
            .units
            .insert(Unit::Shape(key(2)), vec![definition(2)]);
        let header = Emission::Implementation {
            implementation: hash(9),
            owner: hash(1),
            associated: Some("header".to_owned()),
        };
        fixture.units.insert(
            Unit::Headers(hash(1)),
            vec![
                Emission::Inherent {
                    names: vec!["new".to_owned(), "other".to_owned()],
                },
                header.clone(),
            ],
        );
        fixture.units.insert(
            Unit::Implementations(hash(1)),
            vec![
                Emission::Inherent {
                    names: vec!["new".to_owned(), "other".to_owned()],
                },
                header,
            ],
        );
        fixture.units.insert(
            Unit::InherentMember {
                owner: hash(1),
                name: "new".to_owned(),
            },
            vec![Emission::Implementation {
                implementation: hash(8),
                owner: hash(1),
                associated: Some("new".to_owned()),
            }],
        );
        for implementation in [hash(8), hash(9)] {
            fixture.units.insert(
                Unit::Base(implementation),
                vec![Emission::Base {
                    implementation: None,
                }],
            );
        }
        fixture.units.insert(
            Unit::Associated {
                implementation: hash(8),
                obligation: "new".to_owned(),
            },
            vec![request(2, Level::Selected)],
        );
        fixture
    }

    /// A middle-level `Type::name` reads the type's trait impl headers and
    /// its inherent items of that name alone, and what they ask for at
    /// `Selected` arrives at the middle level (D1127.1–2). The same path
    /// at `Selected` reads every inherent member, as before.
    #[test]
    fn a_middle_level_path_reads_headers_and_one_inherent_name() {
        let path = |level| Demanded {
            path: ["fixture", "One", "new"].map(str::to_owned).to_vec(),
            level,
        };
        let mut fixture = middle_level();
        let demand = [path(Level::Headers)];
        let extracted = Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Paths(&demand))
        .unwrap();
        assert_eq!(extracted.definitions.len(), 2);
        let asked = |fixture: &Fixture, unit: Unit| fixture.asked.get(&unit).copied();
        let member = || Unit::InherentMember {
            owner: hash(1),
            name: "new".to_owned(),
        };
        assert_eq!(asked(&fixture, Unit::Headers(hash(1))), Some(1));
        assert_eq!(asked(&fixture, member()), Some(1));
        assert_eq!(asked(&fixture, Unit::Headers(hash(2))), Some(1));
        for unit in [
            Unit::Implementations(hash(1)),
            Unit::Surface(hash(1)),
            Unit::Implementations(hash(2)),
            Unit::Surface(hash(2)),
        ] {
            assert_eq!(asked(&fixture, unit), None);
        }
        let mut fixture = middle_level();
        let demand = [path(Level::Selected)];
        Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Paths(&demand))
        .unwrap();
        assert_eq!(asked(&fixture, Unit::Implementations(hash(1))), Some(1));
        assert_eq!(asked(&fixture, Unit::Surface(hash(1))), Some(1));
        assert_eq!(asked(&fixture, Unit::Headers(hash(1))), None);
        assert_eq!(asked(&fixture, member()), None);
    }

    #[test]
    fn a_whole_crate_table_answers_a_later_named_demand() {
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        fixture.modules.get_mut(&hash(0)).unwrap()[0].landing = Some(Ok(super::Landing {
            requests: vec![(
                Request {
                    key: key(1),
                    owner: raw(r#"{"kind":"free"}"#),
                    level: Level::Selected,
                },
                None,
            )],
            next: super::Next::Nominal(hash(1)),
        }));
        fixture
            .units
            .insert(Unit::Shape(key(1)), vec![definition(1)]);
        let mut memo = Memo::default();
        Engine::new(
            &mut Record {
                live: &mut fixture,
                memo: &mut memo,
            },
            root(),
            vec!["original".to_owned()],
            String::new(),
        )
        .run(Seed::Whole)
        .unwrap();
        let memo = Memo::from_table(
            serde_json::from_slice(&serde_json::to_vec(&memo.to_table(root()).unwrap()).unwrap())
                .unwrap(),
        )
        .unwrap();
        let demand = vec![selected(&["renamed", "One"])];
        let replayed = Engine::new(
            &mut Replay(&memo),
            root(),
            vec!["renamed".to_owned()],
            String::new(),
        )
        .run(Seed::Paths(&demand))
        .unwrap()
        .body()
        .unwrap();
        let live = Engine::new(
            &mut fixture,
            root(),
            vec!["renamed".to_owned()],
            String::new(),
        )
        .run(Seed::Paths(&demand))
        .unwrap()
        .body()
        .unwrap();
        assert_eq!(replayed, live);
        let document: serde_json::Value = serde_json::from_slice(&replayed).unwrap();
        assert_eq!(document["definitions"].as_array().unwrap().len(), 1);
    }
    /// A whole table answers a path through the selected crate's own
    /// `$crate`, as a macro defined in it names it (#404).
    #[test]
    fn a_whole_table_answers_the_selected_crates_own_crate_root() {
        let own = format!("{}fixture_0123456789abcdef", super::CRATE_SEGMENT);
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        fixture.segments.insert(
            own.clone(),
            Segment {
                root: hash(0),
                krate: "0123456789abcdef".to_owned(),
            },
        );
        fixture
            .units
            .insert(Unit::Shape(key(1)), vec![definition(1)]);
        let whole = |fixture: &mut Fixture, own: Option<&str>| {
            let mut memo = Memo::default();
            let mut record = Record {
                live: fixture,
                memo: &mut memo,
            };
            let engine = Engine::new(
                &mut record,
                root(),
                vec!["fixture".to_owned()],
                String::new(),
            );
            match own {
                Some(own) => engine.own_segment(own.to_owned()),
                None => engine,
            }
            .run(Seed::Whole)
            .unwrap();
            memo
        };
        let demand = vec![selected(&["fixture", own.as_str(), "One"])];
        let replay = |memo: &Memo| {
            Engine::new(
                &mut Replay(memo),
                root(),
                vec!["fixture".to_owned()],
                String::new(),
            )
            .run(Seed::Paths(&demand))
            .map(|extracted| extracted.body().unwrap())
        };
        assert!(
            matches!(replay(&whole(&mut fixture, None)), Err(Fault::Missing(_))),
            "without the segment the table cannot answer the macro's path"
        );
        let replayed = replay(&whole(&mut fixture, Some(&own))).unwrap();
        let live = Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Paths(&demand))
        .unwrap()
        .body()
        .unwrap();
        assert_eq!(replayed, live);
    }
    /// A module that re-exports its ancestor, as `pub use super::*` in a
    /// child does, is walked once on each path, not until the depth bound:
    /// iced's whole walk reached one.
    #[test]
    fn a_module_that_reexports_its_ancestor_is_walked_once() {
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        let module = |name: &str, byte: u8, into: Hash| Child {
            name: name.to_owned(),
            landing: None,
            export: Some(ChildExport {
                binding: Binding::Nameable,
                variant: None,
                span: span(),
                reexports: Vec::new(),
                hops: Vec::new(),
                target: ChildTarget::Definition {
                    key: key(byte),
                    id: id(byte),
                    error: None,
                    request: Box::new(Ok((
                        Request {
                            key: key(byte),
                            owner: raw(r#"{"kind":"free"}"#),
                            level: Level::Shape,
                        },
                        None,
                    ))),
                    module: Some(Nested {
                        module: into,
                        foreign: false,
                        krate: None,
                    }),
                },
            }),
        };
        fixture
            .modules
            .get_mut(&hash(0))
            .unwrap()
            .push(module("inner", 5, hash(5)));
        fixture
            .modules
            .insert(hash(5), vec![module("outer", 0, hash(0))]);
        fixture
            .units
            .insert(Unit::Shape(key(1)), vec![definition(1)]);
        fixture
            .units
            .insert(Unit::Shape(key(5)), vec![definition(5)]);
        let extracted = Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Whole)
        .unwrap();
        let (paths, _) = spelled(&extracted);
        assert!(paths.contains(&"inner::outer".to_owned()), "{paths:?}");
        assert!(
            !paths
                .iter()
                .any(|path| path.starts_with("inner::outer::inner")),
            "{paths:?}"
        );
    }

    /// A chain of module re-exports names each item once, at the first path
    /// in path order that reaches its module, and each other path to a
    /// module is one alias of the path it is kept at (D1206).
    #[test]
    fn a_chain_of_module_reexports_names_each_item_once() {
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        let child = |name: &str, byte: u8, into: Option<Hash>| Child {
            name: name.to_owned(),
            landing: None,
            export: Some(ChildExport {
                binding: Binding::Nameable,
                variant: None,
                span: span(),
                reexports: Vec::new(),
                hops: Vec::new(),
                target: ChildTarget::Definition {
                    key: key(byte),
                    id: id(byte),
                    error: None,
                    request: Box::new(Ok((
                        Request {
                            key: key(byte),
                            owner: raw(r#"{"kind":"free"}"#),
                            level: Level::Shape,
                        },
                        None,
                    ))),
                    module: into.map(|module| Nested {
                        module,
                        foreign: false,
                        krate: None,
                    }),
                },
            }),
        };
        // `pub mod widget { pub use crate::core; }`, `pub use widget as
        // zeta;` and `core::deep::Thing`, with `zeta` walked first.
        fixture.modules.get_mut(&hash(0)).unwrap().extend([
            child("zeta", 6, Some(hash(6))),
            child("core", 5, Some(hash(5))),
            child("widget", 6, Some(hash(6))),
        ]);
        fixture
            .modules
            .insert(hash(6), vec![child("core", 5, Some(hash(5)))]);
        fixture
            .modules
            .insert(hash(5), vec![child("deep", 7, Some(hash(7)))]);
        fixture
            .modules
            .insert(hash(7), vec![child("Thing", 8, None)]);
        for byte in [1, 5, 6, 7, 8] {
            fixture
                .units
                .insert(Unit::Shape(key(byte)), vec![definition(byte)]);
        }
        let extracted = Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Whole)
        .unwrap();
        let (paths, modules) = spelled(&extracted);
        let things = paths
            .iter()
            .filter(|path| path.ends_with("::Thing"))
            .collect::<Vec<_>>();
        assert_eq!(things, ["core::deep::Thing"]);
        assert_eq!(
            modules,
            [
                ("widget::core".to_owned(), "core".to_owned()),
                ("zeta".to_owned(), "widget".to_owned()),
            ]
        );
    }

    /// A derive is a reachable macro path on a whole walk and on a demanded
    /// one, as a program demands serde's `Serialize` trait and names its
    /// derive of the same name.
    #[test]
    fn a_derive_macro_is_an_unsupported_macro_export_of_its_kind() {
        let demanded = vec![selected(&["fixture", "One"])];
        for demand in [Vec::new(), demanded] {
            derive_reachable(&demand);
        }
    }

    fn derive_reachable(demand: &[Demanded]) {
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        fixture.modules.get_mut(&hash(0)).unwrap()[0].landing = Some(Ok(super::Landing {
            requests: vec![(
                Request {
                    key: key(1),
                    owner: raw(r#"{"kind":"free"}"#),
                    level: Level::Selected,
                },
                None,
            )],
            next: super::Next::Nominal(hash(1)),
        }));
        fixture.modules.get_mut(&hash(0)).unwrap().push(Child {
            name: "Serialize".to_owned(),
            landing: None,
            export: Some(ChildExport {
                binding: Binding::Nameable,
                variant: None,
                span: span(),
                reexports: Vec::new(),
                // Through the proc-macro crate that defines it, which the
                // walk doesn't load, and through alloc, which registers as
                // serde's `__private::fmt::Debug` passes through it (#1710).
                hops: vec![
                    super::Crate {
                        sysroot: false,
                        crate_name: "fixture_derive".to_owned(),
                        stable_crate_id: "fedcba9876543210".to_owned(),
                        segment: format!("{}fixture_derive_fedcba9876543210", super::CRATE_SEGMENT),
                    },
                    super::Crate {
                        sysroot: true,
                        crate_name: "alloc".to_owned(),
                        stable_crate_id: "0123456789abcdef".to_owned(),
                        segment: format!("{}alloc_0123456789abcdef", super::CRATE_SEGMENT),
                    },
                ],
                target: ChildTarget::Derive,
            }),
        });
        fixture
            .units
            .insert(Unit::Shape(key(1)), vec![definition(1)]);
        let extracted = Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::of(demand, demand))
        .unwrap();
        let derive = extracted
            .bindings
            .iter()
            .find(|bound| bound.name == "Serialize" && !bound.passage)
            .unwrap_or_else(|| panic!("the derive is a reachable path for {demand:?}"));
        assert_eq!(derive.namespace, Namespace::Macro);
        assert!(matches!(
            &derive.target,
            super::ExportTarget::Unsupported { compiler_kind }
                if compiler_kind == super::DERIVE_MACRO
        ));
        assert!(
            extracted
                .crates
                .iter()
                .all(|krate| krate.crate_name != "fixture_derive"),
            "{:?}",
            extracted.crates
        );
        assert!(
            extracted
                .crates
                .iter()
                .any(|krate| krate.sysroot && krate.crate_name == "alloc"),
            "{:?}",
            extracted.crates
        );
    }

    /// A type a demanded item's signature names that no public path of the
    /// selected crate reaches, as `Widget::map`'s `Map` from a crate iced
    /// doesn't re-export: the demanded walk names it under the segment of
    /// its own crate, as a whole walk does, and nothing else of that crate.
    /// The walk for an alias's hidden target in the same crate, as iced's
    /// `Element` names iced_core's, names each path once with it.
    #[test]
    fn a_type_only_a_signature_names_is_named_under_its_crates_segment() {
        let core = format!("{}core_fedcba9876543210", super::CRATE_SEGMENT);
        let foreign = |byte: u8| Id {
            authority: Authority::Compiler {
                crate_name: "core".to_owned(),
                stable_crate_id: "fedcba9876543210".to_owned(),
            },
            def_path_hash: super::hex(&hash(byte)),
            namespace: Namespace::Type,
        };
        let export = |name: &str, byte: u8, id: Id, module: Option<Nested>| Child {
            name: name.to_owned(),
            landing: None,
            export: Some(ChildExport {
                binding: Binding::Nameable,
                variant: None,
                span: span(),
                reexports: Vec::new(),
                hops: Vec::new(),
                target: ChildTarget::Definition {
                    key: key(byte),
                    id,
                    error: None,
                    request: Box::new(Ok((
                        Request {
                            key: key(byte),
                            owner: raw(r#"{"kind":"free"}"#),
                            level: Level::Shape,
                        },
                        None,
                    ))),
                    module,
                },
            }),
        };
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        fixture.modules.get_mut(&hash(0)).unwrap()[0].landing = Some(Ok(super::Landing {
            requests: vec![(
                Request {
                    key: key(1),
                    owner: raw(r#"{"kind":"free"}"#),
                    level: Level::Selected,
                },
                None,
            )],
            next: super::Next::Nominal(hash(1)),
        }));
        // `One`'s signature names `Map` (2) and the alias `Element` (4),
        // whose target (5) `core` defines in its public `widget` module (8)
        // beside `Map` and `Other` (3), which nothing reaches.
        fixture.units.insert(
            Unit::Shape(key(1)),
            vec![
                definition(1),
                Emission::Register {
                    sysroot: false,
                    crate_name: "core".to_owned(),
                    stable_crate_id: "fedcba9876543210".to_owned(),
                    segment: format!("{}core_fedcba9876543210", super::CRATE_SEGMENT),
                },
                request(2, Level::Shape),
                request(4, Level::Shape),
                request(8, Level::Shape),
            ],
        );
        fixture
            .modules
            .get_mut(&hash(0))
            .unwrap()
            .push(export("Element", 4, id(4), None));
        fixture.units.insert(
            Unit::Shape(key(4)),
            vec![
                Emission::Definition {
                    key: key(4),
                    id: id(4),
                    value: raw(r#"{"name":4}"#),
                    alias: Some(super::AliasTarget {
                        target: key(5),
                        krate: "fedcba9876543210".to_owned(),
                        selected: false,
                        sysroot: false,
                        root: hash(7),
                        segment: core.clone(),
                    }),
                },
                request(5, Level::Shape),
            ],
        );
        for byte in [5, 8] {
            fixture.units.insert(
                Unit::Shape(key(byte)),
                vec![Emission::Definition {
                    key: key(byte),
                    id: foreign(byte),
                    value: raw(&format!(r#"{{"name":{byte}}}"#)),
                    alias: None,
                }],
            );
        }
        fixture.units.insert(
            Unit::Shape(key(2)),
            vec![Emission::Definition {
                key: key(2),
                id: foreign(2),
                value: raw(r#"{"name":2}"#),
                alias: None,
            }],
        );
        fixture.segments.insert(
            core.clone(),
            Segment {
                root: hash(7),
                krate: "fedcba9876543210".to_owned(),
            },
        );
        fixture.modules.insert(
            hash(7),
            vec![export(
                "widget",
                8,
                foreign(8),
                Some(Nested {
                    module: hash(8),
                    foreign: false,
                    krate: None,
                }),
            )],
        );
        fixture.modules.insert(
            hash(8),
            vec![
                export("Map", 2, foreign(2), None),
                export("Element", 5, foreign(5), None),
                export("Other", 3, foreign(3), None),
            ],
        );
        let demand = vec![selected(&["fixture", "One"])];
        let extracted = Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Paths(&demand))
        .unwrap();
        let (paths, _) = spelled(&extracted);
        assert!(paths.contains(&format!("{core}::widget::Map")), "{paths:?}");
        assert!(
            paths.contains(&format!("{core}::widget::Element")),
            "{paths:?}"
        );
        assert!(
            !paths.iter().any(|path| path.ends_with("Other")),
            "{paths:?}"
        );
        let mut unique = paths.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), paths.len(), "each path once: {paths:?}");
        assert!(!fixture.asked.contains_key(&Unit::Shape(key(3))));
    }

    /// A demanded walk names the selected crate's `pub use rand_core;` and
    /// the modules under it though it extracts nothing of that rand_core,
    /// while a signature registers another locked rand_core: each crate a
    /// binding names is registered, both versions alike, so the reader
    /// finds a unit for every id the bindings name.
    #[test]
    fn a_module_a_names_only_walk_passes_through_registers_its_crate() {
        let crate_of = |stable_crate_id: &str| super::Crate {
            sysroot: false,
            crate_name: "rand_core".to_owned(),
            stable_crate_id: stable_crate_id.to_owned(),
            segment: format!("{}rand_core_{stable_crate_id}", super::CRATE_SEGMENT),
        };
        let (reexported, signature) = (crate_of("00000000000000a1"), crate_of("00000000000000b2"));
        let module = |name: &str, byte: u8, foreign: bool| Child {
            name: name.to_owned(),
            landing: None,
            export: Some(ChildExport {
                binding: Binding::Nameable,
                variant: None,
                span: span(),
                reexports: Vec::new(),
                hops: Vec::new(),
                target: ChildTarget::Definition {
                    key: key(byte),
                    id: Id {
                        authority: Authority::Compiler {
                            crate_name: reexported.crate_name.clone(),
                            stable_crate_id: reexported.stable_crate_id.clone(),
                        },
                        def_path_hash: super::hex(&hash(byte)),
                        namespace: Namespace::Type,
                    },
                    error: None,
                    request: Box::new(Ok((
                        Request {
                            key: key(byte),
                            owner: raw(r#"{"kind":"free"}"#),
                            level: Level::Shape,
                        },
                        None,
                    ))),
                    module: Some(Nested {
                        module: hash(byte),
                        foreign,
                        krate: Some(Box::new(reexported.clone())),
                    }),
                },
            }),
        };
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        fixture.modules.get_mut(&hash(0)).unwrap()[0].landing = Some(Ok(super::Landing {
            requests: vec![(
                Request {
                    key: key(1),
                    owner: raw(r#"{"kind":"free"}"#),
                    level: Level::Selected,
                },
                None,
            )],
            next: super::Next::Other,
        }));
        fixture
            .modules
            .get_mut(&hash(0))
            .unwrap()
            .push(module("rand_core", 6, true));
        fixture
            .modules
            .insert(hash(6), vec![module("block", 7, false)]);
        fixture.units.insert(
            Unit::Shape(key(1)),
            vec![
                definition(1),
                Emission::Register {
                    sysroot: signature.sysroot,
                    crate_name: signature.crate_name.clone(),
                    stable_crate_id: signature.stable_crate_id.clone(),
                    segment: signature.segment.clone(),
                },
            ],
        );
        let demand = vec![selected(&["fixture", "One"])];
        let extracted = Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Paths(&demand))
        .unwrap();
        assert!(!fixture.asked.contains_key(&Unit::Shape(key(6))));
        let registered = |krate: &super::Crate| extracted.crates.contains(krate);
        assert!(registered(&reexported), "{:?}", extracted.crates);
        assert!(registered(&signature), "{:?}", extracted.crates);
        for bound in &extracted.bindings {
            let super::ExportTarget::Definition { id } = &bound.target else {
                continue;
            };
            let Authority::Compiler {
                crate_name,
                stable_crate_id,
            } = &id.authority;
            assert!(
                *stable_crate_id == root().krate
                    || extracted.crates.iter().any(|krate| {
                        krate.crate_name == *crate_name && krate.stable_crate_id == *stable_crate_id
                    }),
                "a binding names the unregistered {crate_name} {stable_crate_id}"
            );
        }
    }

    /// A module of another crate the selected crate's walk reaches first,
    /// as iced's `widget` globs `iced_widget`'s modules, is reached again
    /// from that crate's root under its segment, so the crate's own table
    /// holds what it defines (D1211.2).
    #[test]
    fn another_crates_module_a_walk_reaches_is_reached_from_its_own_root() {
        let widget = super::Crate {
            sysroot: false,
            crate_name: "iced_widget".to_owned(),
            stable_crate_id: "00000000000000a3".to_owned(),
            segment: format!(
                "{}iced_widget__0_14_0_00000000000000a3",
                super::CRATE_SEGMENT
            ),
        };
        let module = |name: &str, byte: u8| Child {
            name: name.to_owned(),
            landing: None,
            export: Some(ChildExport {
                binding: Binding::Nameable,
                variant: None,
                span: span(),
                reexports: Vec::new(),
                hops: Vec::new(),
                target: ChildTarget::Definition {
                    key: key(byte),
                    id: Id {
                        authority: Authority::Compiler {
                            crate_name: widget.crate_name.clone(),
                            stable_crate_id: widget.stable_crate_id.clone(),
                        },
                        def_path_hash: super::hex(&hash(byte)),
                        namespace: Namespace::Type,
                    },
                    error: None,
                    request: Box::new(Ok((
                        Request {
                            key: key(byte),
                            owner: raw(r#"{"kind":"free"}"#),
                            level: Level::Shape,
                        },
                        None,
                    ))),
                    module: Some(Nested {
                        module: hash(byte),
                        foreign: false,
                        krate: Some(Box::new(widget.clone())),
                    }),
                },
            }),
        };
        let mut fixture = Fixture::default();
        exporting(&mut fixture);
        fixture
            .modules
            .get_mut(&hash(0))
            .unwrap()
            .push(module("widget", 6));
        fixture.modules.insert(hash(5), vec![module("button", 6)]);
        fixture.segments.insert(
            widget.segment.clone(),
            super::Segment {
                root: hash(5),
                krate: widget.stable_crate_id.clone(),
            },
        );
        fixture.units.insert(
            Unit::Shape(key(1)),
            vec![
                definition(1),
                Emission::Register {
                    sysroot: false,
                    crate_name: widget.crate_name.clone(),
                    stable_crate_id: widget.stable_crate_id.clone(),
                    segment: widget.segment.clone(),
                },
            ],
        );
        let demand = vec![selected(&["fixture", "One"])];
        let extracted = Engine::new(
            &mut fixture,
            root(),
            vec!["fixture".to_owned()],
            String::new(),
        )
        .run(Seed::Paths(&demand))
        .unwrap();
        assert!(
            extracted
                .roots
                .iter()
                .any(|root| root.module == super::hex(&hash(5))
                    && root.path == [widget.segment.clone()]),
            "{:?}",
            extracted.roots
        );
        assert!(extracted.bindings.iter().any(|bound| {
            bound.module == super::hex(&hash(5))
                && bound.name == "button"
                && bound.opens.as_deref() == Some(super::hex(&hash(6)).as_str())
        }));
    }
}
