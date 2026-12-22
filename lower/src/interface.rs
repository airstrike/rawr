//! What each source's lowering reads of the program (#1646, #1718): what
//! every source's reads, and the declarations its own text reaches by
//! name.
//!
//! A source's lowering never reads another source's function and method
//! bodies, their inert attributes, or where that source writes its
//! declarations. It reads a declaration of another source only through a
//! name: a path, a method, a type a signature or a field names, or an impl
//! of such a type or trait. An impl is reached by its type's and its
//! trait's names, not its methods': a source calls a method on a value of
//! a type it reaches, so it reaches the impl through the type (#1725).
//!
//! So each declaration, an item with what the program resolved of it, is
//! digested on its own, its places counted in its own tokens
//! (`Places::between`) and its item and method ids left unnumbered
//! (`item::unnumbered`): the lowering's generated names never hold them.
//! A facade's proof is written as its root (`Fingerprint::rooted`): what a
//! source reads of a facade is its entries, below. A source reads each
//! declaration that declares a name its text writes, then each declaring
//! a name one of those writes, and so on.
//! A name that no declaration declares reaches the one a later save adds.
//! An impl of a type parameter (`impl<T> Trait for T`) is every source's.
//!
//! A name reaches only the declarations it can name (#1886, `Scopes`): a
//! name a source writes alone names its own module's items, what its
//! `use`s import and what its glob `use`s bring in; one below a path
//! names what the path's first name leads to. So a widget's own `State`
//! never reaches a screen's, and a field the screen's gains keeps the
//! widget's key. A path through `crate`, `self`, `super`, a module or a
//! name the source doesn't know may lead to any module's; one through a
//! crate of the extern prelude reaches only what any name reaches: an
//! impl of another module's or a crate's type, a `macro_rules!`, a
//! mirror. A facade entry whose paths are in one source's module is that
//! source's.
//!
//! Each `macro_rules!` definition is one more declaration, reached by its
//! name, as a call writes it, and digested by its own tokens' places, so a
//! declaration a save adds above it keeps every other source's key
//! (#1730). What every lookup reads stays every source's: the recursion
//! limit, which bounds each expansion, and which module each source is a
//! child of, which each lookup walks up.
//!
//! A source reads the native surface the same way (#1725). Each entry of
//! the facades of the program's own crate and of each path crate, which a
//! save to the program or to a crate of the project changes, is one more
//! declaration, reached by its names (`host::outline::Outline`), so an edit
//! to a path crate lowers again only the sources that name what changed
//! (#1735). A registry crate's facade is every source's, by its proof: it
//! doesn't change while the project runs. Each marked type the runner
//! holds as its mirror (`Program::mirrors`) is one more declaration too,
//! reached by its name, so a new pub struct native code sees reaches only
//! the sources that name it (#1740). So a new runner's start lowers again
//! only the sources that name what changed, as a save in the running one
//! does.
//!
//! What an interface makes is kept for the next (`Remembered`): each
//! text's outline, by the text and its bodies, each item's and each
//! instance's digest, by what it is written from (`Item::key`), and the
//! walks over the declarations, by everything a walk reads
//! (`Declarations::key`). A runner keeps them on disk as well, so a
//! respawned runner whose program the exiting runner compiled lexes no
//! source, digests no item or instance and walks no declaration again
//! (#1898, #1899, #1755).
//!
//! A compile's first interface keeps what the last one read of each source
//! whose resolution stamp (`Program::resolution`) and text are as they
//! were (`Earlier`): its items' digests while what the program holds of
//! each is as it was, what the program resolved of its names, and its
//! walk while the walk asked no name whose declarations moved. So a save
//! that edits one body digests and walks that source alone, and one that
//! binds another name walks the sources that write it (#2698).

use super::disk::{self, Disk};
use super::instances;
use super::memo::Memo;
use super::models::Models;
use super::parts::{Input, Parts};
use rawr_resolve::{item, Program};
use rawr_runtime::host::outline;
use rawr_runtime::program::source;
use rawr_runtime::resolved;
use rawr_runtime::tokenizer::Token;
use rawr_runtime::types::position::Places;
use rawr_runtime::{Engine, ImmutableString, Position, Span};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// What each source's lowering reads of the program, the other sources'
/// bodies aside.
#[derive(PartialEq)]
#[cfg_attr(any(test, feature = "test-fixtures"), derive(Debug))]
pub(super) struct Interface {
    /// What every source's lowering reads, by its named inputs (D1167.1).
    every: Parts,
    /// What reveal's reading of every body reads.
    every_revealed: Parts,
    /// What each source's lowering reads, `every` among it.
    sources: BTreeMap<source::Id, Parts>,
    /// What reveal's reading of each source's bodies reads, `every` among
    /// it, but for the instance each body's calls take, which a reading's
    /// key writes body by body (`Calls`), and the private fields of
    /// another module's struct, which its bodies can't name
    /// (`Declaration::outside`).
    revealed: BTreeMap<source::Id, Parts>,
    /// What a demand read of each crate-source module's templates reads of
    /// the crate-source modules, `every_revealed` among it (`opened`).
    opened: BTreeMap<source::Id, Parts>,
    /// Each name a program type has, the crate-source modules' aside, with
    /// what reveal reads of the declarations of that name, the type and
    /// its impls among them (`types`).
    types: BTreeMap<Box<str>, Typed>,
    /// What each instance of a crate-source module's template reads of the
    /// program's types its types name, by the instance's key (`instance`).
    instances: BTreeMap<rawr_runtime::item::Key, [u8; 32]>,
    /// What each function of a crate-source module reads, by its number
    /// (`Scoped`).
    items: Box<[ItemParts]>,
    /// Each declaration each source's lowering reaches (`reached`).
    reads: rawr_runtime::Shared<Reads>,
}

/// What one function of a crate-source module reads of the program and of
/// its module (`Interface::items`), as a source's reads are.
#[derive(PartialEq)]
#[cfg_attr(any(test, feature = "test-fixtures"), derive(Debug))]
struct ItemParts {
    /// Its item's text outside its own body and its impl's or trait's
    /// other functions.
    outline: [u8; 32],
    lowering: Parts,
    revealed: Parts,
    opened: Parts,
}

/// Where a kept result reads its text and its names from
/// (`Interface::site`): a whole source, or one function or method of a
/// crate-source module, which reads its own item's text and what its own
/// names reach, so a growth round that makes the module with more items
/// keeps it (#2698).
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum Site {
    Source(source::Id),
    /// The function by its number among the crate-source modules'
    /// (`Scoped`).
    Item(usize),
}

/// What a source's lowering reads of each declaration its names reach
/// (`Interface::reached`): each declaration's digests as a lowering reads
/// it, seen and from outside its module, with what a miss calls it, by
/// its number, and each source's walk.
struct Reads {
    declarations: Box<[Readable]>,
    walked: Walked,
    /// Each function of a crate-source module by its source and its
    /// body, with its number (`Site::Item`).
    places: BTreeMap<(source::Id, Span), usize>,
    /// Each walk's lookups as each reader reads them, made once asked.
    lists: Lists,
    /// Each declaration's place in the order a build of the whole program
    /// numbers them, by its number (`Layout::ranks`).
    ranks: Arc<[usize]>,
}

/// Two reads are equal when each declaration and each walk is, in the
/// order a build of the whole program numbers the declarations: a base a
/// round extended numbers what the round added last (`Layout`).
impl PartialEq for Reads {
    fn eq(&self, other: &Self) -> bool {
        self.places == other.places
            && self.ranked().eq(other.ranked())
            && self.walked.asked == other.walked.asked
            && self.ranked_walks() == other.ranked_walks()
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
impl std::fmt::Debug for Reads {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Reads")
            .field("declarations", &self.ranked().collect::<Vec<_>>())
            .field("walks", &self.ranked_walks())
            .field("asked", &self.walked.asked)
            .field("places", &self.places)
            .finish()
    }
}

impl Reads {
    /// Each declaration, by its rank (`Layout::ranks`).
    fn ranked(&self) -> impl Iterator<Item = &Readable> {
        let mut order = (0..self.ranks.len()).collect::<Vec<_>>();
        order.sort_unstable_by_key(|index| self.ranks[*index]);
        order.into_iter().map(|index| &self.declarations[index])
    }

    /// Each walk, the sources' then the functions', each declaration it
    /// reached by its rank, in order.
    fn ranked_walks(&self) -> Vec<[Vec<u64>; 2]> {
        let ranked = |reached: &Reached| {
            let mut entries = reached
                .0
                .iter()
                .map(|entry| {
                    let (index, unseen) = Reached::split(*entry);
                    Reached::entry(self.ranks[index], unseen)
                })
                .collect::<Vec<_>>();
            entries.sort_unstable();
            entries
        };
        let walks = self.walked.sources.iter().chain(&self.walked.items);
        walks
            .map(|(lowering, reveal)| [ranked(lowering), ranked(reveal)])
            .collect()
    }
}

/// Each walk's lookups for each reader (`Interface::reached_at`), made
/// the first time one is asked and shared from then on: by each reveal
/// pass and round, the lowering session, its kept bodies and the writer
/// (#2698). A list is what its walk and its declarations' digests make,
/// so a round that keeps both keeps it (`Lists::carried`).
#[derive(Default)]
struct Lists {
    /// By each source's index.
    sources: Box<[WalkLists]>,
    /// By each crate-source module's function's number.
    items: Box<[WalkLists]>,
}

/// One walk's list for each reader, by `Reader::slot` (`Lists`).
type WalkLists = [OnceLock<Lookups>; 2];

impl Lists {
    /// No list yet of each walk of `walked`.
    fn new(walked: &Walks) -> Self {
        let empty = |count: usize| {
            std::iter::repeat_with(Default::default)
                .take(count)
                .collect()
        };
        Self {
            sources: empty(walked.sources.len()),
            items: empty(walked.items.len()),
        }
    }

    /// The lists of `walked`'s walks, each of a walk `followed` says
    /// keeps one of these lists' walks that reaches no declaration
    /// `changed` marks the list that walk made: its walk and the digests
    /// of what it reaches are as they were.
    fn carried(&self, followed: &Followed<'_>, walked: &Walks, changed: &Changed) -> Self {
        let carried = Self::new(walked);
        let now = carried.sources.iter().chain(&carried.items).enumerate();
        for (number, now) in now {
            let Some((from, (lowering, reveal))) = followed.kept(number) else {
                continue;
            };
            let Some(was) = self.walk(from) else {
                continue;
            };
            for (reader, walk) in [(Reader::Lowering, lowering), (Reader::Reveal, reveal)] {
                let slot = reader.slot();
                if let Some(list) = was[slot].get()
                    && !changed.reached_by(walk)
                {
                    let _ = now[slot].set(list.clone());
                }
            }
        }
        carried
    }

    /// The lists of the walk `number`, among the sources' then the
    /// functions'.
    fn walk(&self, number: usize) -> Option<&WalkLists> {
        match number.checked_sub(self.sources.len()) {
            None => self.sources.get(number),
            Some(item) => self.items.get(item),
        }
    }
}

impl Reads {
    /// Each list of `walked`'s walks that these reads, the last
    /// interface's, made of a walk it keeps whose declarations read as
    /// `declarations`, those of `walked` now, read them (#2698).
    /// `followed` says which walk each keeps; `None` when `walked` is these
    /// reads' walks, each declaration where it was.
    fn lists(
        &self,
        walked: &Walked,
        followed: Option<&Followed<'_>>,
        declarations: &[Readable],
    ) -> Lists {
        let same;
        let followed = match followed {
            Some(followed) => followed,
            None if self.declarations.len() == declarations.len() => {
                same = Followed::same(walked, declarations.len());
                &same
            }
            None => return Lists::new(walked),
        };
        if !rawr_runtime::Shared::ptr_eq(&self.walked, followed.was) {
            return Lists::new(walked);
        }
        let changed = followed.changed(self.declarations.len(), |then, now| {
            !declarations
                .get(now)
                .is_some_and(|now| self.declarations[then].reads_as(now))
        });
        self.lists.carried(followed, walked, &changed)
    }
}

#[cfg(any(test, feature = "test-fixtures"))]
impl std::fmt::Debug for Lists {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("Lists")
    }
}

/// One declaration as a lowering reads it (`Reads`).
#[derive(PartialEq)]
#[cfg_attr(any(test, feature = "test-fixtures"), derive(Debug))]
struct Readable {
    /// Its digest as a lowering in its module or below reads it.
    lowering: [u8; 32],
    /// As a lowering outside its module reads it, when that is another.
    lowered: Option<[u8; 32]>,
    /// As reveal's reading of a body outside its module reads it, when
    /// that is another.
    outside: Option<[u8; 32]>,
    /// What a miss calls it (`Lookup`), shared by each lookup of it.
    label: Arc<str>,
}

impl Readable {
    /// A lookup of it reads as one of `other` does.
    fn reads_as(&self, other: &Self) -> bool {
        (self.lowering, self.lowered, self.outside)
            == (other.lowering, other.lowered, other.outside)
            && self.label == other.label
    }
}

/// A lookup a lowering's names made, with its answer: a declaration they
/// reached, by its digest as the lowering read it, and what a miss calls
/// it (D1167.2).
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub(super) struct Lookup {
    digest: [u8; 32],
    label: Arc<str>,
}

impl Lookup {
    /// The declaration `label` read at `digest`.
    #[cfg(test)]
    pub(super) fn new(digest: [u8; 32], label: &str) -> Self {
        Self {
            digest,
            label: label.into(),
        }
    }

    /// What first differs between `kept`, the declarations a kept lowering
    /// read, and `now`, those its source's names reach now: a declaration
    /// it read that changed or is gone, or one it reaches now that it
    /// didn't; `None` when it reads each as it did.
    pub(super) fn changed(kept: &[Self], now: &[Self]) -> Option<String> {
        // One list shared is read the same.
        if std::ptr::eq(kept, now) {
            return None;
        }
        let same = kept.len() == now.len()
            && kept
                .iter()
                .zip(now)
                .all(|(kept, now)| kept.digest == now.digest);
        if same {
            return None;
        }
        let digests = |reads: &[Self]| reads.iter().map(|read| read.digest).collect::<HashSet<_>>();
        let (kept_digests, now_digests) = (digests(kept), digests(now));
        Some(
            match kept.iter().find(|read| !now_digests.contains(&read.digest)) {
                Some(read) => format!("the declaration {} it reads", read.label),
                None => now
                    .iter()
                    .find(|read| !kept_digests.contains(&read.digest))
                    .map_or_else(
                        || "how many of a declaration it reads".to_owned(),
                        |read| format!("the declaration {} it now reaches", read.label),
                    ),
            },
        )
    }
}

/// The declarations a result's names reached, each as it read them
/// (`Lookup`), with the digest of them all together. Two are read alike
/// when their digests are, which a kept result's validity compares once
/// rather than declaration by declaration. A file holds the digest
/// alone, so a key's file decodes in what its own results hold, never a
/// list of the declarations a source's names reach; the list is kept in
/// a file of its own, which a miss reads to name what differs (#2698).
#[derive(Clone)]
pub(super) struct Lookups {
    digest: [u8; 32],
    /// The declarations, `None` for lookups a file held.
    list: Option<Arc<[Lookup]>>,
}

impl Lookups {
    /// `list`, in the order of its digests, with their digest together.
    pub(super) fn new(list: Arc<[Lookup]>) -> Self {
        let mut digest = Sha256::new();
        digest.update(b"rawr.lookups/v1");
        for lookup in &*list {
            digest.update(lookup.digest);
        }
        Self {
            digest: digest.finalize().into(),
            list: Some(list),
        }
    }

    /// The digest of the declarations together, which names their file.
    pub(super) const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }

    /// The declarations, when these lookups hold them rather than a file.
    pub(super) fn list(&self) -> Option<&Arc<[Lookup]>> {
        self.list.as_ref()
    }

    /// These lookups as a file held them, read again with `list`, the
    /// declarations its file of them holds.
    pub(super) fn listed(&self, list: Arc<[Lookup]>) -> Self {
        Self {
            digest: self.digest,
            list: Some(list),
        }
    }

    /// Whether `other` reads each declaration as these do, and no other.
    pub(super) fn same(&self, other: &Self) -> bool {
        self.digest == other.digest
    }

    /// Whether `now` reaches each declaration these reached as these read
    /// it, beside any these didn't reach: what a reveal's later round
    /// reaches once its pieces joined, which an earlier round's reading
    /// read none of, since a piece declares a template by its key alone
    /// and its imports reach no earlier source (D1187.4). Lookups whose
    /// declarations a file holds are within only lookups they're the same
    /// as.
    pub(super) fn within(&self, now: &Self) -> bool {
        if self.same(now) {
            return true;
        }
        let (Some(kept), Some(now)) = (&self.list, &now.list) else {
            return false;
        };
        // Each list is in the order of its digests.
        let mut now = now.iter().map(|lookup| lookup.digest).peekable();
        kept.iter().all(|read| {
            while now.next_if(|digest| *digest < read.digest).is_some() {}
            now.next_if_eq(&read.digest).is_some()
        })
    }

    /// What first differs between these, the declarations a kept result
    /// read, and `now`, those its names reach now (`Lookup::changed`);
    /// `None` when it reads each as it did. Lookups whose declarations
    /// no file kept name them all together.
    pub(super) fn changed(&self, now: &Self) -> Option<String> {
        if self.same(now) {
            return None;
        }
        match (&self.list, &now.list) {
            (Some(kept), Some(now)) => Lookup::changed(kept, now),
            _ => Some("the declarations its names reach".to_owned()),
        }
    }
}

impl Default for Lookups {
    fn default() -> Self {
        Self::new(Arc::default())
    }
}

/// Lookups are equal when they read each declaration alike (`same`).
impl PartialEq for Lookups {
    fn eq(&self, other: &Self) -> bool {
        self.same(other)
    }
}

impl Eq for Lookups {}

impl std::fmt::Debug for Lookups {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Lookups")
            .field("digest", &self.digest)
            .field("list", &self.list)
            .finish()
    }
}

/// Lookups are written as their digest alone.
impl serde::Serialize for Lookups {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.digest.serialize(serializer)
    }
}

impl<'de> serde::Deserialize<'de> for Lookups {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            digest: <[u8; 32]>::deserialize(deserializer)?,
            list: None,
        })
    }
}

impl Interface {
    /// What `source`'s lowering reads of the program. A crate-source
    /// module's reads none of the program's own declarations but those of
    /// the program's types its templates are instanced at, whose bodies it
    /// lowers (D1167.2).
    pub(super) fn of(&self, source: source::Id) -> &Parts {
        self.sources.get(&source).unwrap_or(&self.every)
    }

    /// What `source`'s lowering reads of the program beside the
    /// declarations its names reach, which it reads one by one
    /// (`reached`, D1167.2).
    pub(super) fn lowering(&self, source: source::Id) -> Parts {
        self.of(source)
            .without(Input::ProgramDeclarations)
            .without(Input::CrateSourceDeclarations)
            .without(Input::NativeDeclarations)
            .without(Input::StdTraitDeclarations)
    }

    /// Each declaration `source`'s lowering reaches by name, as it reads
    /// it, in the order of their digests (D1167.2).
    pub(super) fn reached(&self, source: source::Id) -> Lookups {
        self.lookups(Site::Source(source), Reader::Lowering)
    }

    /// Each declaration `site`'s walk for `reader` reached, as `reader`
    /// reads it (`Declarations::read`), in the order of their digests:
    /// made once, and shared by each that asks for it (`Lists`).
    fn lookups(&self, site: Site, reader: Reader) -> Lookups {
        let (walks, lists) = match site {
            Site::Source(source) => (
                self.reads.walked.sources.get(source.index()),
                self.reads.lists.sources.get(source.index()),
            ),
            Site::Item(item) => (
                self.reads.walked.items.get(item),
                self.reads.lists.items.get(item),
            ),
        };
        let make = || self.walk_lookups(walks, reader);
        match lists {
            Some(lists) => lists[reader.slot()].get_or_init(make).clone(),
            None => make(),
        }
    }

    /// Make the lists reveal's readings at `sites` read
    /// (`Self::revealed_reached_at`) that no reading asked for yet, beside
    /// one another.
    pub(super) fn list_revealed(&self, sites: impl IntoIterator<Item = Site>) {
        let unlisted = sites
            .into_iter()
            .filter(|site| {
                let lists = match site {
                    Site::Source(source) => self.reads.lists.sources.get(source.index()),
                    Site::Item(item) => self.reads.lists.items.get(*item),
                };
                lists.is_some_and(|lists| lists[Reader::Reveal.slot()].get().is_none())
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        super::wave::each(&unlisted, |site| {
            self.lookups(*site, Reader::Reveal);
        });
    }

    /// Each declaration `walks`, a source's or an item's, reached for
    /// `reader`, as `reader` reads it, in the order of their digests.
    fn walk_lookups(&self, walks: Option<&(Reached, Reached)>, reader: Reader) -> Lookups {
        let Some((lowering, reveal)) = walks else {
            return Lookups::default();
        };
        let walk = match reader {
            Reader::Lowering => lowering,
            Reader::Reveal => reveal,
        };
        let mut reached = walk
            .0
            .iter()
            .map(|entry| {
                let (index, unseen) = Reached::split(*entry);
                let read = &self.reads.declarations[index];
                let other = match reader {
                    Reader::Lowering => read.lowered,
                    Reader::Reveal => read.outside,
                };
                Lookup {
                    digest: other.filter(|_| unseen).unwrap_or(read.lowering),
                    label: Arc::clone(&read.label),
                }
            })
            .collect::<Vec<_>>();
        reached.sort_by_key(|reach| reach.digest);
        Lookups::new(reached.into())
    }

    /// What reveal's reading of a body of `source` reads of the program
    /// beside the declarations its names reach, which it reads one by one
    /// (`revealed_reached_at`, D1167.2), and the instances its calls take.
    pub(super) fn revealing(&self, source: source::Id) -> Parts {
        self.revealed(source)
            .without(Input::ProgramDeclarations)
            .without(Input::CrateSourceDeclarations)
            .without(Input::NativeDeclarations)
            .without(Input::StdTraitDeclarations)
    }

    /// What reveal's reading of a body of `source` reads of the program,
    /// but for the instances its calls take (`Calls`). A crate-source
    /// module's reads none of the program's own declarations: a crate's
    /// text names its own modules alone, and a reading of an instance
    /// reads the program's types its types name (`instance`, D1167.2).
    pub(super) fn revealed(&self, source: source::Id) -> &Parts {
        self.revealed.get(&source).unwrap_or(&self.every_revealed)
    }

    /// What a demand read of a template of the crate-source module
    /// `source` reads of the program, as `revealed` but for the entries of
    /// its crates' facades: a demand read reads the program's types among
    /// its own fixed types alone (D1166.3).
    pub(super) fn opened(&self, source: source::Id) -> &Parts {
        self.opened
            .get(&source)
            .unwrap_or_else(|| self.revealed(source))
    }

    /// What a reading of the instance `key` of a crate-source module's
    /// template reads of the program's types its types name: their
    /// declarations and impls, as its body reads them (`Through`). `None`
    /// for any other body, and for an instance whose types name none.
    pub(super) fn instance(&self, key: &rawr_runtime::item::Key) -> Option<[u8; 32]> {
        self.instances.get(key).copied()
    }

    /// What reveal reads of the declarations of the program type's name
    /// `name`: the type's, and its impls', as a body reads it `through`
    /// (D1188.3). `None` for a name no program type has.
    pub(super) fn types(&self, name: &str, through: Through) -> Option<[u8; 32]> {
        self.types.get(name).map(|typed| typed.read(through))
    }

    /// Where a result of the body at `body` in `source` reads from: the
    /// body's function, when it is one of a crate-source module, else the
    /// whole source.
    pub(super) fn site(&self, source: source::Id, body: Span) -> Site {
        self.reads
            .places
            .get(&(source, body))
            .map_or(Site::Source(source), |item| Site::Item(*item))
    }

    /// The text of a function of a crate-source module outside its own
    /// body and its impl's or trait's other functions: what its results
    /// read of its module in place of the module's text. `None` for a
    /// whole source.
    pub(super) fn outline(&self, site: Site) -> Option<[u8; 32]> {
        match site {
            Site::Source(_) => None,
            Site::Item(item) => self.items.get(item).map(|item| item.outline),
        }
    }

    /// [`Self::lowering`] of `place`.
    pub(super) fn lowering_at(&self, site: Site) -> Parts {
        match site {
            Site::Source(source) => self.lowering(source),
            Site::Item(item) => self.items.get(item).map_or_else(Parts::new, |item| {
                item.lowering
                    .without(Input::ProgramDeclarations)
                    .without(Input::CrateSourceDeclarations)
                    .without(Input::NativeDeclarations)
                    .without(Input::StdTraitDeclarations)
            }),
        }
    }

    /// [`Self::revealing`] of `place`.
    pub(super) fn revealing_at(&self, site: Site) -> Parts {
        match site {
            Site::Source(source) => self.revealing(source),
            Site::Item(item) => self.items.get(item).map_or_else(Parts::new, |item| {
                item.revealed
                    .without(Input::ProgramDeclarations)
                    .without(Input::CrateSourceDeclarations)
                    .without(Input::NativeDeclarations)
                    .without(Input::StdTraitDeclarations)
            }),
        }
    }

    /// [`Self::opened`] of `place`.
    pub(super) fn opened_at(&self, site: Site) -> &Parts {
        match site {
            Site::Source(source) => self.opened(source),
            Site::Item(item) => self
                .items
                .get(item)
                .map_or(&self.every_revealed, |item| &item.opened),
        }
    }

    /// [`Self::reached`] of `place`.
    pub(super) fn reached_at(&self, site: Site) -> Lookups {
        self.lookups(site, Reader::Lowering)
    }

    /// Each declaration the names of `site`'s bodies reach, as reveal's
    /// reading of a body reads them, in the order of their digests
    /// (D1167.2).
    pub(super) fn revealed_reached_at(&self, site: Site) -> Lookups {
        self.lookups(site, Reader::Reveal)
    }

    /// Each walk's lookups for each reader, the sources' walks then the
    /// functions': made now, so a later interface keeps those that hold
    /// (`Reads::lists`).
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn listed(&self) -> Vec<[Lookups; 2]> {
        let walked = &self.reads.walked;
        let sources =
            (0..walked.sources.len()).map(|index| Site::Source(source::Id::from_index(index)));
        let items = (0..walked.items.len()).map(Site::Item);
        sources
            .chain(items)
            .map(|site| [self.reached_at(site), self.revealed_reached_at(site)])
            .collect()
    }

    /// What each source's lowering reads of `program`; `None` when it
    /// can't be written. `remembered` keeps what it makes for the next
    /// interface, and `disk`, a runner's, for the next runner's. A
    /// facade's proof is what every source reads of another crate's
    /// facade, and of the program's own, its entries a name reaches: each
    /// is written as its root. `carrier` is the identity of the native
    /// carrier the program compiles against, `None` for a check's. A
    /// compile keeps its `Base` across its rounds and passes instead
    /// (`kept::interface`).
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn new(
        engine: &Engine,
        program: &Program,
        models: &Models,
        remembered: &mut Remembered,
        disk: Option<&mut Disk>,
        native: &Native,
        carrier: Option<[u8; 32]>,
    ) -> Option<Self> {
        Base::new(engine, program, models, remembered, disk, native, carrier)?
            .finish(program, &models.instances)
    }
}

/// What an interface reads of a program that its reveal's rounds keep as it
/// is: each source's walks over the declarations, what they read of them,
/// and what every source reads, but for the calls the rounds' bodies make
/// and the instances they add (#2698). A round that adds only instances
/// finishes its interface from it ([`Self::finish`]) rather than building
/// it again: an instance's name, `{template}#{suffix}`, is one no text
/// writes, so no walk reaches an instance's declaration, and a template's
/// declaration writes its key alone, its instances aside (`write_held`).
pub(super) struct Base {
    /// What every source reads, up to the calls of no program body.
    compiler: Parts,
    /// What a call of no program body resolved (`own`).
    unowned: [u8; 32],
    /// What every source reads of the declarations no name reaches.
    everywhere: [u8; 32],
    /// Each source's reads, by its index (`Read`).
    sources: Vec<Read>,
    /// Each crate-source module's function's reads, by its number
    /// (`Scoped`), with its outline.
    items: Vec<(Read, [u8; 32])>,
    /// The crate-source modules.
    opened: HashSet<source::Id>,
    /// What reveal reads of each program type's declarations (`types`).
    types: BTreeMap<Box<str>, Typed>,
    /// Each declaration each source's lowering reaches (`Interface::
    /// reached`).
    reads: rawr_runtime::Shared<Reads>,
    /// What a later round that reveals outputs updates, rather than
    /// reading the program again (`Base::revealed`).
    digested: Kept,
}

/// Each declaration's digest and kind of input as a `Base` read them, with
/// what reads them besides the walks: what a round that reveals outputs
/// writes again of the declarations whose outputs it reveals alone
/// (`Base::revealed`, #2698).
#[derive(Clone)]
struct Kept {
    digests: Vec<Digest>,
    kinds: Vec<Input>,
    /// Which declaration each item, function of an impl and holding of no
    /// item is.
    layout: rawr_runtime::Shared<Layout>,
    /// The declarations no name reaches, and the digest of what the
    /// program holds of no item and no name (`Declarations::everywhere`).
    unnamed: Vec<usize>,
    residual: [u8; 32],
    /// The declarations of each program type's name (`types_of`).
    types: BTreeMap<Box<str>, Box<[usize]>>,
    /// The sources' outlines.
    outlines: rawr_runtime::Shared<Outlines>,
    /// Where each holding is in the program, and which holds each method.
    holders: rawr_runtime::Shared<Holders>,
}

impl Kept {
    /// Each declaration that holds one of `revealed`, members whose
    /// outputs the models revealed, by its index (`Base::extend`).
    fn holding(&self, revealed: &[rawr_resolve::instantiation::Member]) -> HashSet<usize> {
        use rawr_resolve::instantiation::Member;
        let holders = &*self.holders;
        revealed
            .iter()
            .filter_map(|member| {
                let holder = match *member {
                    Member::Function(index) => {
                        holders.places.get(&index).copied().map(Holder::Declaration)
                    }
                    Member::Method(id) => holders.methods.get(&id).copied(),
                };
                match holder? {
                    Holder::Declaration(at) => self.layout.held(at),
                    Holder::Unheld(offset) => self.layout.unheld.get(offset).copied(),
                    Holder::Residual => None,
                }
            })
            .collect()
    }
}

/// What one source reads of the declarations (`Base::sources`).
#[derive(Clone)]
struct Read {
    /// What its macro lookups read of the macro table: the limit, and the
    /// modules it walks up through (`macros::Table::write_lookup`).
    macros: [u8; 32],
    /// Its own statements outside its items and the module it is
    /// (`script`): its own alone, never another source's (D1167.3).
    script: [u8; 32],
    /// What its lowering reaches of them.
    lowering: Parts,
    /// What its bodies' reveal reaches of them.
    reveal: Parts,
    /// What the program resolved of its own names.
    resolved: [u8; 32],
}

impl Base {
    /// What `program`'s interface reads that its rounds keep, as
    /// [`Interface::new`] reads it; `None` when it can't be written. Each
    /// facade's proof is written as its root.
    pub(super) fn new(
        engine: &Engine,
        program: &Program,
        models: &Models,
        remembered: &mut Remembered,
        disk: Option<&mut Disk>,
        native: &Native,
        carrier: Option<[u8; 32]>,
    ) -> Option<Self> {
        // Each source id it writes is written by its source's name, never
        // its place in the program (D1167.4).
        let names = super::naming::source_names(program).into();
        rawr_runtime::program::source::named(names, || {
            rawr_runtime::host::facade::Fingerprint::rooted(|| {
                Self::rooted(
                    engine,
                    (program, models),
                    (remembered, disk),
                    (native, carrier),
                    None,
                )
            })
        })
    }

    /// This base of a compile's last round, built for `program` a later
    /// round of the compile grew, as [`Self::new`] builds it: the round's
    /// declarations join those `remembered` holds of the last
    /// (`Declarations::join`), and only they, those that hold an output the
    /// models revealed since, those whose holdings the round moved and
    /// those that write a name only new ones declare are read (#2698). A
    /// piece only adds items, reachable by key, so no earlier lookup
    /// changes (D1187.3, D1187.4). `None` when it can't be written.
    pub(super) fn extend(
        &self,
        engine: &Engine,
        (program, models): (&Program, &Models),
        (remembered, disk): (&mut Remembered, Option<&mut Disk>),
        (native, carrier): (&Native, Option<[u8; 32]>),
    ) -> Option<Self> {
        // What the last build kept for the next is this base's.
        let stale = remembered
            .earlier
            .as_ref()
            .filter(|earlier| {
                rawr_runtime::Shared::ptr_eq(&earlier.read.walked, &self.reads.walked)
            })
            .and_then(|earlier| models.revealed_members.get(earlier.declared.revealed..))
            .map(|revealed| self.digested.holding(revealed));
        let names = super::naming::source_names(program).into();
        let extended = rawr_runtime::program::source::named(names, || {
            rawr_runtime::host::facade::Fingerprint::rooted(|| {
                Self::rooted(
                    engine,
                    (program, models),
                    (remembered, disk),
                    (native, carrier),
                    stale.as_ref(),
                )
            })
        });
        #[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
        let checked = super::models::checking() || super::kept::checked();
        #[cfg(not(all(any(test, feature = "test-fixtures"), feature = "rust-import")))]
        let checked = super::kept::checked();
        if checked {
            let mut anew = Remembered::new();
            let fresh = Self::new(engine, program, models, &mut anew, None, native, carrier);
            match (&extended, &fresh) {
                (Some(extended), Some(fresh)) => {
                    let differs = extended.differs(
                        remembered.earlier.as_ref(),
                        (fresh, anew.earlier.as_ref()),
                        (program, models),
                    );
                    if let Some(part) = differs {
                        panic!("the extended base differs from the one built afresh: {part}");
                    }
                }
                (extended, fresh) => assert_eq!(
                    extended.is_some(),
                    fresh.is_some(),
                    "the extended base is written where the base built afresh is"
                ),
            }
        }
        extended
    }

    /// The first part of this base, of `program` and `models`, that isn't
    /// as in `fresh`, built afresh of them (`Base::extend`), with the
    /// declarations each read, each in the order a build of the whole
    /// program numbers them.
    fn differs(
        &self,
        read: Option<&Earlier>,
        (fresh, anew): (&Self, Option<&Earlier>),
        (program, models): (&Program, &Models),
    ) -> Option<String> {
        let (now, then) = (&self.reads.declarations, &fresh.reads.declarations);
        if now.len() != then.len() {
            return Some(format!("{} declarations, not {}", now.len(), then.len()));
        }
        let (Some(read), Some(anew)) = (read, anew) else {
            return Some("whether its declarations are kept".into());
        };
        let (now, then) = (&read.declared.declarations, &anew.declared.declarations);
        let written = |declarations: &Declarations, names: &[(usize, By)]| {
            let mut writes = names
                .iter()
                .map(|(number, by)| (Arc::clone(&declarations.spelled[*number]), *by))
                .collect::<Vec<_>>();
            writes.sort_unstable();
            writes
        };
        for (index, other) in now.layout.order().zip(then.layout.order()) {
            let (one, fresh_one) = (&now.declarations[index], &then.declarations[other]);
            if one.label != fresh_one.label {
                return Some(format!(
                    "declaration {other}: `{}`, not `{}`",
                    one.label, fresh_one.label
                ));
            }
            if self.digested.digests[index] != fresh.digested.digests[other] {
                return Some(format!("the digest of {}", one.label));
            }
            if (one.source, one.std_trait, one.category)
                != (fresh_one.source, fresh_one.std_trait, fresh_one.category)
            {
                return Some(format!("what {} is", one.label));
            }
            if written(now, &one.writes) != written(then, &fresh_one.writes) {
                return Some(format!("what {} writes", one.label));
            }
            // A shape as it is but for the names only new declarations
            // declare is of what the build before it declared, which a
            // base built afresh has none of.
            let (shape, fresh_shape) = (&read.declared.shapes[index], &anew.declared.shapes[other]);
            let part = if shape.digest != fresh_shape.digest {
                "what it writes"
            } else if shape.declares != fresh_shape.declares {
                "what it declares"
            } else if shape.owned != fresh_shape.owned {
                "whether the program owns it"
            } else {
                continue;
            };
            return Some(format!("the shape of {}: {part}", one.label));
        }
        if self.digested.residual != fresh.digested.residual || self.everywhere != fresh.everywhere
        {
            return Some("what every source reads of no name".into());
        }
        let finish = |base: &Self| base.finish(program, &models.instances);
        (finish(self) != finish(fresh)).then(|| "the interface it finishes".into())
    }

    /// [`Self::new`], each facade's proof written as its root. With
    /// `stale`, of a later round of the compile whose last base's
    /// declarations `remembered` holds: the round adds to those, and reads
    /// each of `stale` again (`Self::extend`).
    fn rooted(
        engine: &Engine,
        (program, models): (&Program, &Models),
        (remembered, mut disk): (&mut Remembered, Option<&mut Disk>),
        (native, carrier): (&Native, Option<[u8; 32]>),
        stale: Option<&HashSet<usize>>,
    ) -> Option<Self> {
        let outlines = rawr_runtime::Shared::new(outlines(
            engine,
            program,
            &mut remembered.outlined,
            disk.as_deref_mut(),
        ));
        // Each source by its name, which the inline modules of one file
        // each have of their own: what a build keeps of a source is never
        // another's of its file (D1167.4, #2698).
        let names = super::naming::source_names(program);
        let identities = names.iter().map(AsRef::as_ref).collect::<Vec<&str>>();
        // Each source's file, which what a build reports names.
        let files = (0..outlines.sources.len())
            .map(|index| program.source().identity_at(source::Id::from_index(index)))
            .collect::<Vec<_>>();
        // What the last build read of each source whose resolution and
        // text are as they were, which this one keeps (#2698).
        let (earlier, declared) = remembered
            .earlier
            .take()
            .map(|earlier| (earlier.read, earlier.declared))
            .unzip();
        let kept = identities
            .iter()
            .zip(&outlines.sources)
            .enumerate()
            .map(|(index, (identity, outline))| {
                let stamp = program.resolution(source::Id::from_index(index))?;
                earlier
                    .as_ref()?
                    .sources
                    .get(*identity)
                    .filter(|kept| kept.stamp == stamp && kept.outline == outline.key)
            })
            .collect::<Vec<_>>();
        #[cfg(any(test, feature = "test-fixtures"))]
        {
            remembered.kept = files
                .iter()
                .zip(&kept)
                .filter(|(_, kept)| kept.is_some())
                .map(|(identity, _)| Box::from(*identity))
                .collect();
        }
        let scopes = Scopes::new((program, &models.instances), &outlines, native);
        let surface = Surface {
            program,
            tables: &models.instances,
            outlines: &outlines,
            scopes: &scopes,
            native,
        };
        let holdings = Holdings::of((program, &models.instances));
        // Each walk reads every struct whole of a program with an `impl
        // Drop`, which writes each drop's glue by its value's fields,
        // private ones too (#1885).
        let drops = models.std_traits.contains("Drop");
        let namespaces = program
            .scripts()
            .iter()
            .map(|script| (script.source(), script.namespace()))
            .collect::<BTreeMap<_, _>>();
        let opened = program
            .scripts()
            .iter()
            .filter(|script| opened(script.namespace()))
            .map(|script| script.source())
            .collect::<HashSet<_>>();
        let walking = walking(program, native, drops);
        let placed = Modules::of(program, &identities);
        // A program no resolution stamped walks by the key of what its
        // walks read, which keeps every walk of a save that moves no name.
        let stamped = kept.iter().any(Option::is_some);
        let following = earlier
            .as_ref()
            .filter(|_| stamped)
            .and_then(|earlier| earlier.under(&walking, &placed));
        let mut digesting = Digesting {
            engine,
            digests: &mut remembered.digests,
            disk: disk.as_deref_mut(),
        };
        let naming = (&identities[..], &opened);
        // A later round of the compile adds to the declarations of the
        // last, while each of its sources is as it was and what the
        // program declared is where it was.
        let adding = match (stale, &declared) {
            (Some(_), Some(declared)) => {
                let was = declared.outlines.iter().copied();
                let now = outlines.sources.iter().map(|outline| outline.key);
                let joins = if now.take(was.len()).eq(was) {
                    declared.declarations.precede(surface, &holdings)?
                } else {
                    Err("a source's text or bodies".into())
                };
                if let Err(moved) = &joins
                    && rawr_resolve::miss::verbose()
                {
                    eprintln!(
                        "rawr: a later round of the compile reads every declaration again, for \
                         {moved}"
                    );
                }
                joins.is_ok()
            }
            _ => false,
        };
        let (declared, moves) = match (declared, stale.filter(|_| adding)) {
            (Some(mut declared), Some(stale)) => {
                let joined = declared.declarations.join(
                    surface,
                    holdings,
                    (&mut digesting, &mut Reusing::default()),
                    stale,
                )?;
                let moves = Moves::joined(
                    &declared.declarations,
                    &joined,
                    &mut declared.shapes,
                    naming,
                );
                scoped(
                    program,
                    (&opened, &outlines),
                    declared.scoped_items,
                    &mut declared.scoped,
                );
                (declared, following.map(|_| moves))
            }
            (was, _) => {
                let mut digested = was
                    .as_ref()
                    .map(|was| was.declarations.digested())
                    .unwrap_or_default();
                let mut reusing = Reusing(
                    kept.iter()
                        .map(|kept| digested.remove(&(*kept)?.source))
                        .map(|digests| (digests.unwrap_or_default(), Taken::default()))
                        .collect(),
                );
                let mut declarations = Declarations::default();
                declarations.join(
                    surface,
                    holdings,
                    (&mut digesting, &mut reusing),
                    &HashSet::new(),
                )?;
                let (moves, shapes) = match (following, &was) {
                    (Some(_), Some(was)) => {
                        let (moves, shapes) =
                            Moves::between((&was.declarations, &was.shapes), &declarations, naming);
                        (Some(moves), shapes)
                    }
                    _ => {
                        let shapes = (0..declarations.declarations.len())
                            .map(|index| declarations.shape(index, naming, |_| false))
                            .collect();
                        (None, shapes)
                    }
                };
                let mut found = Vec::new();
                scoped(program, (&opened, &outlines), 0, &mut found);
                let declared = EarlierDeclared {
                    declarations,
                    shapes,
                    scoped: found,
                    scoped_items: 0,
                    outlines: Vec::new(),
                    revealed: 0,
                };
                (declared, moves)
            }
        };
        #[cfg(any(test, feature = "test-fixtures"))]
        {
            remembered.joined = adding;
        }
        let declared = EarlierDeclared {
            scoped_items: program.items().len(),
            outlines: outlines.sources.iter().map(|outline| outline.key).collect(),
            revealed: models.revealed,
            ..declared
        };
        let declarations = &declared.declarations;
        let scoped = &declared.scoped[..];
        // A runner's compiler reads the facades its own registry holds as
        // its image holds them; a check reads its registry's facades alone,
        // which the facades below write whole. Neither reads another
        // engine's, which a test or a runner's replacement compile
        // registers in the same process: what one runner keeps on disk
        // keys as another's does (#1850, #2698).
        let registered = carrier.is_some().then(|| models.host.facades().len());
        let compiler = every(program, registered, models, native)?;
        #[cfg(any(test, feature = "test-fixtures"))]
        {
            remembered.grown = (0, 0);
        }
        let (walked, followed) = match following.zip(moves) {
            // A source's walk is walked again when its stamp or its text
            // moved, or a name it asked is one a declaration it may reach
            // that moved declares (#2698). A source that joins declares
            // only declarations that weren't: a walk that asked a name
            // they declare grows by what they reach (`Declarations::grown`).
            Some((earlier, moves)) => {
                let walks = earlier.walks((&identities, &kept), (scoped, &opened), &moves);
                remembered.rewalked = files
                    .iter()
                    .zip(&walks)
                    .filter(|(_, walk)| walk.is_none())
                    .map(|(identity, _)| Box::from(*identity))
                    .collect();
                // A walk that grows reached more than the one it keeps:
                // what it reads is what that one read and what it added
                // (`Grew`).
                let from = walks
                    .iter()
                    .map(|walk| {
                        walk.as_ref()
                            .filter(|walk| !walk.grows)
                            .map(|walk| walk.from)
                    })
                    .collect();
                let (walked, grown) = declarations.walked(
                    (&outlines, scoped),
                    &scopes,
                    &namespaces,
                    drops,
                    (walks, &moves.new),
                );
                #[cfg(any(test, feature = "test-fixtures"))]
                {
                    remembered.grown = (grown.walks.iter().flatten().count(), grown.closures);
                }
                let followed = Followed {
                    was: &earlier.walked,
                    from,
                    grew: grown.walks,
                    places: moves.places,
                };
                (walked, Some(followed))
            }
            None => {
                let key = declarations.key(program, (&outlines, scoped), &scopes, native, drops);
                let walks = &mut remembered.walks_made;
                let mut walked = false;
                let made = remembered.walks.get_or_make(engine, disk, &key, || {
                    *walks += 1;
                    walked = true;
                    let (walked, _) = declarations.walked(
                        (&outlines, scoped),
                        &scopes,
                        &namespaces,
                        drops,
                        (Vec::new(), &[]),
                    );
                    Some(walked)
                })?;
                remembered.rewalked = if walked {
                    files.iter().map(|identity| Box::from(*identity)).collect()
                } else {
                    Vec::new()
                };
                (made, None)
            }
        };
        let digests = declarations.digests();
        let type_declarations = declarations.type_declarations(program, &opened);
        let types = types_of(&type_declarations, &digests);
        let scripts = program
            .scripts()
            .iter()
            .zip(&outlines.scripts)
            .map(|(script, outline)| Some((script.source(), self::script(script, outline)?)))
            .collect::<Option<BTreeMap<_, _>>>()?;
        let names = super::naming::source_names(program);
        // Each declaration's kind of input, once, rather than once per walk
        // that reaches it.
        let kinds = declarations
            .declarations
            .iter()
            .map(|declaration| match declaration.source {
                _ if declaration.std_trait => Input::StdTraitDeclarations,
                None => Input::NativeDeclarations,
                Some(declared) if opened.contains(&declared) => Input::CrateSourceDeclarations,
                Some(_) => Input::ProgramDeclarations,
            })
            .collect::<Vec<_>>();
        // A walk kept whose declarations each read as they did reads as
        // it did, and lists what it listed (#2698).
        let sums = Sums::of(
            remembered.sums.take(),
            (&walked, followed.as_ref()),
            &digests,
            &kinds,
        );
        let readable = declarations
            .declarations
            .iter()
            .map(|declaration| Readable {
                lowering: declaration.digest.lowering,
                lowered: declaration.digest.lowered,
                outside: declaration.digest.outside,
                label: Arc::clone(&declaration.label),
            })
            .collect::<Box<[_]>>();
        let lists = remembered.reads.take().map_or_else(
            || Lists::new(&walked),
            |reads| reads.lists(&walked, followed.as_ref(), &readable),
        );
        drop(followed);
        let mut sources = Vec::with_capacity(outlines.sources.len());
        for (index, outline) in outlines.sources.iter().enumerate() {
            let source = source::Id::from_index(index);
            let (lowering, reveal) = sums.sources.get(index)?.parts.clone();
            let macros = section(|written| {
                program
                    .macros()
                    .write_lookup(source, |source| &names[source.index()], written)
            })?;
            let resolved = match kept.get(index).copied().flatten() {
                Some(kept) => kept.resolved,
                None => resolved(
                    program,
                    (source, &outline.places),
                    own(program, source)?,
                    |_| true,
                )?,
            };
            // Its own text outside its items, and its module's `use`s that
            // bind no name, which no other source reads (`binding_free`).
            let script = scripts.get(&source).copied().unwrap_or_default();
            let script = match declarations.own_uses(source) {
                Some(uses) => section(|written| {
                    written.0.update(script);
                    written.0.update(uses);
                    Ok(())
                })?,
                None => script,
            };
            sources.push(Read {
                macros,
                script,
                lowering,
                reveal,
                resolved,
            });
        }
        // Each function of a crate-source module reads its own text, the
        // names it writes and the module it is, beside its module's macro
        // lookups: not the text of the module's other items, which a
        // growth round adds to (#2698).
        let mut items = Vec::with_capacity(scoped.len());
        let mut places = BTreeMap::new();
        // What each crate-source module's functions read of the module it
        // is and its globs, their declarations among them (`binding_free`),
        // where each of its lines starts, and how many of its functions
        // came before, once per module.
        let mut modules = HashMap::new();
        let mut lines = HashMap::new();
        let mut made_items = vec![Vec::new(); outlines.sources.len()];
        for (index, item) in scoped.iter().enumerate() {
            let source = item.source;
            let outline = outlines.sources.get(source.index())?;
            let (lowering, reveal) = sums.items.get(index)?.parts.clone();
            let script = match modules.entry(source) {
                std::collections::hash_map::Entry::Occupied(module) => *module.get(),
                std::collections::hash_map::Entry::Vacant(module) => {
                    *module.insert(section(|written| {
                        write!(
                            written,
                            "{:?}|{:?}|{:?}|",
                            namespaces.get(&source),
                            outline.globs,
                            declarations.own_uses(source)
                        )
                    })?)
                }
            };
            let made = made_items.get_mut(source.index())?;
            let found = kept
                .get(source.index())
                .copied()
                .flatten()
                .and_then(|kept| kept.items.get(made.len()))
                .filter(|(body, ..)| *body == item.body)
                .map(|(_, resolved, within)| (*resolved, *within));
            let (resolved, within) = match found {
                Some(found) => found,
                None => {
                    let named = item
                        .mentioned
                        .iter()
                        .map(|(name, _)| name.as_ref())
                        .collect::<HashSet<_>>();
                    let mut elided = item.others.clone();
                    elided.push(item.body);
                    // Its positions by its own item's places, so a save or
                    // a round that adds an item before it writes them the
                    // same.
                    let local = outline.places.between(item.item.start(), item.item.end());
                    let own = own_within(program, source, (item.item, &item.others), &local)?;
                    let lines = lines
                        .entry(source)
                        .or_insert_with(|| Lines::of(program.source().text_at(source)));
                    (
                        resolved(program, (source, &local), own, |name| named.contains(name))?,
                        within(lines, item.item, elided),
                    )
                }
            };
            made.push((item.body, resolved, within));
            items.push((
                Read {
                    macros: sources.get(source.index())?.macros,
                    script,
                    lowering,
                    reveal,
                    resolved,
                },
                within,
            ));
            places.insert((source, item.body), index);
        }
        // What the next first build keeps of each source a resolution
        // stamped.
        let made = identities
            .iter()
            .zip(&outlines.sources)
            .zip(made_items)
            .enumerate()
            .filter_map(|(index, ((identity, outline), items))| {
                let source = source::Id::from_index(index);
                let earliest = Earliest {
                    stamp: program.resolution(source)?,
                    source,
                    outline: outline.key,
                    resolved: sources.get(index)?.resolved,
                    items,
                };
                Some((Box::from(*identity), earliest))
            })
            .collect();
        let mut place = HashMap::<source::Id, usize>::new();
        let scoped_places = scoped
            .iter()
            .map(|item| {
                let next = place.entry(item.source).or_default();
                let at = *next;
                *next += 1;
                (item.source.index(), at)
            })
            .collect();
        let read = EarlierReads {
            walking,
            modules: placed,
            identities: identities
                .iter()
                .map(|identity| Box::from(*identity))
                .collect(),
            sources: made,
            walked: walked.clone(),
            items: scoped_places,
        };
        let reads = rawr_runtime::Shared::new(Reads {
            ranks: declarations.layout.ranks().into(),
            declarations: readable,
            lists,
            walked: walked.clone(),
            places,
        });
        #[cfg(any(test, feature = "test-fixtures"))]
        {
            remembered.summed = sums.whole;
        }
        remembered.sums = Some(sums);
        remembered.reads = Some(reads.clone());
        let everywhere = declarations.everywhere;
        let digested = Kept {
            digests,
            kinds,
            layout: declarations.layout.clone(),
            unnamed: declarations.unnamed.clone(),
            residual: declarations.residual,
            types: type_declarations,
            outlines: outlines.clone(),
            holders: declarations.holders.clone(),
        };
        remembered.earlier = Some(Earlier { read, declared });
        Some(Self {
            compiler,
            // Every path a body resolves is its source's (`own`).
            unowned: [0; 32],
            everywhere,
            sources,
            items,
            opened,
            types,
            reads,
            digested,
        })
    }

    /// This base of `program` after a round that revealed the outputs of
    /// `revealed` and changed nothing else it reads: the declarations that
    /// hold those members are digested again, and the walks that reach
    /// them read again, and the rest is as it was, rather than reading
    /// the whole program again (#2698). Each holding is found where the
    /// base found it, so what this costs is what those members touch.
    /// `None` when the program no longer holds what the base read there.
    pub(super) fn revealed(
        &self,
        (engine, disk): (&Engine, Option<&mut Disk>),
        (program, tables): (&Program, &instances::Instances),
        remembered: &mut Remembered,
        revealed: &[rawr_resolve::instantiation::Member],
    ) -> Option<Self> {
        // Its digests are written as `Self::new` writes them: each source
        // id by its source's name, each facade's proof as its root.
        let names = super::naming::source_names(program).into();
        rawr_runtime::program::source::named(names, || {
            rawr_runtime::host::facade::Fingerprint::rooted(|| {
                self.revealed_rooted((engine, disk), (program, tables), remembered, revealed)
            })
        })
    }

    /// [`Self::revealed`], each source id written by its name and each
    /// facade's proof as its root.
    fn revealed_rooted(
        &self,
        (engine, disk): (&Engine, Option<&mut Disk>),
        (program, tables): (&Program, &instances::Instances),
        remembered: &mut Remembered,
        revealed: &[rawr_resolve::instantiation::Member],
    ) -> Option<Self> {
        use rawr_resolve::instantiation::Member;
        let kept = &self.digested;
        let holders = &*kept.holders;
        // Each holding that holds a revealed member: an item's or a
        // function's of an inherent impl, by its place among them, what
        // the program holds of no item, by its place among those, or what
        // it holds of no item and no name. An instance is no declaration
        // (`declarations`), and reveal reads an instance method as an
        // instance (`write_held`).
        let mut changed = BTreeSet::new();
        let mut unheld = BTreeSet::new();
        let mut residual_read = false;
        for member in revealed {
            let holder = match *member {
                Member::Function(index) => {
                    holders.places.get(&index).copied().map(Holder::Declaration)
                }
                Member::Method(id) => holders.methods.get(&id).copied(),
            };
            match holder {
                Some(Holder::Declaration(at)) => {
                    changed.insert(at);
                }
                Some(Holder::Unheld(offset)) => {
                    unheld.insert(offset);
                }
                Some(Holder::Residual) => residual_read = true,
                None => {}
            }
        }
        let shell = |at: usize| program.items().get(*holders.items.get(at)?);
        let mut digests = kept.digests.clone();
        let mut digesting = Digesting {
            engine,
            digests: &mut remembered.digests,
            disk,
        };
        for at in changed {
            let held = HeldIn::all(holders.held.get(at)?, (program, tables))?;
            let index = kept.layout.held(at)?;
            match at.checked_sub(kept.layout.items.len()) {
                None => {
                    let shell = shell(at)?;
                    let outline = kept.outlines.sources.get(shell.source.index());
                    *digests.get_mut(index)? =
                        item_digest(&mut digesting, (program, tables), outline, shell, &held)?;
                }
                Some(offset) => {
                    let (item, span) = *holders.members.get(offset)?;
                    let shell = shell(item)?;
                    let (functions, _) = named_functions(&shell.kind)?;
                    let function = functions.iter().find(|function| whole(function) == span)?;
                    let outline = kept.outlines.sources.get(shell.source.index());
                    *digests.get_mut(index)? = member_digest(
                        &mut digesting,
                        (program, tables),
                        outline,
                        (shell, span, function),
                        &held,
                    )?;
                }
            }
        }
        for offset in unheld {
            let held = holders.unheld.get(offset)?.held((program, tables))?;
            *digests.get_mut(*kept.layout.unheld.get(offset)?)? =
                holding_digest(std::slice::from_ref(&held), tables)?;
        }
        let residual = if residual_read {
            let unnamed = HeldIn::all(&holders.unnamed, (program, tables))?;
            digest(None, |written| write_held(&unnamed, tables, written))?
        } else {
            kept.residual
        };
        let mut everywhere = Sha256::new();
        for at in &kept.unnamed {
            everywhere.update(digests[*at].lowering);
        }
        everywhere.update(residual);
        let walked = &self.reads.walked;
        let sums = Sums::of(
            remembered.sums.take(),
            (walked, None),
            &digests,
            &kept.kinds,
        );
        let sources = self
            .sources
            .iter()
            .zip(sums.sources.iter())
            .map(
                |(
                    read,
                    Summed {
                        parts: (lowering, reveal),
                        ..
                    },
                )| Read {
                    lowering: lowering.clone(),
                    reveal: reveal.clone(),
                    ..read.clone()
                },
            )
            .collect();
        let items = self
            .items
            .iter()
            .zip(sums.items.iter())
            .map(
                |(
                    (read, outline),
                    Summed {
                        parts: (lowering, reveal),
                        ..
                    },
                )| {
                    let read = Read {
                        lowering: lowering.clone(),
                        reveal: reveal.clone(),
                        ..read.clone()
                    };
                    (read, *outline)
                },
            )
            .collect();
        #[cfg(any(test, feature = "test-fixtures"))]
        {
            remembered.summed = sums.whole;
        }
        remembered.sums = Some(sums);
        let declarations = self
            .reads
            .declarations
            .iter()
            .zip(&digests)
            .map(|(read, digest)| Readable {
                lowering: digest.lowering,
                lowered: digest.lowered,
                outside: digest.outside,
                label: Arc::clone(&read.label),
            })
            .collect::<Box<[_]>>();
        // A walk none of whose declarations changed keeps its lists.
        let reads = rawr_runtime::Shared::new(Reads {
            lists: self.reads.lists(walked, None, &declarations),
            declarations,
            walked: walked.clone(),
            places: self.reads.places.clone(),
            ranks: self.reads.ranks.clone(),
        });
        remembered.reads = Some(reads.clone());
        Some(Self {
            compiler: self.compiler.clone(),
            unowned: self.unowned,
            everywhere: everywhere.finalize().into(),
            sources,
            items,
            opened: self.opened.clone(),
            types: types_of(&kept.types, &digests),
            reads,
            digested: Kept {
                digests,
                residual,
                ..kept.clone()
            },
        })
    }

    /// The interface of `program` with `instances`, the calls its bodies
    /// make and the instances its rounds added as they are now; `None`
    /// when it can't be written.
    pub(super) fn finish(
        &self,
        program: &Program,
        instances: &instances::Instances,
    ) -> Option<Interface> {
        let calls = Calls::by_source((program, instances))?;
        let every = self
            .compiler
            .clone()
            .with(
                Input::UnownedCalls,
                unowned(self.unowned, calls.get(&None))?,
            )
            .with(Input::UnnamedDeclarations, self.everywhere);
        // Reveal reads what the program holds of no item as a lowering
        // does, its instances aside (`write_held`).
        let every_revealed = every.clone();
        let instanced = Instanced::new((program, instances), &self.opened, &self.types);
        let mut sources = BTreeMap::new();
        let mut revealed = BTreeMap::new();
        let mut opened = BTreeMap::new();
        for (index, read) in self.sources.iter().enumerate() {
            let source = source::Id::from_index(index);
            let lowering = every
                .clone()
                .with(Input::Scripts, read.script)
                .with(Input::MacroLookup, read.macros)
                .and(&read.lowering)
                .with(Input::Resolved, read.resolved)
                .with(Input::Calls, *calls.get(&Some(source)).unwrap_or(&[0; 32]));
            // A crate-source module lowers its templates' instances, which
            // read the program's types their types name.
            sources.insert(
                source,
                match instanced.sources.get(&source) {
                    Some(digest) => lowering.with(Input::InstanceTypeDeclarations, *digest),
                    None => lowering,
                },
            );
            revealed.insert(
                source,
                every_revealed
                    .clone()
                    .with(Input::Scripts, read.script)
                    .with(Input::MacroLookup, read.macros)
                    .and(&read.reveal)
                    .with(Input::Resolved, read.resolved),
            );
            if self.opened.contains(&source) {
                // And the std traits its names reach, which are no
                // program source's.
                let crate_source = read
                    .reveal
                    .only(Input::CrateSourceDeclarations)
                    .and(&read.reveal.only(Input::StdTraitDeclarations));
                opened.insert(
                    source,
                    every_revealed
                        .clone()
                        .with(Input::Scripts, read.script)
                        .with(Input::MacroLookup, read.macros)
                        .and(&crate_source)
                        .with(Input::Resolved, read.resolved),
                );
            }
        }
        // A function of a crate-source module reads as its module does,
        // but for its own reads; its body's key writes the instances its
        // own calls take and its instance's types' declarations
        // (`kept::Session::body_key`).
        let items = self
            .items
            .iter()
            .map(|(read, outline)| {
                let crate_source = read
                    .reveal
                    .only(Input::CrateSourceDeclarations)
                    .and(&read.reveal.only(Input::StdTraitDeclarations));
                let revealed = every_revealed
                    .clone()
                    .with(Input::Scripts, read.script)
                    .with(Input::MacroLookup, read.macros);
                ItemParts {
                    outline: *outline,
                    lowering: every
                        .clone()
                        .with(Input::Scripts, read.script)
                        .with(Input::MacroLookup, read.macros)
                        .and(&read.lowering)
                        .with(Input::Resolved, read.resolved),
                    opened: revealed
                        .clone()
                        .and(&crate_source)
                        .with(Input::Resolved, read.resolved),
                    revealed: revealed
                        .and(&read.reveal)
                        .with(Input::Resolved, read.resolved),
                }
            })
            .collect();
        Some(Interface {
            every,
            every_revealed,
            sources,
            revealed,
            opened,
            types: self.types.clone(),
            instances: instanced.instances,
            items,
            reads: self.reads.clone(),
        })
    }
}

/// What the instances of crate-source modules' templates read of the
/// program's types their types name: each program type's declarations and
/// impls (`Declarations::types`), the type's own as the template's body
/// reads it (`Through`, D1188.3).
struct Instanced {
    /// By the module whose template it is, for each of its instances,
    /// each type read whole: the module's other bodies may read it so.
    sources: BTreeMap<source::Id, [u8; 32]>,
    /// By the instance's key, for each instance whose types name one.
    instances: BTreeMap<rawr_runtime::item::Key, [u8; 32]>,
}

impl Instanced {
    /// What the instances of the templates of `opened`, `program`'s
    /// crate-source modules, read of `types`, the program's types.
    fn new(
        (program, tables): (&Program, &instances::Instances),
        opened: &HashSet<source::Id>,
        types: &BTreeMap<Box<str>, Typed>,
    ) -> Self {
        let functions = program
            .items()
            .iter()
            .filter(|shell| opened.contains(&shell.source))
            .filter_map(|shell| match &shell.kind {
                item::Kind::Function(function) => Some((
                    shell.key.as_ref()?,
                    (shell.source, super::entry::Body::Function(shell, function)),
                )),
                _ => None,
            });
        let methods = program
            .methods()
            .iter()
            .chain(program.builtin_methods())
            .filter(|definition| opened.contains(&definition.source()))
            .map(|definition| {
                (
                    definition.key(),
                    (definition.source(), super::entry::Body::Method(definition)),
                )
            });
        let at = functions.chain(methods).collect::<HashMap<_, _>>();
        let mut sources = BTreeMap::<source::Id, BTreeSet<&str>>::new();
        let mut instances = BTreeMap::new();
        for (template, each) in &tables.templates {
            let Some((source, body)) = at.get(template) else {
                continue;
            };
            // Read once per template, when one of its instances names a
            // program type.
            let mut through = None;
            for (names, key) in each {
                let named = names
                    .iter()
                    .flat_map(|ty| ty.split(|c: char| !(c.is_alphanumeric() || c == '_')))
                    .filter_map(|word| types.get_key_value(word).map(|(name, _)| &**name))
                    .collect::<BTreeSet<_>>();
                if named.is_empty() {
                    continue;
                }
                let through = *through.get_or_insert_with(|| Through::of(&body.text(program)));
                instances.insert(key.clone(), declared(&named, types, through));
                sources.entry(*source).or_default().extend(named);
            }
        }
        Self {
            sources: sources
                .into_iter()
                .map(|(source, named)| (source, declared(&named, types, Through::Representation)))
                .collect(),
            instances,
        }
    }
}

/// The digest of the declarations of each of `named`, program types of
/// `types`, as a body reads them `through`.
fn declared(
    named: &BTreeSet<&str>,
    types: &BTreeMap<Box<str>, Typed>,
    through: Through,
) -> [u8; 32] {
    let mut digest = Sha256::new();
    for name in named {
        framed(&mut digest, name);
        digest.update(
            types
                .get(*name)
                .map(|typed| typed.read(through))
                .unwrap_or_default(),
        );
    }
    digest.finalize().into()
}

/// Whether `namespace` is a program module that holds a crate module's
/// generic items (`rawr_runtime::naming::is_name`).
fn opened(namespace: &rawr_resolve::Namespace) -> bool {
    namespace
        .modules()
        .first()
        .is_some_and(|module| rawr_runtime::naming::is_name(module))
}

/// What each template's instances are, by the template's key: each
/// instance's types and its signature, the output a reveal gives it among
/// it. A reading of a body is reused only while each template its calls
/// bind is as it was then (#1755); a demand read, only while each instance
/// it looked up is (D1166.3).
pub(super) struct Instances(BTreeMap<rawr_runtime::item::Key, Template>);

/// One template's instances (`Instances`): their digest together, and each
/// one's by the names of its types.
struct Template {
    all: [u8; 32],
    each: BTreeMap<Box<[ImmutableString]>, [u8; 32]>,
}

/// An instance's digest, by the names of its types.
type Digested = (Box<[ImmutableString]>, [u8; 32]);

/// An instance a kept reading looked up, by its template and its types'
/// names, and its digest then; `None` when there was none.
pub(super) type Looked = (
    rawr_runtime::item::Key,
    Box<[ImmutableString]>,
    Option<[u8; 32]>,
);

impl Instances {
    /// Each template's instances in `program`, of `models`. An instance an
    /// earlier round of the compile digested, whose output no round
    /// revealed since, is as it was (`Signatures`), and one `remembered`
    /// digested as it is now, or that an earlier runner kept so in `disk`,
    /// isn't digested again.
    pub(super) fn new(
        engine: &Engine,
        (program, models): (&Program, &Models),
        remembered: &mut Remembered,
        mut disk: Option<&mut Disk>,
    ) -> Option<Self> {
        let tables = &models.instances;
        let functions = program
            .items()
            .iter()
            .filter_map(|shell| match &shell.kind {
                item::Kind::Function(definition) => Some((shell.key.as_ref()?, definition)),
                _ => None,
            })
            .filter(|(key, _)| tables.types.contains_key(*key))
            .collect::<BTreeMap<_, _>>();
        let methods = program
            .methods()
            .iter()
            .chain(program.builtin_methods())
            .filter(|definition| tables.types.contains_key(definition.key()))
            .map(|definition| (definition.key(), definition))
            .collect::<BTreeMap<_, _>>();
        let mut signatures = remembered
            .signatures
            .take()
            .filter(|kept| kept.generation == models.runtime.generation())
            .unwrap_or_else(|| Signatures::new(models.runtime.generation()));
        signatures.forget(program, models);
        let checked = super::kept::checked();
        let mut templates = BTreeMap::new();
        for (template, instances) in &tables.templates {
            let mut each = Vec::with_capacity(instances.len());
            for (names, key) in instances {
                let known = signatures.each.get(key).copied();
                if let Some(digest) = known.filter(|_| !checked) {
                    each.push((names.clone(), digest));
                    continue;
                }
                let function = functions.get(key).copied();
                let method = methods.get(key).copied();
                // What its digest is written from: its types and its
                // signature.
                let mut from = Written(Sha256::new());
                from.0.update(b"rawr.lowering.instance/v1");
                rawr_runtime::stored::digesting(|| {
                    rmp_serde::encode::write(&mut from, &(names, key, function, method))
                })
                .ok()?;
                let from: [u8; 32] = from.0.finalize().into();
                let digest =
                    remembered
                        .instanced
                        .get_or_make(engine, disk.as_deref_mut(), &from, || {
                            // A facade a signature names is written as its
                            // root, as the interface writes it: what a reading
                            // reads of a facade is the entries a name reaches.
                            rawr_runtime::host::facade::Fingerprint::rooted(|| {
                                digest(None, |written| {
                                    write!(written, "{names:?}|{key:?}|")?;
                                    if let Some(definition) = function {
                                        write!(written, "{definition:?}|")?;
                                    }
                                    if let Some(definition) = method {
                                        write!(written, "{definition:?}|")?;
                                    }
                                    Ok(())
                                })
                            })
                        })?;
                if let Some(known) = known {
                    assert_eq!(
                        known, digest,
                        "`{key}` is as an earlier round of the compile digested it"
                    );
                }
                // One the program doesn't hold yet is digested again once
                // it does.
                if function.is_some() || method.is_some() {
                    signatures.each.insert(key.clone(), digest);
                }
                each.push((names.clone(), digest));
            }
            templates.insert(template.clone(), each);
        }
        remembered.signatures = Some(signatures);
        Some(Self::digested(templates))
    }

    /// The instances whose digests are `templates`', each template's in
    /// its instances' order.
    fn digested(templates: BTreeMap<rawr_runtime::item::Key, Vec<Digested>>) -> Self {
        let templates = templates
            .into_iter()
            .map(|(template, instances)| {
                let mut written = Sha256::new();
                let mut each = BTreeMap::new();
                for (names, digest) in instances {
                    written.update(digest);
                    // A call binds the first instance at its names.
                    each.entry(names).or_insert(digest);
                }
                let all = written.finalize().into();
                (template, Template { all, each })
            })
            .collect();
        Self(templates)
    }

    /// The digest of the instances of the template `key`; `None` when it
    /// is none.
    pub(super) fn of(&self, key: &rawr_runtime::item::Key) -> Option<[u8; 32]> {
        self.0.get(key).map(|template| template.all)
    }

    /// Each instance of `bound` with its digest now.
    pub(super) fn looked(&self, bound: &super::demand::BoundInstances) -> Box<[Looked]> {
        bound
            .iter()
            .map(|(template, names)| {
                let digest = self.instance(template, names);
                (template.clone(), names.clone(), digest)
            })
            .collect()
    }

    /// Whether each instance of `looked` is as it was when it was looked
    /// up, whatever instances its template gained at other types.
    pub(super) fn holds(&self, looked: &[Looked]) -> bool {
        looked
            .iter()
            .all(|(template, names, digest)| self.instance(template, names) == *digest)
    }

    /// The digest of the instance of `template` at `names`.
    fn instance(
        &self,
        template: &rawr_runtime::item::Key,
        names: &[ImmutableString],
    ) -> Option<[u8; 32]> {
        self.0.get(template)?.each.get(names).copied()
    }
}

/// Each instance's digest a compile's rounds made, by its key
/// (`Instances::new`): a round only adds instances, and one is digested
/// again only when its output was revealed since (#2698).
struct Signatures {
    generation: rawr_runtime::program::GenerationId,
    /// How many outputs the models had revealed
    /// (`Models::revealed_members`).
    revealed: usize,
    each: HashMap<rawr_runtime::item::Key, [u8; 32]>,
}

impl Signatures {
    fn new(generation: rawr_runtime::program::GenerationId) -> Self {
        Self {
            generation,
            revealed: 0,
            each: HashMap::new(),
        }
    }

    /// Leave out each instance whose output `models` revealed since.
    fn forget(&mut self, program: &Program, models: &Models) {
        use rawr_resolve::instantiation::Member;
        let revealed = models.revealed_members.get(self.revealed..);
        let mut methods = HashSet::new();
        for member in revealed.unwrap_or_default() {
            match member {
                Member::Function(index) => {
                    if let Some(key) = program.items().get(*index).and_then(|it| it.key.as_ref()) {
                        self.each.remove(key);
                    }
                }
                Member::Method(id) => {
                    methods.insert(*id);
                }
            }
        }
        if !methods.is_empty() {
            let all = program.methods().iter().chain(program.builtin_methods());
            for definition in all.filter(|definition| methods.contains(&definition.id())) {
                self.each.remove(definition.key());
            }
        }
        self.revealed = models.revealed_members.len();
    }
}

/// The instance each call of a template takes (`resolve::Instances::calls`),
/// digested by the body that makes the call: a body reads only its own
/// calls' (`Parser::called_instance`), so reveal reads a body again only
/// when its own calls' change, not another body's (#1755).
pub(super) struct Calls {
    /// Each body's calls' instances and the declarations its calls run
    /// from source lower to (D1186.2), which its lowering reads.
    lowered: BTreeMap<rawr_runtime::item::Key, [u8; 32]>,
    /// Each body's calls' instances alone: a reading writes the calls it
    /// is made with itself (`Pass::key`), so a round that reads a body
    /// again with more of them keys that reading by them.
    instanced: BTreeMap<rawr_runtime::item::Key, [u8; 32]>,
}

impl Calls {
    /// Each body's calls in `tables`.
    pub(super) fn new(tables: &instances::Instances) -> Option<Self> {
        let mut written = BTreeMap::<&rawr_runtime::item::Key, Written>::new();
        for ((caller, span), names) in &tables.calls {
            let written = written
                .entry(caller)
                .or_insert_with(|| Written(Sha256::new()));
            write!(written, "{span:?}|{names:?}|").ok()?;
        }
        let instanced = written
            .iter()
            .map(|(caller, written)| ((*caller).clone(), written.0.clone().finalize().into()))
            .collect();
        // A call the verdict runs from source lowers to its declaration
        // (D1186.2).
        #[cfg(feature = "rust-import")]
        for (caller, sourced) in &tables.sourced {
            let written = written
                .entry(caller)
                .or_insert_with(|| Written(Sha256::new()));
            write!(written, "sourced|{sourced:?}|").ok()?;
        }
        Some(Self {
            lowered: written
                .into_iter()
                .map(|(caller, written)| (caller.clone(), written.0.finalize().into()))
                .collect(),
            instanced,
        })
    }

    /// The digest of the calls the body `key` makes, which its lowering
    /// reads.
    pub(super) fn of(&self, key: &rawr_runtime::item::Key) -> [u8; 32] {
        self.lowered.get(key).copied().unwrap_or([0; 32])
    }

    /// The digest of the instances the calls the body `key` makes take,
    /// which its reading reads with the calls it runs from source it is
    /// made with (`Pass::key`).
    pub(super) fn instanced(&self, key: &rawr_runtime::item::Key) -> [u8; 32] {
        self.instanced.get(key).copied().unwrap_or([0; 32])
    }

    /// Each source's bodies' calls, by the source of the body that makes
    /// them; a call whose body isn't one of the program's is every
    /// source's, under `None`.
    fn by_source(
        (program, tables): (&Program, &instances::Instances),
    ) -> Option<BTreeMap<Option<source::Id>, [u8; 32]>> {
        let callers = callers(program);
        let mut written = BTreeMap::<Option<source::Id>, Written>::new();
        for ((caller, span), names) in &tables.calls {
            write!(
                of(&mut written, callers.get(caller).copied()),
                "{caller:?}|{span:?}|{names:?}|"
            )
            .ok()?;
        }
        #[cfg(feature = "rust-import")]
        for (caller, sourced) in &tables.sourced {
            write!(
                of(&mut written, callers.get(caller).copied()),
                "{caller:?}|sourced|{sourced:?}|"
            )
            .ok()?;
        }
        Some(
            written
                .into_iter()
                .map(|(source, written)| (source, written.0.finalize().into()))
                .collect(),
        )
    }
}

/// Where `source`'s entries of a map by source and name start.
fn from(source: source::Id) -> std::ops::RangeFrom<(source::Id, ImmutableString)> {
    (source, ImmutableString::new())..
}

/// What a program's lowering reads of the native surface beside what a
/// name reaches: the roots of the facades its image holds of the
/// program's own crates and of the project's path crates, whose entries a
/// name reaches (`host::outline::Outline`), and what no name reaches of them.
pub(super) struct Native {
    /// The program's own crates, which it was read for (`Program::own`).
    own: Box<[rawr_runtime::ImmutableString]>,
    roots: Box<[Box<str>]>,
    outline: Option<outline::Outline>,
}

impl Native {
    /// What `program`'s lowering reads of `registry`'s facades, outlined
    /// fresh.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn new(program: &Program, registry: &rawr_runtime::host::Registry) -> Self {
        Self::outlined(program, registry, |image, held| image.outline(held))
    }

    /// What `program`'s lowering reads of `registry`'s facades, the
    /// outline of those it reads entry by entry from `outline`, which an
    /// earlier runner of the same image may have kept (#1755).
    pub(super) fn outlined(
        program: &Program,
        registry: &rawr_runtime::host::Registry,
        outline: impl FnOnce(&dyn rawr_runtime::host::source::Image, &[usize]) -> outline::Outline,
    ) -> Self {
        let held = registry
            .held_facades()
            .filter(|held| {
                held.is_path_crate()
                    || program
                        .own()
                        .iter()
                        .any(|own| own.as_str() == held.root().to_string())
            })
            .collect::<Vec<_>>();
        Self {
            own: program.own().into(),
            roots: held
                .iter()
                .map(|held| held.root().to_string().into())
                .collect(),
            outline: registry
                .held_image()
                .filter(|_| !held.is_empty())
                .map(|image| {
                    let indices = held.iter().map(|held| held.index()).collect::<Vec<_>>();
                    outline(image, &indices)
                }),
        }
    }

    /// Whether it was read for a program whose own crates are `own`.
    pub(super) fn is_of(&self, own: &[rawr_runtime::ImmutableString]) -> bool {
        *self.own == *own
    }

    fn entries(&self) -> &[outline::Entry] {
        self.outline.as_ref().map_or(&[], outline::Outline::entries)
    }
}

/// The digest of what `write` writes, as a section of what every source
/// reads (`every`); `None` when it can't write.
fn section(write: impl FnOnce(&mut Written) -> std::fmt::Result) -> Option<[u8; 32]> {
    let mut written = Written(Sha256::new());
    written.0.update(b"rawr.lowering.interface/v21");
    write(&mut written).ok()?;
    Some(written.0.finalize().into())
}

/// The digest of `script`'s statements outside its items, its items
/// blank, and the module it is: by its tokens, `outline`'s, as a body's
/// length changes how many blanks it is, and a comment is none. `None`
/// when it can't be written.
fn script(script: &rawr_resolve::Script, outline: &Outline) -> Option<[u8; 32]> {
    section(|written| {
        write!(written, "{:?}|", script.namespace())?;
        written.0.update(outline.tokens);
        Ok(())
    })
}

/// What a call whose body isn't one of the program's resolved, `own`, and
/// the instances those calls take, `calls`: a section of what every source
/// reads, after `every`'s.
fn unowned(own: [u8; 32], calls: Option<&[u8; 32]>) -> Option<[u8; 32]> {
    section(|written| {
        written.0.update(own);
        written.0.update(calls.unwrap_or(&[0; 32]));
        Ok(())
    })
}

/// What every source's lowering reads: the compiler, what the program holds
/// for all its sources, and the declarations no name reaches, each section by
/// what it is (D1167.1), up to what calls of no program body read
/// (`unowned`).
fn every(
    program: &Program,
    registered: Option<usize>,
    models: &Models,
    native: &Native,
) -> Option<Parts> {
    // The compiler: the facades its host registry holds, and its options.
    let registrations = section(|written| match registered {
        Some(registered) => write!(written, "{registered}"),
        None => Ok(()),
    })?;
    let options =
        section(|written| write!(written, "|{:?}|{:?}", models.access, models.features,))?;
    // The native surface: each registry crate's facade whole, by its
    // proof, and what no name reaches of the others (#1725, #1735).
    let facades = section(|written| {
        for facade in models.host.facades() {
            framed(&mut written.0, facade.root());
            if !native
                .roots
                .iter()
                .any(|root| root.as_ref() == facade.root())
            {
                written.0.update(facade.fingerprint().content());
            }
        }
        Ok(())
    })?;
    let outline = section(|written| {
        if let Some(outline) = &native.outline {
            written.0.update(outline.everywhere());
        }
        Ok(())
    })?;
    let crates = section(|written| write_crates(written, program))?;
    // The `IndexMut` bodies, which a body's lowering reads with their
    // places: at those places.
    let index_mut = section(|written| write!(written, "{:?}", models.index_mut))?;
    Some(
        Parts::new()
            .with(Input::Registrations, registrations)
            .with(Input::Options, options)
            .with(Input::RegistryFacades, facades)
            .with(Input::NativeOutline, outline)
            .with(Input::Crates, crates)
            .with(Input::IndexMut, index_mut),
    )
}

/// Write what identifies `program`'s package and crates: its package, its
/// entry crate, the project it is built in and the dependencies its
/// manifest names. Not the program's hidden dependencies on the crates
/// whose modules run from source (`__rawr_source_<crate>`), which a growth
/// round adds with the modules it makes: only those modules' texts name
/// them, and each is there while a module that names it is, so a round
/// that makes more modules keeps what every source reads (#2698).
fn write_crates(written: &mut Written, program: &Program) -> std::fmt::Result {
    write_package(
        written,
        (program.package(), program.entry_crate()),
        program.crates(),
    )
}

/// [`write_crates`] of the package `package` whose entry crate is
/// `entry` and whose extern prelude is `crates`.
fn write_package(
    written: &mut Written,
    (package, entry): (&str, Option<&ImmutableString>),
    crates: Option<&rawr_resolve::extern_prelude::Prelude>,
) -> std::fmt::Result {
    write!(written, "{package:?}|{entry:?}|")?;
    let Some(crates) = crates else {
        return written.write_str("none|");
    };
    write!(written, "{:?}|", crates.project())?;
    let own = crates
        .dependencies()
        .iter()
        .filter(|dependency| !rawr_runtime::host::path::through_source_dependency(dependency));
    for dependency in own {
        write!(written, "{dependency:?}|")?;
    }
    Ok(())
}

/// Which reader a declaration's digest is written for.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Reader {
    /// A source's lowering.
    Lowering,
    /// Reveal's reading of a body (`Digest::revealed`).
    Reveal,
}

impl Reader {
    /// Where a walk's list for this reader is among its lists (`Lists`).
    const fn slot(self) -> usize {
        match self {
            Self::Lowering => 0,
            Self::Reveal => 1,
        }
    }
}

/// Write each of `held` into `written`: a template's key alone, its
/// instances aside, an impl's instances aside, whose functions' instances
/// are templates', and no instance method or instance's types. A lowering,
/// a check and a reading of a body each read those as the instances their
/// calls look up, each by its digest (`Instances::looked`), so a save that
/// adds an instance of `Element::from` at a new widget, or of `impl
/// From<Row> for Element`, keeps each lowering and each reading that looks
/// none of them up (D1166.3, D1167.2, #2698).
fn write_held(
    held: &[Held<'_>],
    instances: &instances::Instances,
    written: &mut Written,
) -> std::fmt::Result {
    for held in held {
        match held {
            Held::Template(key, _) => write!(written, "Template({key:?})|")?,
            Held::Impl(_) => write!(written, "Impl|")?,
            held if held.instanced(instances) => {}
            held => write!(written, "{held:?}|")?,
        }
    }
    Ok(())
}

/// Whether `kind` is a `use` that binds no name: a glob, as the `use
/// registry::*;` a made crate module ends with, or a trait's `as _`. What
/// it does is its own module's alone, the names and the traits it puts in
/// scope there (`Use::traits`, which each source's own `resolved` writes
/// by the trait names it resolves): only that module's readings read it,
/// so a growth round that opens a module moves no other source's (#2698).
fn binding_free(kind: &item::Kind) -> bool {
    matches!(kind, item::Kind::Use(declaration) if declaration.bindings.is_empty())
}

/// The number of each declared name (`Declarations::names`).
type Numbers = HashMap<Arc<str>, usize, ahash::RandomState>;

/// The program's declarations, each digested on its own, by the names that
/// reach them. A build of a compile's later round only adds to them
/// (`Declarations::join`, #2698): a declaration keeps its index and a name
/// its number for the compile, so what a walk reached stays where it was.
#[derive(Default)]
struct Declarations {
    /// Each name some declaration declares, by its number.
    names: Numbers,
    /// Each of those names, by its number, and its hash (`name_hash`).
    spelled: Vec<Arc<str>>,
    hashes: Vec<u64>,
    /// The declarations that declare each name, by its number, each with
    /// which texts' names reach it (`Declared`).
    declaring: Vec<Vec<(usize, Declared)>>,
    /// Each source with each declared name its own items declare, which a
    /// `Declared::Native` entry of that name may be the native side of.
    declares: HashSet<(source::Id, usize), ahash::RandomState>,
    declarations: Vec<Declaration>,
    /// What every source reads of them: the declarations no name reaches,
    /// and what the program holds of no item and no name.
    everywhere: [u8; 32],
    /// The declarations no name reaches, whose digests `everywhere` reads
    /// in order, and the digest of what the program holds of no item and
    /// no name, which it reads last (`Everywhere`).
    unnamed: Vec<usize>,
    residual: [u8; 32],
    /// Each module's `use`s that bind no name, a glob as the `use
    /// registry::*;` a made crate module ends with or a trait's `as _`, by
    /// their source, in order, which only that module's own readings read
    /// (`binding_free`).
    own_uses: HashMap<source::Id, Vec<usize>>,
    /// Which declaration each thing the program declares is.
    layout: rawr_runtime::Shared<Layout>,
    /// Where each holding is in the program (`Base::revealed`).
    holders: rawr_runtime::Shared<Holders>,
    /// How each facade entry is declared (`Scopes::entry`).
    natives: Vec<Declared>,
    /// Where each `macro_rules!` definition is.
    macros: Vec<(source::Id, Span)>,
}

/// Which declaration each thing the program declares is, each kind's in
/// the program's order: the items first, then the facade entries, the
/// mirrors, the `macro_rules!` definitions and the std traits, then the
/// functions of impls, what the program holds of no item and the bindings
/// of `use`s. A first build numbers them in that order, and a later round's
/// numbers what it adds after them (`Declarations::join`).
#[derive(Clone, Default)]
struct Layout {
    items: Vec<usize>,
    natives: Vec<usize>,
    mirrors: Vec<usize>,
    macros: Vec<usize>,
    std_traits: Vec<usize>,
    members: Vec<usize>,
    unheld: Vec<usize>,
    bindings: Vec<usize>,
}

impl Layout {
    /// Each declaration, in the order a build of the whole program numbers
    /// them.
    fn order(&self) -> impl Iterator<Item = usize> + '_ {
        [
            &self.items,
            &self.natives,
            &self.mirrors,
            &self.macros,
            &self.std_traits,
            &self.members,
            &self.unheld,
            &self.bindings,
        ]
        .into_iter()
        .flatten()
        .copied()
    }

    /// Each declaration's place in [`Self::order`], by its index.
    fn ranks(&self) -> Vec<usize> {
        let mut ranks = vec![0; self.order().count()];
        for (rank, index) in self.order().enumerate() {
            ranks[index] = rank;
        }
        ranks
    }

    /// The declaration of the item or the impl's function `place`, counted
    /// among the items then the functions (`Holder::Declaration`).
    fn held(&self, place: usize) -> Option<usize> {
        match place.checked_sub(self.items.len()) {
            None => self.items.get(place).copied(),
            Some(offset) => self.members.get(offset).copied(),
        }
    }
}

/// What the declarations of a program are read from
/// (`Declarations::join`).
#[derive(Clone, Copy)]
struct Surface<'p> {
    program: &'p Program,
    tables: &'p instances::Instances,
    outlines: &'p Outlines,
    scopes: &'p Scopes<'p>,
    native: &'p Native,
}

impl<'p> Surface<'p> {
    fn outline(&self, source: source::Id) -> Option<&'p Outline> {
        self.outlines.sources.get(source.index())
    }

    /// The names `shell`, whose impl's functions are at `own`, writes. An
    /// impl's functions write their own names, and a `use`'s bindings its.
    fn item_writes(
        &self,
        shell: &item::Shell,
        own: &[(Span, usize)],
        names: &Numbers,
    ) -> Vec<(usize, By)> {
        if let item::Kind::Use(_) = &shell.kind {
            return Vec::new();
        }
        let own = own.iter().map(|(span, _)| *span).collect::<Vec<_>>();
        self.scopes.writes(
            shell.source,
            self.outline(shell.source)
                .into_iter()
                .flat_map(|outline| outline.identifiers_but(shell.span, &own)),
            names,
        )
    }

    /// The names the function at `span` of an impl of `source` writes.
    fn member_writes(&self, source: source::Id, span: Span, names: &Numbers) -> Vec<(usize, By)> {
        self.scopes.writes(
            source,
            self.outline(source)
                .into_iter()
                .flat_map(|outline| outline.identifiers(span)),
            names,
        )
    }

    /// The names the path of `bound`, a binding of a `use`, writes, but
    /// the other bindings'.
    fn binding_writes(&self, bound: Bound<'_>, names: &Numbers) -> Vec<(usize, By)> {
        let others = bound
            .declaration
            .bindings
            .iter()
            .filter(|other| other.name.span != bound.binding.name.span)
            .map(|other| other.name.span)
            .collect::<Vec<_>>();
        self.scopes.writes(
            bound.shell.source,
            self.outline(bound.shell.source)
                .into_iter()
                .flat_map(|outline| outline.identifiers_but(bound.shell.span, &others)),
            names,
        )
    }

    /// The names `definition` writes. A call expands it in its own module:
    /// what it writes may name any module's.
    fn macro_writes(
        &self,
        definition: &rawr_runtime::macros::Definition,
        names: &Numbers,
    ) -> Vec<(usize, By)> {
        open(
            self.outline(definition.source())
                .into_iter()
                .flat_map(|outline| outline.identifiers(definition.span()))
                .map(|(name, _)| name),
            names,
        )
    }

    /// The names `declared`, a std trait, writes: its supertraits and the
    /// traits its associated types are bound by, whose declarations a
    /// source that reaches it reads too.
    fn std_trait_writes(declared: &item::Trait, names: &Numbers) -> Vec<(usize, By)> {
        open(
            declared
                .supertraits
                .1
                .iter()
                .chain(
                    declared
                        .associated_bounds
                        .iter()
                        .flat_map(|(_, traits)| traits.iter()),
                )
                .map(|name| name.text.as_str()),
            names,
        )
    }

    /// What `path`, a marked type the runner holds as its mirror, reads.
    fn mirror(mirror: (&[ImmutableString], &[ImmutableString])) -> Option<(Digest, String)> {
        let digest = digest(None, |written| write!(written, "{mirror:?}"))?;
        Some((Digest::plain(digest), format!("the mirror {mirror:?}")))
    }

    /// The digest of the std trait `name`, declared `declared`.
    fn std_trait(name: &str, declared: &item::Trait) -> Option<Digest> {
        let declared = required(declared);
        digest(None, |written| write!(written, "{name:?}|{declared:?}")).map(Digest::plain)
    }

    /// The digest of `definition`, whose sources' names are `sources`.
    fn definition(
        &self,
        definition: &rawr_runtime::macros::Definition,
        sources: &[impl AsRef<str>],
    ) -> Option<Digest> {
        let span = definition.span();
        let places = self
            .outline(definition.source())
            .map(|outline| outline.places.between(span.start(), span.end()));
        let source = self.program.source();
        // Its text alone: `source_span` keeps the lines before it, which
        // a declaration a save adds above it would change.
        let text = super::tokens::source_span(source.text_at(definition.source()), span);
        let text = text.trim();
        digest(places.as_ref(), |written| {
            write!(written, "{}|", source.identity_at(definition.source()))?;
            self.program.macros().write_definition(
                definition,
                |source| sources[source.index()].as_ref(),
                written,
            )?;
            write!(written, "{}|{text}", text.len())
        })
        .map(Digest::plain)
    }

    /// The digest of `bound`, a binding of a `use`: its own text, from its
    /// name's place, and the traits the `use` puts in scope by its name.
    fn binding(&self, bound: Bound<'_>) -> Option<Digest> {
        let Bound {
            shell,
            declaration,
            binding,
        } = bound;
        let identity = self.program.source().identity_at(shell.source);
        let places = self.outline(shell.source).map(|outline| {
            outline
                .places
                .between(binding.name.span.start(), binding.name.span.end())
        });
        let traits = declaration
            .traits
            .iter()
            .filter(|name| last(name) == binding.name.text.as_str())
            .collect::<Vec<_>>();
        let mut attributes = declaration.header.attributes.clone();
        meaningful(&mut attributes);
        digest(places.as_ref(), |written| {
            write!(
                written,
                "binding|{identity}|{:?}|{attributes:?}|{:?}|{binding:?}|{traits:?}|",
                shell.key, declaration.header.visibility,
            )
        })
        .map(Digest::plain)
    }
}

/// One binding of a `use`, a declaration of its own, which its name
/// reaches as it reaches the `use`, whose own declaration is its header
/// alone: a body that names `Element` reads `Element`'s binding, not the
/// binding of each other name the `use` lists, which a growth round's made
/// module resolves otherwise (#2698).
#[derive(Clone, Copy)]
struct Bound<'p> {
    shell: &'p item::Shell,
    declaration: &'p item::Use,
    binding: &'p item::Binding,
}

impl<'p> Bound<'p> {
    /// Each binding of the `use`s of `items`, in order.
    fn all(items: &[&'p item::Shell]) -> Vec<Self> {
        items
            .iter()
            .copied()
            .filter_map(|shell| match &shell.kind {
                item::Kind::Use(declaration) => Some((shell, declaration)),
                _ => None,
            })
            .flat_map(|(shell, declaration)| {
                declaration.bindings.iter().map(move |binding| Self {
                    shell,
                    declaration,
                    binding,
                })
            })
            .collect()
    }
}

/// What `program` holds of its declarations, as a build reads it
/// (`Declarations::join`): of each item and each function of an impl, of
/// no item, by the names it is known by, and of neither.
struct Holdings<'p> {
    items: Vec<&'p item::Shell>,
    members: Vec<(usize, Span, &'p item::Function)>,
    members_of: HashMap<usize, Vec<(Span, usize)>>,
    held: Vec<Vec<Held<'p>>>,
    /// What the program holds of no item, each a declaration of its own,
    /// which the names it is known by reach: a method by its name, its
    /// type's and its trait's, a type, a template or a native call by its
    /// own. A growth round that adds one keeps what each source that names
    /// none of them reads, rather than what every source reads (#2698).
    unheld: Vec<NamedHeld<'p>>,
    /// What it holds of no item and no name, an impl's instances held by no
    /// item, which every source reads.
    unnamed: Vec<Held<'p>>,
    holders: Holders,
}

impl<'p> Holdings<'p> {
    fn of((program, tables): (&'p Program, &'p instances::Instances)) -> Self {
        let Holding {
            items,
            indices,
            members,
            members_of,
            held: Holds { held, at, unheld },
        } = Holding::of((program, tables));
        let (unheld, unnamed) = named_holdings(unheld, tables);
        let holders = Holders::new(&indices, &members, (&held, at), (&unheld, &unnamed));
        Self {
            items,
            members,
            members_of,
            held,
            unheld,
            unnamed: unnamed.into_iter().map(|(_, held)| held).collect(),
            holders,
        }
    }

    /// The functions of the impl that is the item `index`, each with its
    /// place.
    fn functions(&self, index: usize) -> &[(Span, usize)] {
        self.members_of.get(&index).map_or(&[], Vec::as_slice)
    }
}

/// A declaration's digests: as a source's lowering and reveal's reading of
/// a body read it, its instances aside (`write_held`), and as each reads a
/// struct with a private field in another module (#1755).
#[derive(Clone, Copy, PartialEq, serde::Deserialize, serde::Serialize)]
#[cfg_attr(test, derive(Debug))]
struct Digest {
    lowering: [u8; 32],
    /// As reveal reads a struct with a private field in another module,
    /// whose bodies can't name the field: without it.
    outside: Option<[u8; 32]>,
    /// As a lowering in another module reads a struct with a private field
    /// of a plain type (`plain`): without it, when nothing the lowering
    /// asks of the struct's type answers otherwise for it (`lowered`).
    lowered: Option<[u8; 32]>,
    /// As an instance of a crate-source module's template reads a program
    /// struct or enum its types name, whose body reads it through its
    /// bounds alone (`bounded`, D1188.3): without its plain fields and
    /// payloads. `None` when it reads it as `lowering`.
    #[serde(default)]
    bounded: Option<[u8; 32]>,
}

impl Digest {
    /// A declaration reveal reads as a lowering does.
    const fn plain(lowering: [u8; 32]) -> Self {
        Self {
            lowering,
            outside: None,
            lowered: None,
            bounded: None,
        }
    }
}

/// One declaration: an item and what the program resolved of it.
#[derive(Clone)]
struct Declaration {
    digest: Digest,
    /// What a miss calls it: its name and where it is (`Lookup`).
    label: Arc<str>,
    /// The source that declares it, whose module and those below it see
    /// its private fields.
    source: Option<source::Id>,
    /// It is a std trait the program's items name (`Program::
    /// std_traits`), which no source declares.
    std_trait: bool,
    /// The numbers of the declared names its declaration writes, which a
    /// source that reaches it reaches too, each as its text names it
    /// (`By`).
    writes: Vec<(usize, By)>,
    /// Which kind of declaration it is (`Ident`).
    category: Category,
    /// The numbers of the names it declares, each with which texts' names
    /// reach it.
    declares: Box<[(usize, Declared)]>,
    /// Where an item, an impl's function or a binding is and what the
    /// program holds of it, by which a later first build reuses its digest
    /// (`Reusing`).
    held: Option<HeldAt>,
}

/// One new declaration as `Declarations::join` reads it.
struct Reading {
    digest: Digest,
    label: String,
    source: Option<source::Id>,
    writes: Vec<(usize, By)>,
    category: Category,
    held: Option<HeldAt>,
}

impl Reading {
    /// One of `category` no source declares, which writes no name.
    fn unplaced(category: Category, digest: Digest, label: String) -> Self {
        Self {
            digest,
            label,
            source: None,
            writes: Vec::new(),
            category,
            held: None,
        }
    }
}

/// The names the std trait `name`, declared `declared`, is reached by: its
/// own and those of its functions and associated types.
fn std_trait_names<'n>(name: &'n str, declared: &'n item::Trait) -> impl Iterator<Item = &'n str> {
    std::iter::once(name)
        .chain(
            declared
                .functions
                .iter()
                .map(|function| function.name.text.as_str()),
        )
        .chain(declared.associated.iter().map(|name| name.text.as_str()))
}

/// Which texts' names reach a declaration that declares them (#1886).
#[derive(Clone, Copy, Eq, PartialEq)]
enum Declared {
    /// A name its source writes alone, or one any text names through a
    /// path or an import that may lead there: an item, or an impl of its
    /// source's own type.
    In(source::Id),
    /// An entry of a facade outside every source's module: a name a source
    /// writes alone reaches it only when one of its own items declares the
    /// name, as the entry may be that item's native side.
    Native,
    /// Any name: an impl of another module's or a crate's type or trait, a
    /// `macro_rules!`, which a call names in any module, a mirror, or an
    /// impl entry of a facade.
    Any,
}

/// How a text names a declared name (`Scopes::reach`).
#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
enum By {
    /// Through a path or an import that may lead to any module.
    Open,
    /// Alone in this source, or through a path that stays in it.
    Local(source::Id),
    /// Through a crate of the extern prelude, the program's own and its
    /// path crates aside: it reaches only what any name reaches.
    Foreign,
}

impl By {
    /// Write it into `digest` (`Declarations::key`).
    fn write(self, digest: &mut Sha256) {
        match self {
            Self::Open => digest.update([0]),
            Self::Local(source) => {
                digest.update([1]);
                digest.update(source.index().to_le_bytes());
            }
            Self::Foreign => digest.update([2]),
        }
    }
}

impl Declaration {
    /// Write what a walk reads of it into `digest` (`Declarations::key`):
    /// its source and the names it writes, not its digests, which a walk's
    /// reading sums (`Declarations::read`).
    fn write(&self, digest: &mut Sha256) {
        match self.source {
            Some(source) => {
                digest.update([1]);
                digest.update(source.index().to_le_bytes());
            }
            None => digest.update([0]),
        }
        digest.update([u8::from(self.std_trait)]);
        digest.update(self.writes.len().to_le_bytes());
        for (name, by) in &self.writes {
            digest.update(name.to_le_bytes());
            by.write(digest);
        }
    }
}

impl Declared {
    /// Write it into `digest` (`Declarations::key`).
    fn write(self, digest: &mut Sha256) {
        match self {
            Self::In(source) => {
                digest.update([0]);
                digest.update(source.index().to_le_bytes());
            }
            Self::Native => digest.update([1]),
            Self::Any => digest.update([2]),
        }
    }

    /// Whether a name written as `by` reaches a declaration of it declared
    /// so; `declares` says whether a source's own items declare it.
    fn reached(self, by: By, declares: impl FnOnce(source::Id) -> bool) -> bool {
        match (by, self) {
            (By::Open, _) | (_, Self::Any) => true,
            (By::Local(source), Self::In(declared)) => source == declared,
            (By::Local(source), Self::Native) => declares(source),
            (By::Foreign, _) => false,
        }
    }
}

/// What a build of a compile's later round added to the declarations of
/// the last (`Declarations::join`).
struct Joined {
    /// The first declaration it added: each from it on is new.
    from: usize,
    /// The first name it numbered: each from it on is one only new
    /// declarations declare.
    names: usize,
    /// Each declaration that was and that now writes a name only new ones
    /// declare, in order.
    rewritten: Vec<usize>,
}

impl Declarations {
    /// The number of the declared name `name`, numbered now when no
    /// declaration declared it.
    fn number(&mut self, name: &str) -> usize {
        if let Some(number) = self.names.get(name) {
            return *number;
        }
        let number = self.spelled.len();
        let spelled = Arc::<str>::from(name);
        self.names.insert(Arc::clone(&spelled), number);
        self.spelled.push(spelled);
        self.hashes.push(name_hash(name));
        self.declaring.push(Vec::new());
        number
    }

    /// The declaration `index` declares `names`, each with which texts'
    /// names reach it: each by its number.
    fn declare<'n>(
        &mut self,
        index: usize,
        names: impl IntoIterator<Item = (&'n str, Declared)>,
    ) -> Box<[(usize, Declared)]> {
        names
            .into_iter()
            .map(|(name, declared)| {
                let number = self.number(name);
                self.declaring[number].push((index, declared));
                (number, declared)
            })
            .collect()
    }

    /// Whether `holdings`, a later round's of the program these are of,
    /// only add to these, as a compile's rounds do: each kind's
    /// declarations then are where they were among its kind's now.
    /// The first that isn't, by what it is, when they don't. `None` when
    /// what one reads can't be written.
    fn precede(&self, surface: Surface<'_>, holdings: &Holdings<'_>) -> Option<Result<(), String>> {
        let Surface {
            program,
            scopes,
            native,
            ..
        } = surface;
        let (was, now) = (&*self.holders, &holdings.holders);
        if !now.items.starts_with(&was.items) {
            return Some(Err("its items".into()));
        }
        if !now.members.starts_with(&was.members) {
            return Some(Err("its impls' functions".into()));
        }
        let held = now.unheld.iter().collect::<HashSet<_>>();
        if let Some(offset) = was.unheld.iter().position(|at| !held.contains(at)) {
            let label = &self.declarations[self.layout.unheld[offset]].label;
            return Some(Err(label.to_string()));
        }
        let entries = native.entries();
        if self.natives.len() != entries.len()
            || !self
                .natives
                .iter()
                .zip(&self.layout.natives)
                .zip(entries)
                .all(|((declared, index), entry)| {
                    *declared == scopes.entry(entry)
                        && self.declarations[*index].digest.lowering == *entry.digest()
                })
        {
            return Some(Err("its own facades' entries".into()));
        }
        let mut definitions = program
            .macros()
            .definitions()
            .map(|definition| (definition.source(), definition.span()));
        if !self
            .macros
            .iter()
            .all(|at| definitions.next().as_ref() == Some(at))
        {
            return Some(Err("its macros".into()));
        }
        if self.layout.mirrors.len() != program.mirrors().len() {
            return Some(Err("its mirrors".into()));
        }
        for (index, mirror) in self.layout.mirrors.iter().zip(program.mirrors()) {
            let (digest, label) = Surface::mirror((&mirror.0[..], &mirror.1[..]))?;
            let was = &self.declarations[*index];
            if was.digest != digest || *was.label != *label {
                return Some(Err(label));
            }
        }
        // A piece may name a std trait the program didn't.
        for index in &self.layout.std_traits {
            let was = &self.declarations[*index];
            let held = self
                .std_trait_name(*index)
                .and_then(|name| program.std_traits().get_key_value(name));
            let Some((name, declared)) = held else {
                return Some(Err(was.label.to_string()));
            };
            if was.digest != Surface::std_trait(name, declared)?
                || !was
                    .declares
                    .iter()
                    .map(|(number, _)| &*self.spelled[*number])
                    .eq(std_trait_names(name, declared))
            {
                return Some(Err(was.label.to_string()));
            }
        }
        Some(Ok(()))
    }

    /// The name of the std trait that is the declaration `index`, the first
    /// it declares (`std_trait_names`).
    fn std_trait_name(&self, index: usize) -> Option<&str> {
        let (number, _) = self.declarations.get(index)?.declares.first()?;
        self.spelled.get(*number).map(AsRef::as_ref)
    }

    /// Add to these what `holdings`, the program's `surface` is of, holds
    /// beside them: every declaration, when there are none yet. These
    /// precede it ([`Self::precede`]), and each that is as it was is as it
    /// was read; one of `stale`, whose outputs were revealed since, one
    /// whose holdings moved, and one that writes a name only new ones
    /// declare are read again (`Base::extend`). An item whose digest
    /// `digesting` holds as it is now isn't digested again.
    fn join(
        &mut self,
        surface: Surface<'_>,
        holdings: Holdings<'_>,
        (digesting, reusing): (&mut Digesting<'_, '_>, &mut Reusing),
        stale: &HashSet<usize>,
    ) -> Option<Joined> {
        let Surface {
            program,
            tables,
            outlines,
            scopes,
            native,
        } = surface;
        let from = self.declarations.len();
        let names = self.spelled.len();
        let mut layout = rawr_runtime::Shared::unwrap_or_clone(std::mem::take(&mut self.layout));
        let was = std::mem::take(&mut self.holders);
        let then = |kind: &[usize]| kind.len();
        let (items_then, members_then, bindings_then, macros_then) = (
            then(&layout.items),
            then(&layout.members),
            then(&layout.bindings),
            then(&layout.macros),
        );

        // Each new declaration's number and the names it declares, before
        // any is read: one writes a name another declares.
        let mut declares = Vec::new();
        let mut next = from;
        let mut put = |kind: &mut Vec<usize>, declared: Box<[(usize, Declared)]>| {
            kind.push(next);
            declares.push(declared);
            next += 1;
            next
        };
        let mut index = from;
        for shell in &holdings.items[items_then..] {
            let named = declared_names(&shell.kind, shell.source, scopes.namespace(shell.source));
            if named.is_empty() && !binding_free(&shell.kind) {
                self.unnamed.push(index);
            } else if binding_free(&shell.kind) {
                self.own_uses.entry(shell.source).or_default().push(index);
            }
            let declared = self.declare(index, named);
            // The name of its source's own item, which a facade entry of
            // that name may be the native side of.
            if let item::Kind::Struct(_)
            | item::Kind::Enum(_)
            | item::Kind::Trait(_)
            | item::Kind::Function(_) = &shell.kind
                && let Some((number, _)) = declared.first()
            {
                self.declares.insert((shell.source, *number));
            }
            index = put(&mut layout.items, declared);
        }
        // Each entry of the program's own facades, after the items. One no
        // name reaches is in what every source reads of them.
        for entry in &native.entries()[layout.natives.len()..] {
            let how = scopes.entry(entry);
            self.natives.push(how);
            let declared = self.declare(index, entry.names().map(|name| (name, how)));
            index = put(&mut layout.natives, declared);
        }
        // Each marked type the runner holds as its mirror, after them: by
        // its name, as a source that holds a value of it names the type or
        // reaches a declaration that does (#1740).
        for (path, rust) in program.mirrors().iter().skip(layout.mirrors.len()) {
            let named = path.last().into_iter().chain(rust.last());
            let declared = self.declare(index, named.map(|name| (name.as_str(), Declared::Any)));
            index = put(&mut layout.mirrors, declared);
        }
        // Each `macro_rules!` definition, after them: by its name, as a
        // call writes it (#1730).
        for definition in program.macros().definitions().skip(macros_then) {
            self.macros.push((definition.source(), definition.span()));
            let declared = self.declare(index, [(definition.name(), Declared::Any)]);
            index = put(&mut layout.macros, declared);
        }
        // Each std trait the program's items name, after them: by its
        // name and those of its functions and associated types, as a
        // source that names the trait, calls one of its methods or reaches
        // an impl of it does. A growth round's crate module that names
        // another std trait keeps what each source that reaches none of
        // it reads (#2698).
        let known = layout
            .std_traits
            .iter()
            .filter_map(|index| Some((self.std_trait_name(*index)?.to_owned(), *index)))
            .collect::<HashMap<_, _>>();
        let mut std_traits = Vec::with_capacity(program.std_traits().len());
        let mut std_traits_new = Vec::new();
        for (name, declared) in program.std_traits() {
            if let Some(index) = known.get(name.as_str()) {
                std_traits.push(*index);
                continue;
            }
            std_traits_new.push((name, declared));
            let named = std_trait_names(name, declared).map(|name| (name, Declared::Any));
            let declares = self.declare(index, named);
            index = put(&mut std_traits, declares);
        }
        layout.std_traits = std_traits;
        // Each function of an impl, after them: by its name, which
        // a call writes in any module.
        for (_, _, function) in &holdings.members[members_then..] {
            let declared = self.declare(index, [(function.name.text.as_str(), Declared::Any)]);
            index = put(&mut layout.members, declared);
        }
        // What the program holds of no item, in the program's order, each
        // that was where it was.
        let mut unheld = Vec::with_capacity(holdings.unheld.len());
        let mut unheld_new = Vec::new();
        let known = was
            .unheld
            .iter()
            .zip(&layout.unheld)
            .map(|(at, index)| (at, *index))
            .collect::<HashMap<_, _>>();
        for (offset, (named, at, _)) in holdings.unheld.iter().enumerate() {
            if let Some(index) = known.get(at) {
                unheld.push(*index);
                continue;
            }
            unheld_new.push(offset);
            let declared = self.declare(index, named.iter().map(|name| (*name, Declared::Any)));
            index = put(&mut unheld, declared);
        }
        layout.unheld = unheld;
        let bindings = Bound::all(&holdings.items);
        for bound in &bindings[bindings_then..] {
            let how = Declared::In(bound.shell.source);
            let declared = self.declare(index, [(bound.binding.name.text.as_str(), how)]);
            index = put(&mut layout.bindings, declared);
        }

        // Each declaration that was whose holdings aren't where they were
        // or hold an output revealed since is digested again.
        let moved = |place_then: usize, place: usize, index: usize| {
            stale.contains(&index) || was.held.get(place_then) != holdings.holders.held.get(place)
        };
        for (offset, shell) in holdings.items.iter().enumerate().take(items_then) {
            let index = layout.items[offset];
            if moved(offset, offset, index) {
                let held = &holdings.held[offset];
                let outline = surface.outline(shell.source);
                let digest = item_digest(digesting, (program, tables), outline, shell, held)?;
                self.declarations[index].digest = digest;
                self.declarations[index].held = Some((shell.span, held_key(held, tables)?));
            }
        }
        for (offset, member) in holdings.members.iter().enumerate().take(members_then) {
            let index = layout.members[offset];
            let place = holdings.items.len() + offset;
            if moved(items_then + offset, place, index) {
                let (item, span, function) = *member;
                let shell = holdings.items[item];
                let held = &holdings.held[place];
                let digest = member_digest(
                    digesting,
                    (program, tables),
                    surface.outline(shell.source),
                    (shell, span, function),
                    held,
                )?;
                self.declarations[index].digest = digest;
                self.declarations[index].held = Some((span, held_key(held, tables)?));
            }
        }
        for (offset, index) in layout.unheld.iter().enumerate() {
            if stale.contains(index) {
                let (_, _, held) = &holdings.unheld[offset];
                self.declarations[*index].digest =
                    holding_digest(std::slice::from_ref(held), tables)?;
            }
        }

        // Each that was and whose text writes a name only new ones declare
        // writes it too.
        let mut rewritten = Vec::new();
        if from > 0 && self.spelled.len() > names {
            let fresh = outlines
                .sources
                .iter()
                .map(|outline| {
                    self.spelled[names..]
                        .iter()
                        .any(|name| !outline.mentions(name).is_empty())
                })
                .collect::<Vec<_>>();
            let fresh = |source: source::Id| fresh.get(source.index()) == Some(&true);
            let mut write = |index: usize, writes: Vec<(usize, By)>| {
                let declaration = &mut self.declarations[index];
                if declaration.writes != writes {
                    declaration.writes = writes;
                    rewritten.push(index);
                }
            };
            for (offset, shell) in holdings.items.iter().enumerate().take(items_then) {
                if fresh(shell.source) {
                    let own = holdings.functions(offset);
                    let writes = surface.item_writes(shell, own, &self.names);
                    write(layout.items[offset], writes);
                }
            }
            for (index, entry) in layout.natives.iter().zip(native.entries()) {
                write(*index, open(entry.writes(), &self.names));
            }
            for (index, definition) in layout.macros[..macros_then]
                .iter()
                .zip(program.macros().definitions())
            {
                if fresh(definition.source()) {
                    write(*index, surface.macro_writes(definition, &self.names));
                }
            }
            for (index, (_, declared)) in layout.std_traits.iter().zip(program.std_traits()) {
                if *index < from {
                    write(*index, Surface::std_trait_writes(declared, &self.names));
                }
            }
            for (offset, (item, span, _)) in holdings.members.iter().enumerate().take(members_then)
            {
                let source = holdings.items[*item].source;
                if fresh(source) {
                    let writes = surface.member_writes(source, *span, &self.names);
                    write(layout.members[offset], writes);
                }
            }
            for (offset, bound) in bindings.iter().enumerate().take(bindings_then) {
                if fresh(bound.shell.source) {
                    let writes = surface.binding_writes(*bound, &self.names);
                    write(layout.bindings[offset], writes);
                }
            }
            rewritten.sort_unstable();
        }

        // Each new declaration, in the order of its number.
        let mut declares = declares.into_iter();
        let mut add = |declarations: &mut Vec<Declaration>, read: Reading| {
            let declares = declares
                .next()
                .expect("each new declaration was numbered as it is read");
            declarations.push(Declaration {
                digest: read.digest,
                label: read.label.into(),
                source: read.source,
                std_trait: read.category == Category::StdTrait,
                writes: read.writes,
                category: read.category,
                declares,
                held: read.held,
            });
        };
        let identity = |source: source::Id| program.source().identity_at(source);
        for (offset, shell) in holdings.items.iter().enumerate().skip(items_then) {
            let held = &holdings.held[offset];
            let at = (shell.span, held_key(held, tables)?);
            let digest = reusing.digest((shell.source, Category::Item), at, || {
                let outline = surface.outline(shell.source);
                item_digest(digesting, (program, tables), outline, shell, held)
            })?;
            let named = shell
                .key
                .as_ref()
                .map_or_else(|| unkeyed(&shell.kind), |key| format!("`{}`", key.name()));
            let read = Reading {
                digest,
                label: format!("{named} in {}", identity(shell.source)),
                source: Some(shell.source),
                writes: surface.item_writes(shell, holdings.functions(offset), &self.names),
                category: Category::Item,
                held: Some(at),
            };
            add(&mut self.declarations, read);
        }
        if from == 0 {
            for entry in native.entries() {
                let label = format!(
                    "the facade entry `{}`",
                    entry.names().next().unwrap_or_default()
                );
                let read = Reading {
                    writes: open(entry.writes(), &self.names),
                    ..Reading::unplaced(Category::Native, Digest::plain(*entry.digest()), label)
                };
                add(&mut self.declarations, read);
            }
            for mirror in program.mirrors() {
                let (digest, label) = Surface::mirror((&mirror.0[..], &mirror.1[..]))?;
                let read = Reading::unplaced(Category::Mirror, digest, label);
                add(&mut self.declarations, read);
            }
        }
        if macros_then < layout.macros.len() {
            let sources = super::naming::source_names(program);
            for definition in program.macros().definitions().skip(macros_then) {
                let source = definition.source();
                let label = format!("`{}!` in {}", definition.name(), identity(source));
                let digest = surface.definition(definition, &sources)?;
                let read = Reading {
                    source: Some(source),
                    writes: surface.macro_writes(definition, &self.names),
                    ..Reading::unplaced(Category::Macro, digest, label)
                };
                add(&mut self.declarations, read);
            }
        }
        for (name, declared) in std_traits_new {
            let digest = Surface::std_trait(name, declared)?;
            let label = format!("the std trait `{name}`");
            let read = Reading {
                writes: Surface::std_trait_writes(declared, &self.names),
                ..Reading::unplaced(Category::StdTrait, digest, label)
            };
            add(&mut self.declarations, read);
        }
        for (offset, member) in holdings.members.iter().enumerate().skip(members_then) {
            let (item, span, function) = *member;
            let shell = holdings.items[item];
            let held = &holdings.held[holdings.items.len() + offset];
            let at = (span, held_key(held, tables)?);
            let digest = reusing.digest((shell.source, Category::Member), at, || {
                member_digest(
                    digesting,
                    (program, tables),
                    surface.outline(shell.source),
                    (shell, span, function),
                    held,
                )
            })?;
            let read = Reading {
                digest,
                label: format!("`{}` in {}", function.name.text, identity(shell.source)),
                source: Some(shell.source),
                writes: surface.member_writes(shell.source, span, &self.names),
                category: Category::Member,
                held: Some(at),
            };
            add(&mut self.declarations, read);
        }
        for offset in unheld_new {
            let (named, _, held) = &holdings.unheld[offset];
            let label = format!("what the program holds of no item, `{}`", named[0]);
            let digest = holding_digest(std::slice::from_ref(held), tables)?;
            let read = Reading {
                source: match held {
                    Held::Method(definition) => Some(definition.source()),
                    _ => None,
                },
                ..Reading::unplaced(Category::Unheld, digest, label)
            };
            add(&mut self.declarations, read);
        }
        // A later round's build reuses no earlier one's: what its pieces
        // bind is digested beside one another, each thread writing sources
        // and facades as this one does (`Base::extend`).
        let digested = if from > 0 {
            let names = super::naming::source_names(program);
            super::wave::each_with(
                &bindings[bindings_then..],
                || std::rc::Rc::<[Box<str>]>::from(names.clone()),
                |names, bound| {
                    rawr_runtime::program::source::named(std::rc::Rc::clone(names), || {
                        rawr_runtime::host::facade::Fingerprint::rooted(|| surface.binding(*bound))
                    })
                },
            )
        } else {
            Vec::new()
        };
        let mut digested = digested.into_iter();
        for bound in &bindings[bindings_then..] {
            let source = bound.shell.source;
            // What a source whose resolution and text are as they were
            // binds is as it was.
            let at = (bound.binding.name.span, [0; 32]);
            let digest = match digested.next() {
                Some(digest) => digest?,
                None => {
                    reusing.digest((source, Category::Binding), at, || surface.binding(*bound))?
                }
            };
            let read = Reading {
                digest,
                label: format!(
                    "the import `{}` in {}",
                    bound.binding.name.text,
                    identity(source)
                ),
                source: Some(source),
                writes: surface.binding_writes(*bound, &self.names),
                category: Category::Binding,
                held: Some(at),
            };
            add(&mut self.declarations, read);
        }

        self.residual = digest(None, |written| {
            write_held(&holdings.unnamed, tables, written)
        })?;
        let mut everywhere = Sha256::new();
        for index in &self.unnamed {
            everywhere.update(self.declarations[*index].digest.lowering);
        }
        everywhere.update(self.residual);
        self.everywhere = everywhere.finalize().into();
        self.layout = rawr_runtime::Shared::new(layout);
        self.holders = rawr_runtime::Shared::new(holdings.holders);
        Some(Joined {
            from,
            names,
            rewritten,
        })
    }

    /// The digests of the declarations of `source`'s own `use`s that bind
    /// no name, in order; `None` when it has none.
    fn own_uses(&self, source: source::Id) -> Option<[u8; 32]> {
        let uses = self.own_uses.get(&source)?;
        let mut written = Sha256::new();
        for index in uses {
            written.update(self.declarations[*index].digest.lowering);
        }
        Some(written.finalize().into())
    }

    /// Each source's items', impls' functions' and bindings' digests, by
    /// the source, which a later first build reuses (`Reusing`).
    fn digested(&self) -> HashMap<source::Id, SourceDigests> {
        let mut digested = HashMap::<source::Id, SourceDigests>::new();
        for index in self.layout.order() {
            let declaration = &self.declarations[index];
            if let Some((source, held)) = declaration.source.zip(declaration.held) {
                digested
                    .entry(source)
                    .or_default()
                    .of_mut(declaration.category)
                    .push((held, declaration.digest));
            }
        }
        digested
    }

    /// Each source's walks, by its index: what its lowering reaches, and
    /// what its bodies' reveal reaches, of the declarations its outline's
    /// names reach. `namespaces` holds each source's module, which sees
    /// the private fields of its own structs and those of the modules
    /// above it; with `drops`, a lowering reads every struct whole. A
    /// crate-source module's walk reaches no declaration of the program's
    /// own sources: a crate's text names its own modules alone, and the
    /// program's types reach it only through the types its templates are
    /// instanced at (`Interface::of`, D1167.2). Each walk `kept` holds,
    /// by its place among the sources' then the functions', is kept as it
    /// is, with the names it asked, and every other is walked (#2698).
    /// Beside them, what each walk that grew added (`Grew`), by its place.
    fn walked(
        &self,
        (outlines, scoped): (&Outlines, &[Scoped]),
        scopes: &Scopes<'_>,
        namespaces: &BTreeMap<source::Id, &rawr_resolve::Namespace>,
        drops: bool,
        (kept, added): (Vec<Option<KeptWalk>>, &[usize]),
    ) -> (Walked, Grown) {
        let closures = Closures::default();
        let growing = Growing::of(self, added, &kept);
        let mentioned = outlines
            .sources
            .iter()
            .enumerate()
            .map(|(index, outline)| (source::Id::from_index(index), &outline.mentioned[..]))
            .chain(
                scoped
                    .iter()
                    .map(|item| (item.source, item.mentioned.as_slice())),
            )
            .collect::<Vec<_>>();
        let mut walks = kept
            .iter()
            .map(|kept| {
                let kept = kept.as_ref().filter(|kept| !kept.grows)?;
                Some(((kept.reached.clone(), Arc::clone(&kept.asked)), None))
            })
            .collect::<Vec<_>>();
        walks.resize_with(mentioned.len(), || None);
        let wanted = (0..mentioned.len())
            .filter(|index| walks[*index].is_none())
            .collect::<Vec<_>>();
        // No walk reads another, so the ones walked again walk beside one
        // another.
        let walked = super::wave::each_with(
            &wanted,
            || Walk::new(self),
            |walk, &index| {
                let (source, mentioned) = mentioned[index];
                let kept = kept.get(index).cloned().flatten();
                // Another module's struct, unless the source is that module
                // or below it: as the source's lowering reads it, without
                // its private fields of a plain type, and as its bodies'
                // reveal reads it, without its private fields.
                let here = namespaces.get(&source);
                let outside = |declared: source::Id| {
                    declared != source
                        && !here
                            .zip(namespaces.get(&declared))
                            .is_some_and(|(here, declared)| here.sees_private(declared))
                };
                let crate_source = |declared: source::Id| {
                    namespaces
                        .get(&declared)
                        .is_some_and(|namespace| opened(namespace))
                };
                let start = Start {
                    source,
                    scopes,
                    mentioned,
                    within: here
                        .is_some_and(|here| opened(here))
                        .then_some(&crate_source),
                };
                if let (Some(kept), Some(growing)) = (kept, growing.as_ref()) {
                    let (walked, grew) = self.grown(
                        start,
                        (&mut *walk, &closures),
                        (growing, kept),
                        ((!drops).then_some(&outside), &outside),
                    );
                    return (walked, Some(grew));
                }
                // Each name it asked of the declarations, whether one
                // declares it or not.
                let mut asked = mentioned
                    .iter()
                    .map(|(name, _)| name_hash(name))
                    .collect::<Vec<_>>();
                let lowering = self.reached(
                    start,
                    (&mut *walk, &mut asked),
                    (!drops).then_some(&outside),
                );
                let reveal = self.reached(start, (&mut *walk, &mut asked), Some(&outside));
                asked.sort_unstable();
                asked.dedup();
                (((lowering, reveal), asked.into()), None)
            },
        );
        for (index, walk) in wanted.into_iter().zip(walked) {
            walks[index] = Some(walk);
        }
        let (mut walks, grew): (Vec<_>, Vec<_>) = walks.into_iter().flatten().unzip();
        let items = walks.split_off(outlines.sources.len());
        let (sources, mut asked): (Vec<_>, Vec<_>) = walks.into_iter().unzip();
        let (items, items_asked): (Vec<_>, Vec<_>) = items.into_iter().unzip();
        asked.extend(items_asked);
        let walked = rawr_runtime::Shared::new(Walks {
            sources: sources.into(),
            items: items.into(),
            asked: asked.into(),
        });
        let grown = Grown {
            walks: grew,
            #[cfg(any(test, feature = "test-fixtures"))]
            closures: closures.len(),
        };
        (walked, grown)
    }

    /// `kept`, a walk from `start` of the declarations as they were, grown
    /// by what the new declarations `growing` holds reach (#2698). A walk
    /// reaches the closure of the names it sees, so one whose declarations
    /// each declare and write as they did reaches what it reached and, from
    /// each name it saw that a new declaration declares, the new one and
    /// what that one's names reach in turn: what walking it again reaches.
    /// The names it saw are those its text writes and those the
    /// declarations it reached write, as `outside`'s two readers see them.
    /// What the new declarations it sees reach is walked once for every
    /// walk that sees the same ones (`Closures`). Beside it, what it
    /// added (`Grew`).
    fn grown(
        &self,
        start: Start<'_, '_>,
        (walk, closures): (&mut Walk, &Closures),
        (growing, kept): (&Growing, KeptWalk),
        (lowering, reveal): (Option<Outside<'_>>, Outside<'_>),
    ) -> (Reaches, Grew) {
        let Start {
            source,
            scopes,
            mentioned,
            within,
        } = start;
        let (was_lowering, was_reveal) = kept.reached;
        // Each name a new declaration declares that the walk saw, as it
        // saw it: one its text writes, or one a declaration it reached
        // writes, found in what it reached by halves.
        let mut seen = Vec::new();
        for &number in &growing.names {
            // Its text's names are each among those it asked.
            if kept.asked.binary_search(&self.hashes[number]).is_ok() {
                let name = &*growing.spelled[number];
                for (_, head) in named(mentioned, name) {
                    seen.push((number, scopes.reach(source, name, head).by(source)));
                }
            }
            // Each way a declaration it reached writes the name, once.
            let Some(writing) = growing.writers.get(&number) else {
                continue;
            };
            for (by, writers) in writing {
                if writers.iter().any(|writer| was_lowering.holds(*writer)) {
                    seen.push((number, *by));
                }
            }
        }
        seen.sort_unstable();
        seen.dedup();
        // A walk that saw no new declaration's name reaches what it
        // reached and asked what it asked: it costs the names it saw, never
        // what it reached (#2698).
        let from = kept.from;
        if seen.is_empty() {
            let grew = Grew {
                from,
                lowering: Box::default(),
                reveal: Box::default(),
            };
            return (((was_lowering, was_reveal), kept.asked), grew);
        }
        // The new declarations the names it saw reach. Each declaration
        // that was and that such a name reaches the walk reached before,
        // as it saw the name then, as its text or a declaration it
        // reached wrote it.
        let mut hit = Vec::new();
        for &(name, by) in &seen {
            let Some(declaring) = growing.declaring.get(&name) else {
                continue;
            };
            for &(index, declared) in declaring {
                let declaration = &self.declarations[index];
                if !declared.reached(by, |source| self.declares.contains(&(source, name))) {
                    continue;
                }
                if let (Some(within), Some(declared)) = (within, declaration.source)
                    && !within(declared)
                {
                    continue;
                }
                hit.push(index);
            }
        }
        hit.sort_unstable();
        hit.dedup();
        let closure = closures.of(self, walk, (hit, within));
        // What it reaches now that it didn't: the closure's declarations
        // it didn't reach. Both are in order, so one pass over each finds
        // them.
        let found = was_lowering.missing(&closure.reached);
        let mut names: Vec<u64> = seen.iter().map(|(name, _)| self.hashes[*name]).collect();
        names.sort_unstable();
        names.dedup();
        let asked = merged(&merged(&kept.asked, &names), &closure.names);
        let entries = |outside: Option<Outside<'_>>| -> Box<[u64]> {
            found
                .iter()
                .map(|index| {
                    let unseen = outside.is_some_and(|outside| {
                        self.declarations[*index].source.is_some_and(outside)
                    });
                    Reached::entry(*index, unseen)
                })
                .collect()
        };
        let (added_lowering, added_reveal) = (entries(lowering), entries(Some(reveal)));
        let grow = |was: Reached, added: &[u64]| {
            if added.is_empty() {
                return was;
            }
            Reached(merged(&was.0, added).into())
        };
        let lowering = grow(was_lowering, &added_lowering);
        let reveal = grow(was_reveal, &added_reveal);
        let grew = Grew {
            from,
            lowering: added_lowering,
            reveal: added_reveal,
        };
        (((lowering, reveal), asked.into()), grew)
    }

    /// What `walked` reads, and so what its walks are made from: the
    /// names each source's outline writes and its imports (`Outline::
    /// names`), the names each source's own items declare, each source's
    /// module, the crates a path may start with, each declared name with
    /// the declarations that declare it and which texts reach them, and
    /// each declaration's source and the names it writes. Programs whose
    /// keys are equal walk the same. A declaration's digests aren't in it:
    /// what a walk reached is read with the digests as they are now
    /// (`read`), so a save that edits a body walks nothing again (D1152.2).
    fn key(
        &self,
        program: &Program,
        (outlines, scoped): (&Outlines, &[Scoped]),
        scopes: &Scopes<'_>,
        native: &Native,
        drops: bool,
    ) -> [u8; 32] {
        let mut written = Written(Sha256::new());
        written.0.update(b"rawr.lowering.walks/v15");
        written.0.update([u8::from(drops)]);
        written.0.update(outlines.sources.len().to_le_bytes());
        for (outline, names) in outlines.sources.iter().zip(&scopes.sources) {
            written.0.update(outline.names);
            let mut declared = names.declared.iter().collect::<Vec<_>>();
            declared.sort_unstable();
            written.0.update(declared.len().to_le_bytes());
            for name in declared {
                framed(&mut written.0, name);
            }
        }
        // A namespace's, a prelude's and a name's `Debug` can't fail to
        // write.
        for script in program.scripts() {
            let _ = write!(written, "{:?}|{:?}|", script.source(), script.namespace());
        }
        let _ = write_crates(&mut written, program);
        let _ = write!(written, "{:?}|{:?}|", program.own(), native.roots);
        for (name, declaring) in self.spelled.iter().zip(&self.declaring) {
            framed(&mut written.0, name);
            written.0.update(declaring.len().to_le_bytes());
            for (index, declared) in declaring {
                written.0.update(index.to_le_bytes());
                declared.write(&mut written.0);
            }
        }
        written.0.update(self.declarations.len().to_le_bytes());
        for declaration in &self.declarations {
            declaration.write(&mut written.0);
        }
        // Each function of a crate-source module walks from the names it
        // writes.
        written.0.update(scoped.len().to_le_bytes());
        for item in scoped {
            written.0.update(item.source.index().to_le_bytes());
            written.0.update(item.mentioned.len().to_le_bytes());
            for (name, head) in &item.mentioned {
                framed(&mut written.0, name);
                head.write(&mut written.0);
            }
        }
        written.0.finalize().into()
    }

    /// The declarations `start` reaches, each with whether `outside` says
    /// the text's module doesn't see its private items. The walk touches
    /// only what it reaches (#1850). Each name it follows goes into
    /// `asked`, by its hash.
    fn reached(
        &self,
        start: Start<'_, '_>,
        (walk, asked): (&mut Walk, &mut Vec<u64>),
        outside: Option<&dyn Fn(source::Id) -> bool>,
    ) -> Reached {
        let Start {
            source,
            scopes,
            mentioned,
            within,
        } = start;
        let mut found = Vec::new();
        for (name, head) in mentioned {
            if let Some(&number) = self.names.get(name.as_ref()) {
                walk.see(number, scopes.reach(source, name, head).by(source));
            }
        }
        while let Some((name, by)) = walk.next.pop() {
            for &(index, declared) in &self.declaring[name] {
                if walk.reached[index]
                    || !declared.reached(by, |source| self.declares.contains(&(source, name)))
                {
                    continue;
                }
                let declaration = &self.declarations[index];
                if let (Some(within), Some(declared)) = (within, declaration.source)
                    && !within(declared)
                {
                    continue;
                }
                walk.reached[index] = true;
                walk.found.push(index);
                let unseen = outside.is_some_and(|outside| declaration.source.is_some_and(outside));
                found.push(Reached::entry(index, unseen));
                for &(written, by) in &declaration.writes {
                    walk.see(written, by);
                }
            }
        }
        asked.extend(walk.seen.iter().map(|(name, _)| self.hashes[*name]));
        walk.clear();
        found.sort_unstable();
        Reached(found.into())
    }

    /// Whether each declared name, by its number, is declared only by
    /// declarations `new` marks, by their places: none when `new` marks
    /// none.
    fn only_in(&self, new: &[bool]) -> Vec<bool> {
        if !new.contains(&true) {
            return Vec::new();
        }
        self.declaring
            .iter()
            .map(|declaring| {
                declaring
                    .iter()
                    .all(|(index, _)| new.get(*index).copied().unwrap_or_default())
            })
            .collect()
    }

    /// Each declaration's digests, in order.
    fn digests(&self) -> Vec<Digest> {
        self.declarations
            .iter()
            .map(|declaration| declaration.digest)
            .collect()
    }

    /// Which declaration each is, by its index (`Ident`): its place among
    /// those of its kind called so is the one a build of the whole program
    /// gives it.
    fn idents(&self) -> Vec<Ident<'_>> {
        let mut ordinals = HashMap::<(Category, &str), usize, ahash::RandomState>::default();
        let mut idents = vec![
            Ident {
                category: Category::Item,
                label: "",
                ordinal: 0,
            };
            self.declarations.len()
        ];
        for index in self.layout.order() {
            let declaration = &self.declarations[index];
            let (category, label) = (declaration.category, &*declaration.label);
            let next = ordinals.entry((category, label)).or_default();
            idents[index] = Ident {
                category,
                label,
                ordinal: *next,
            };
            *next += 1;
        }
        idents
    }

    /// What a walk reads of the declaration `index` (#2698): the digest
    /// of its source, whether it is a std trait, the names it declares with
    /// which texts' names reach it, and the names it writes with how, each
    /// source written by its identity among `identities`, with the hashes
    /// of the names it declares (`name_hash`), and whether a source outside
    /// `opened`, the crate-source modules, declares it. A walk that reaches
    /// the same declarations of the same shapes walks the same. `new` says
    /// of a name whether only new declarations declare it.
    fn shape(
        &self,
        index: usize,
        (identities, opened): (&[&str], &HashSet<source::Id>),
        new: impl Fn(usize) -> bool,
    ) -> Shape {
        let declaration = &self.declarations[index];
        let identity = |source: source::Id| identities.get(source.index()).copied();
        let mut writes = declaration
            .writes
            .iter()
            .map(|(number, by)| {
                let (how, source) = match by {
                    By::Open => (0, None),
                    By::Local(source) => (1, identity(*source)),
                    By::Foreign => (2, None),
                };
                ((&*self.spelled[*number], how, source), new(*number))
            })
            .collect::<Vec<_>>();
        writes.sort_unstable();
        let digest = |but_new: bool| {
            let mut digest = Sha256::new();
            digest.update(b"rawr.lowering.shape/v2");
            let write = |digest: &mut Sha256, name: Option<&str>| match name {
                Some(name) => {
                    digest.update([1]);
                    framed(digest, name);
                }
                None => digest.update([0]),
            };
            write(&mut digest, declaration.source.and_then(identity));
            digest.update([u8::from(declaration.std_trait)]);
            let writes = writes
                .iter()
                .filter(|(_, new)| !(but_new && *new))
                .collect::<Vec<_>>();
            digest.update(writes.len().to_le_bytes());
            for ((name, how, source), _) in writes {
                framed(&mut digest, name);
                digest.update([*how]);
                write(&mut digest, *source);
            }
            <[u8; 32]>::from(digest.finalize())
        };
        let whole = digest(false);
        let grown = writes.iter().any(|(_, new)| *new).then(|| digest(true));
        // Each name it declares, by its hash, with that of how.
        let mut declares = declaration
            .declares
            .iter()
            .map(|(number, declared)| {
                let (how, source) = match declared {
                    Declared::In(source) => (0, identity(*source)),
                    Declared::Native => (1, None),
                    Declared::Any => (2, None),
                };
                let name = &self.spelled[*number];
                let entry = format!("{name}|{how}|{}", source.unwrap_or_default());
                (self.hashes[*number], name_hash(&entry))
            })
            .collect::<Vec<_>>();
        declares.sort_unstable();
        Shape {
            digest: whole,
            but_new: grown.unwrap_or(whole),
            declares: declares.into(),
            owned: declaration
                .source
                .is_some_and(|source| !opened.contains(&source)),
        }
    }

    /// Each name a struct or an enum of a source outside `opened` has,
    /// with the declarations that declare it, in the order a build of the
    /// whole program numbers them: the type's, its impls', and any other
    /// of that name (`types_of`).
    fn type_declarations(
        &self,
        program: &Program,
        opened: &HashSet<source::Id>,
    ) -> BTreeMap<Box<str>, Box<[usize]>> {
        let ranks = self.layout.ranks();
        let mut types = BTreeMap::new();
        for shell in program.items().iter() {
            let name = match &shell.kind {
                item::Kind::Struct(declaration) => &declaration.name.text,
                item::Kind::Enum(declaration) => &declaration.name.text,
                _ => continue,
            };
            if opened.contains(&shell.source) || types.contains_key(name.as_str()) {
                continue;
            }
            let Some(number) = self.names.get(name.as_str()) else {
                continue;
            };
            let mut declaring = self.declaring[*number]
                .iter()
                .map(|(index, _)| *index)
                .collect::<Box<[usize]>>();
            declaring.sort_unstable_by_key(|index| ranks[*index]);
            types.insert(Box::from(name.as_str()), declaring);
        }
        types
    }
}

/// What a walk reads of the declarations as they are now (`Sums`): for
/// each kind of input a declaration's source is, how many it reaches and
/// their digests summed lane by lane, which no order of the walk changes.
/// A sum is a sum of its entries, so a walk that grows reads what it read
/// and what it added (`Tally::added`, #2698).
#[derive(Clone, Copy, Default)]
struct Tally {
    counts: [u64; 4],
    sums: [[u64; 4]; 4],
}

impl Tally {
    /// The kinds of input it sums, in the order the parts write them.
    const KINDS: [Input; 4] = [
        Input::ProgramDeclarations,
        Input::CrateSourceDeclarations,
        Input::NativeDeclarations,
        Input::StdTraitDeclarations,
    ];

    /// What `entries`, a walk's, read of the declarations whose digests
    /// are `digests`, by the kind of input `kinds` says each one's source
    /// is. A struct the walk's source doesn't see the private items of
    /// reads as `Digest::outside` or, for `Reader::Lowering`,
    /// `Digest::lowered`.
    fn of((digests, kinds): (&[Digest], &[Input]), entries: &[u64], reader: Reader) -> Self {
        Self::default().added((digests, kinds), entries, reader)
    }

    /// This with what `entries`, which it didn't read, read too
    /// (`Self::of`).
    fn added(
        mut self,
        (digests, kinds): (&[Digest], &[Input]),
        entries: &[u64],
        reader: Reader,
    ) -> Self {
        for &entry in entries {
            let (index, unseen) = Reached::split(entry);
            let input = kinds[index];
            let Some(at) = Self::KINDS.iter().position(|kind| *kind == input) else {
                continue;
            };
            self.counts[at] += 1;
            let found = digests[index];
            let read = match reader {
                Reader::Lowering => found.lowered.filter(|_| unseen).unwrap_or(found.lowering),
                Reader::Reveal => found.outside.filter(|_| unseen).unwrap_or(found.lowering),
            };
            let (lanes, _) = read.as_chunks::<8>();
            for (lane, bytes) in self.sums[at].iter_mut().zip(lanes) {
                *lane = lane.wrapping_add(u64::from_le_bytes(*bytes));
            }
        }
        self
    }

    /// The parts a key reads of it.
    fn parts(&self) -> Parts {
        Self::KINDS
            .into_iter()
            .zip(self.sums.iter().zip(self.counts))
            .fold(Parts::new(), |parts, (input, (sum, count))| {
                parts.written(input, |digest| {
                    digest.update(count.to_le_bytes());
                    for lane in sum {
                        digest.update(lane.to_le_bytes());
                    }
                })
            })
    }
}

/// What reveal reads of the declarations of each program type's name in
/// `types`, whose declarations' digests are `digests`.
fn types_of(
    types: &BTreeMap<Box<str>, Box<[usize]>>,
    digests: &[Digest],
) -> BTreeMap<Box<str>, Typed> {
    types
        .iter()
        .map(|(name, declaring)| {
            let mut declared = Sha256::new();
            let mut bounded = Sha256::new();
            for index in declaring {
                let digest = digests[*index];
                declared.update(digest.lowering);
                bounded.update(digest.bounded.unwrap_or(digest.lowering));
            }
            let typed = Typed {
                declared: declared.finalize().into(),
                bounded: bounded.finalize().into(),
            };
            (name.clone(), typed)
        })
        .collect()
}

/// What a reading reads of the declarations of a program type's name
/// (`types_of`): the type's, its impls' and any other of that name.
#[derive(Clone, Copy, PartialEq)]
#[cfg_attr(any(test, feature = "test-fixtures"), derive(Debug))]
pub(super) struct Typed {
    /// Each read whole.
    declared: [u8; 32],
    /// The type's as a template's body that reads it through its bounds
    /// alone reads it (`Digest::bounded`), each other whole.
    bounded: [u8; 32],
}

impl Typed {
    /// What a body reads of them: `bounded` when it reads the type
    /// through its bounds alone, else `declared`.
    pub(super) const fn read(self, through: Through) -> [u8; 32] {
        match through {
            Through::Bounds => self.bounded,
            Through::Representation => self.declared,
        }
    }
}

/// How a crate-source module's template's body reads the program types
/// its instances' types name (D1188.3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Through {
    /// Through the impls its bounds select alone: it can't name the type,
    /// and asks nothing of its layout.
    Bounds,
    /// Its representation too, as a body that asks a type's size or
    /// layout does, or one nothing says reads it through its bounds alone.
    Representation,
}

impl Through {
    /// How `text`, a template's body, reads its parameters' types: through
    /// its representation when it names an item that asks a type's size,
    /// alignment, layout, discriminant or bytes, which a type's variants
    /// and fields decide, else through its bounds alone. A word that only
    /// looks like one reads it through its representation too.
    pub(super) fn of(text: &str) -> Self {
        const LAYOUT: &[&str] = &[
            "size_of",
            "size_of_val",
            "align_of",
            "align_of_val",
            "min_align_of",
            "offset_of",
            "Layout",
            "transmute",
            "transmute_copy",
            "zeroed",
            "uninit",
            "MaybeUninit",
            "needs_drop",
            "discriminant",
            "Discriminant",
            "variant_count",
        ];
        let layout = text
            .split(|character: char| !(character.is_alphanumeric() || character == '_'))
            .any(|word| LAYOUT.contains(&word));
        if layout {
            Self::Representation
        } else {
            Self::Bounds
        }
    }
}

/// A text a walk starts from (`Declarations::reached`): the source that
/// writes it, what each name it writes can name, those names, and, for a
/// crate-source module's, the sources whose declarations it may reach.
#[derive(Clone, Copy)]
struct Start<'s, 'p> {
    source: source::Id,
    scopes: &'s Scopes<'p>,
    mentioned: &'s [(Box<str>, Head)],
    within: Option<&'s dyn Fn(source::Id) -> bool>,
}

/// What one walk reached: each declaration by its number, doubled, plus
/// one when the walk's source doesn't see its private items, in order.
/// A later interface that keeps the walk with each declaration where it
/// was shares it (`Earlier::walks`).
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
struct Reached(Arc<[u64]>);

impl Reached {
    /// The entry of the declaration `index`, `unseen` or not.
    fn entry(index: usize, unseen: bool) -> u64 {
        (index as u64) << 1 | u64::from(unseen)
    }

    /// The declaration's index and whether it is unseen, of `entry`.
    const fn split(entry: u64) -> (usize, bool) {
        ((entry >> 1) as usize, entry & 1 == 1)
    }

    /// Whether it reached the declaration `index`, found by halves: its
    /// entries are in order.
    fn holds(&self, index: usize) -> bool {
        let seen = Self::entry(index, false);
        let at = self.0.partition_point(|entry| *entry < seen);
        self.0.get(at).is_some_and(|entry| *entry >> 1 == seen >> 1)
    }

    /// Each of `indices`, in order, that it didn't reach, in order: one
    /// pass over each, as both are in order (`Declarations::grown`).
    fn missing(&self, indices: &[usize]) -> Vec<usize> {
        let mut reached = self.0.iter().map(|entry| Self::split(*entry).0).peekable();
        let mut missing = Vec::new();
        for &index in indices {
            while reached.next_if(|at| *at < index).is_some() {}
            if reached.peek() != Some(&index) {
                missing.push(index);
            }
        }
        missing
    }

    /// Whether it reached a declaration `changed` marks, whose indices,
    /// in order, are `indices`.
    fn reaches(&self, (changed, indices): (&[bool], &[usize])) -> bool {
        if indices.len().saturating_mul(16) < self.0.len() {
            // Its entries are in order: each changed one is found by halves.
            indices.iter().any(|index| self.holds(*index))
        } else {
            self.0
                .iter()
                .any(|entry| changed.get(Self::split(*entry).0).copied().unwrap_or(true))
        }
    }
}

/// `one` and `other`, each in order and each entry once, merged: in
/// order, each entry once, as the two together sorted. A walk that grows
/// by a few names costs its length, never a sort of it
/// (`Declarations::grown`, #2698).
fn merged(one: &[u64], other: &[u64]) -> Vec<u64> {
    if other.is_empty() {
        return one.to_vec();
    }
    let mut all = Vec::with_capacity(one.len() + other.len());
    let (mut one, mut other) = (one.iter().peekable(), other.iter().peekable());
    loop {
        let next = match (one.peek(), other.peek()) {
            (Some(&&left), Some(&&right)) if left < right => one.next(),
            (Some(&&left), Some(&&right)) if right < left => other.next(),
            (Some(_), Some(_)) => {
                other.next();
                one.next()
            }
            (Some(_), None) => one.next(),
            (None, Some(_)) => other.next(),
            (None, None) => break,
        };
        all.extend(next.copied());
    }
    all
}

/// What the new declarations each set of them a walk that grows sees
/// reach (`Declarations::grown`, #2698), walked once per set and shared by
/// every walk that sees the same set: by which declarations the walks may
/// reach, and the set, in order.
#[derive(Default)]
struct Closures(Mutex<ClosureTable>);

/// Each set of new declarations a walk asked for, with its closure once
/// one walk has walked it (`Closures`).
type ClosureTable = HashMap<(Visible, Box<[usize]>), Arc<OnceLock<Arc<Closure>>>>;

/// What a set of declarations reaches (`Closures`): each declaration, the
/// set's among them, in order, and the hash of each name they write
/// (`name_hash`), in order, each once.
#[derive(Default)]
struct Closure {
    reached: Box<[usize]>,
    names: Box<[u64]>,
}

impl Closures {
    /// What `hit`, new declarations in order, reach of `declarations`,
    /// each one `within` keeps when it is given, walked with `walk`.
    fn of(
        &self,
        declarations: &Declarations,
        walk: &mut Walk,
        (hit, within): (Vec<usize>, Option<&dyn Fn(source::Id) -> bool>),
    ) -> Arc<Closure> {
        if hit.is_empty() {
            return Arc::default();
        }
        // Only a crate-source module's walk keeps to `within`.
        let visible = if within.is_some() {
            Visible::Crates
        } else {
            Visible::All
        };
        let hit = hit.into_boxed_slice();
        // The first walk that asks for the set walks it, outside the
        // table's lock, and any other waits for it there.
        let slot = Arc::clone(self.table().entry((visible, hit.clone())).or_default());
        Arc::clone(slot.get_or_init(|| Arc::new(Closure::of(declarations, walk, (&hit, within)))))
    }

    /// How many sets were walked.
    #[cfg(any(test, feature = "test-fixtures"))]
    fn len(&self) -> usize {
        self.table().len()
    }

    /// Each set asked for, which a panic elsewhere leaves whole.
    fn table(&self) -> std::sync::MutexGuard<'_, ClosureTable> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Closure {
    /// What the declarations `hit` reach of `declarations`, each one
    /// `within` keeps when it is given, walked with `walk`.
    fn of(
        declarations: &Declarations,
        walk: &mut Walk,
        (hit, within): (&[usize], Option<&dyn Fn(source::Id) -> bool>),
    ) -> Self {
        for &index in hit {
            walk.reached[index] = true;
            walk.found.push(index);
            for &(written, by) in &declarations.declarations[index].writes {
                walk.see(written, by);
            }
        }
        while let Some((name, by)) = walk.next.pop() {
            for &(index, declared) in &declarations.declaring[name] {
                if walk.reached[index]
                    || !declared
                        .reached(by, |source| declarations.declares.contains(&(source, name)))
                {
                    continue;
                }
                let declaration = &declarations.declarations[index];
                if let (Some(within), Some(declared)) = (within, declaration.source)
                    && !within(declared)
                {
                    continue;
                }
                walk.reached[index] = true;
                walk.found.push(index);
                for &(written, by) in &declaration.writes {
                    walk.see(written, by);
                }
            }
        }
        let mut names: Vec<u64> = walk
            .seen
            .iter()
            .map(|(name, _)| declarations.hashes[*name])
            .collect();
        names.sort_unstable();
        names.dedup();
        let mut reached = walk.found.clone();
        reached.sort_unstable();
        walk.clear();
        Self {
            reached: reached.into(),
            names: names.into(),
        }
    }
}

/// What the last interface read of each of its walks (`Declarations::
/// read`), with the walks and each declaration's digest and kind as it
/// read them: a later interface of the same walks reads again only the
/// walks that reach a declaration whose digest or kind changed, so a save
/// whose declarations keep their names reads its sites as they were
/// (#2698).
pub(super) struct Sums {
    walked: Walked,
    declarations: Box<[(Digest, Input)]>,
    /// As each source's lowering and reveal read their walks, by its index.
    sources: Box<[Summed]>,
    /// As each function's of a crate-source module, by its number.
    items: Box<[Summed]>,
    /// How many walks it read whole rather than from what the last one
    /// read.
    #[cfg(any(test, feature = "test-fixtures"))]
    whole: usize,
}

/// What one walk's lowering and reveal read (`Sums`): each's tally, and
/// the parts a key reads of it.
#[derive(Clone)]
struct Summed {
    tallies: (Tally, Tally),
    parts: (Parts, Parts),
}

impl Summed {
    /// What `walks`, one walk's lowering's and reveal's, read of
    /// `declarations`, their digests and kinds.
    fn of(declarations: (&[Digest], &[Input]), (lowering, reveal): &(Reached, Reached)) -> Self {
        Self::tallied((
            Tally::of(declarations, &lowering.0, Reader::Lowering),
            Tally::of(declarations, &reveal.0, Reader::Reveal),
        ))
    }

    /// What these and `grew`'s entries, which a walk that grew added to
    /// the walk these read, read of `declarations` (#2698).
    fn grown(&self, declarations: (&[Digest], &[Input]), grew: &Grew) -> Self {
        let (lowering, reveal) = self.tallies;
        Self::tallied((
            lowering.added(declarations, &grew.lowering, Reader::Lowering),
            reveal.added(declarations, &grew.reveal, Reader::Reveal),
        ))
    }

    fn tallied(tallies: (Tally, Tally)) -> Self {
        Self {
            parts: (tallies.0.parts(), tallies.1.parts()),
            tallies,
        }
    }
}

impl Sums {
    /// What the declarations whose digests are `digests` and whose kinds
    /// are `kinds` read of `walked`'s walks, reusing what `earlier` read
    /// of a walk `walked` keeps whose declarations each read as they did,
    /// and, of a walk that grew from one of those, adding what it added
    /// (#2698). `followed` says which of `earlier`'s walks each keeps or
    /// grew from; `None` when `walked` is `earlier`'s walks, each
    /// declaration where it was.
    fn of(
        earlier: Option<Self>,
        (walked, followed): (&Walked, Option<&Followed<'_>>),
        digests: &[Digest],
        kinds: &[Input],
    ) -> Self {
        let now = digests
            .iter()
            .zip(kinds)
            .map(|(digest, kind)| (*digest, *kind))
            .collect::<Box<[_]>>();
        let same;
        let (followed, earlier) = match followed {
            Some(followed) => (followed, earlier),
            None => {
                same = Followed::same(walked, now.len());
                let earlier = earlier.filter(|earlier| earlier.declarations.len() == now.len());
                (&same, earlier)
            }
        };
        let earlier =
            earlier.filter(|earlier| rawr_runtime::Shared::ptr_eq(&earlier.walked, followed.was));
        let changed = earlier.as_ref().map(|earlier| {
            followed.changed(earlier.declarations.len(), |then, at| {
                now.get(at) != Some(&earlier.declarations[then])
            })
        });
        // What the last interface read of its walk `from`, while that walk
        // reaches no declaration that reads otherwise now.
        let unchanged = |from: usize| -> Option<&Summed> {
            let (earlier, changed) = earlier.as_ref().zip(changed.as_ref())?;
            let (was_lowering, was_reveal) = followed.was.walk(from)?;
            if changed.reached_by(was_lowering) || changed.reached_by(was_reveal) {
                return None;
            }
            earlier.walk(from)
        };
        let declarations = (digests, kinds);
        #[cfg(any(test, feature = "test-fixtures"))]
        let whole = std::cell::Cell::new(0);
        let read = |number: usize, walks: &(Reached, Reached)| {
            if let Some(kept) = followed.kept(number).and_then(|(from, _)| unchanged(from)) {
                return kept.clone();
            }
            if let Some((grew, kept)) = followed
                .grew(number)
                .and_then(|grew| Some((grew, unchanged(grew.from)?)))
            {
                return kept.grown(declarations, grew);
            }
            #[cfg(any(test, feature = "test-fixtures"))]
            whole.set(whole.get() + 1);
            Summed::of(declarations, walks)
        };
        let count = walked.sources.len();
        let sources = walked
            .sources
            .iter()
            .enumerate()
            .map(|(index, walks)| read(index, walks))
            .collect();
        let items = walked
            .items
            .iter()
            .enumerate()
            .map(|(index, walks)| read(count + index, walks))
            .collect();
        Self {
            walked: walked.clone(),
            declarations: now,
            sources,
            items,
            #[cfg(any(test, feature = "test-fixtures"))]
            whole: whole.get(),
        }
    }

    /// What the walk `number`, among the sources' then the functions',
    /// read.
    fn walk(&self, number: usize) -> Option<&Summed> {
        match number.checked_sub(self.sources.len()) {
            None => self.sources.get(number),
            Some(item) => self.items.get(item),
        }
    }
}

/// Which walk of the last interface each walk of a new one keeps
/// (`Sums::of`, `Reads::lists`, #2698): the last one's walks, each new
/// walk's number among them, the sources' then the functions', when it
/// keeps one, what each walk that grew from one added (`Grew`), and each
/// declaration's place now by its index then, while it writes as it did
/// (`Earlier::walks`).
struct Followed<'w> {
    was: &'w Walked,
    from: Vec<Option<usize>>,
    grew: Vec<Option<Grew>>,
    places: Vec<Option<usize>>,
}

/// What `Declarations::walked` grew: what each walk that grew added, by
/// its place among the sources' then the functions' (`Grew`).
struct Grown {
    walks: Vec<Option<Grew>>,
    /// How many sets of new declarations it walked the closure of
    /// (`Closures`).
    #[cfg(any(test, feature = "test-fixtures"))]
    closures: usize,
}

/// What a walk that grew added to the last interface's walk it grew
/// from (`Declarations::grown`, #2698): that walk's number, and the
/// entries its lowering and its reveal reach that that walk's didn't, in
/// order.
struct Grew {
    from: usize,
    lowering: Box<[u64]>,
    reveal: Box<[u64]>,
}

impl<'w> Followed<'w> {
    /// `walked` again, over `declarations` declarations, each where it
    /// was.
    fn same(walked: &'w Walked, declarations: usize) -> Self {
        let walks = walked.sources.len() + walked.items.len();
        Self {
            was: walked,
            from: (0..walks).map(Some).collect(),
            grew: Vec::new(),
            places: (0..declarations).map(Some).collect(),
        }
    }

    /// What the walk `number` added to the last interface's walk it grew
    /// from; `None` when it kept one as it was or was walked again.
    fn grew(&self, number: usize) -> Option<&Grew> {
        self.grew.get(number)?.as_ref()
    }

    /// The number of the last interface's walk the walk `number` keeps,
    /// with that walk.
    fn kept(&self, number: usize) -> Option<(usize, &'w (Reached, Reached))> {
        let from = self.from.get(number).copied().flatten()?;
        Some((from, self.was.walk(from)?))
    }

    /// Which of the last interface's `count` declarations read otherwise
    /// now: each with no place now, and each `differs` says of, by its
    /// index then and its place now.
    fn changed(&self, count: usize, differs: impl Fn(usize, usize) -> bool) -> Changed {
        let marks = (0..count)
            .map(|then| {
                self.places
                    .get(then)
                    .copied()
                    .flatten()
                    .is_none_or(|now| differs(then, now))
            })
            .collect::<Vec<_>>();
        Changed::of(marks)
    }
}

/// Which declarations of the last interface read otherwise now, by their
/// index then (`Followed::changed`): marked, and listed in order.
struct Changed {
    marks: Vec<bool>,
    indices: Vec<usize>,
}

impl Changed {
    /// Those `marks` marks, by their index.
    fn of(marks: Vec<bool>) -> Self {
        let indices = marks
            .iter()
            .enumerate()
            .filter_map(|(index, changed)| changed.then_some(index))
            .collect();
        Self { marks, indices }
    }

    /// Whether `reached`, a walk of the last interface, reaches one.
    fn reached_by(&self, reached: &Reached) -> bool {
        reached.reaches((&self.marks, &self.indices))
    }
}

/// What one walk reached, as its lowering and its bodies' reveal read the
/// declarations, with the names it asked, in order (`Walks`).
type Reaches = ((Reached, Reached), Arc<[u64]>);

/// One interface's walks, each source's by its index: as its lowering and
/// as its bodies' reveal read the declarations.
type Walked = rawr_runtime::Shared<Walks>;

/// The walks an interface made (`Declarations::walked`): each source's, by
/// its index, and each function's of a crate-source module, by its number
/// among them (`Scoped`), each what its lowering and its reveal reach.
#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
struct Walks {
    sources: Box<[(Reached, Reached)]>,
    items: Box<[(Reached, Reached)]>,
    /// Each name each walk asked, the sources' then the functions', by
    /// its hash (`name_hash`), in order: a later interface keeps a walk
    /// that asked no name a declaration that moved declares (`Earlier`).
    asked: Box<[Arc<[u64]>]>,
}

impl Walks {
    /// The walk `number`, among the sources' then the functions'.
    fn walk(&self, number: usize) -> Option<&(Reached, Reached)> {
        match number.checked_sub(self.sources.len()) {
            None => self.sources.get(number),
            Some(item) => self.items.get(item),
        }
    }
}

/// What a compiler's interfaces keep for the next interface: each text's
/// outline, each item's and each instance's digest, and the walks an
/// interface made over the declarations, by what they read
/// (`Declarations::key`), so an interface of a program whose declarations
/// an earlier one walked walks none again (#1899).
pub(super) struct Remembered {
    outlined: Outlined,
    digests: Memo<Digest>,
    instanced: Memo<[u8; 32]>,
    /// Each instance's digest the compile's rounds made.
    signatures: Option<Signatures>,
    walks: Memo<Walked>,
    /// What the last interface read of its walks.
    sums: Option<Sums>,
    /// What the last interface read of each declaration its walks reach,
    /// with the lists it made of them (`Reads::lists`).
    reads: Option<rawr_runtime::Shared<Reads>>,
    /// How many times its interfaces walked the declarations rather than
    /// reusing an earlier interface's walks.
    walks_made: usize,
    /// What the last first build read, which the next keeps of each
    /// source as it was.
    earlier: Option<Earlier>,
    /// The identities of the sources whose walks the last first build
    /// walked again (`Earlier::walks`).
    rewalked: Vec<Box<str>>,
    /// The identities of the sources whose resolution stamp and text the
    /// last first build found as they were, so it kept what the one before
    /// read of them (`Earlier`).
    #[cfg(any(test, feature = "test-fixtures"))]
    kept: Vec<Box<str>>,
    /// Whether the last build added to the declarations of the one before
    /// (`Declarations::join`).
    #[cfg(any(test, feature = "test-fixtures"))]
    joined: bool,
    /// How many walks the last first build grew, and how many sets of new
    /// declarations it walked the closure of for them (`Closures`).
    #[cfg(any(test, feature = "test-fixtures"))]
    grown: (usize, usize),
    /// How many walks the last build's sums read whole (`Sums::of`).
    #[cfg(any(test, feature = "test-fixtures"))]
    summed: usize,
}

impl Remembered {
    /// Nothing made yet.
    pub(super) const fn new() -> Self {
        Self {
            outlined: Outlined::new(),
            digests: Memo::new(disk::Kind::Digests),
            instanced: Memo::new(disk::Kind::Instances),
            signatures: None,
            walks: Memo::new(disk::Kind::Walks),
            sums: None,
            reads: None,
            walks_made: 0,
            earlier: None,
            rewalked: Vec::new(),
            #[cfg(any(test, feature = "test-fixtures"))]
            kept: Vec::new(),
            #[cfg(any(test, feature = "test-fixtures"))]
            joined: false,
            #[cfg(any(test, feature = "test-fixtures"))]
            grown: (0, 0),
            #[cfg(any(test, feature = "test-fixtures"))]
            summed: 0,
        }
    }

    /// How many walks the last first build of an interface grew, and how
    /// many sets of new declarations it walked the closure of for them.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) const fn grown(&self) -> (usize, usize) {
        self.grown
    }

    /// Whether the last build added to the declarations of the one before.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) const fn joined(&self) -> bool {
        self.joined
    }

    /// The first part of `base`, which these were kept of last, that isn't
    /// as in `fresh`, a base built afresh of the same `program` and
    /// `models` that `anew` were kept of (`Base::extend`).
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn differs(
        &self,
        base: &Base,
        (fresh, anew): (&Base, &Self),
        program: (&Program, &Models),
    ) -> Option<String> {
        base.differs(
            self.earlier.as_ref(),
            (fresh, anew.earlier.as_ref()),
            program,
        )
    }

    /// How many walks the last build's sums read whole.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) const fn summed(&self) -> usize {
        self.summed
    }

    /// How many times its interfaces walked the declarations so far.
    pub(super) const fn walks_made(&self) -> usize {
        self.walks_made
    }

    /// The identities of the sources whose walks the last first build of
    /// an interface walked again, in order.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn rewalked(&self) -> &[Box<str>] {
        &self.rewalked
    }

    /// The identities of the sources whose earlier reads the last first
    /// build of an interface kept, in order.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(super) fn kept(&self) -> &[Box<str>] {
        &self.kept
    }

    /// A compile begins: what the one before kept is what it reuses.
    pub(super) fn begin(&mut self) {
        self.digests.begin();
        self.instanced.begin();
        self.walks.begin();
    }

    /// The compile succeeded: `disk`, a runner's, holds what it made for
    /// the next runner.
    pub(super) fn succeeded(&mut self, engine: &Engine, mut disk: Option<&mut Disk>) {
        self.digests.succeeded(engine, disk.as_deref_mut());
        self.instanced.succeeded(engine, disk.as_deref_mut());
        self.walks.succeeded(engine, disk);
    }
}

/// What a walk reads of one declaration (`Declarations::shapes`).
#[derive(Clone)]
struct Shape {
    /// Its source, whether it is a std trait, and what it writes.
    digest: [u8; 32],
    /// The same, but for the names it writes that only new declarations
    /// declare (`Earlier::added`): what it was, when it is a declaration
    /// that was and writes as it did but for those.
    but_new: [u8; 32],
    /// Each name it declares, by its hash (`name_hash`), with the hash of
    /// the name and which texts' names reach it, in order.
    declares: Arc<[(u64, u64)]>,
    /// A program source declares it, one no crate-source module is: a
    /// crate-source module's walk never reaches it (`Declarations::
    /// walked`), so it moves no name that walk asked.
    owned: bool,
}

impl Shape {
    /// It writes a name only new declarations declare beside what `was`,
    /// the same declaration's then, wrote, and is otherwise as it was.
    fn writes_beside(&self, was: &Self) -> bool {
        self.digest != was.digest && self.but_new == was.digest && self.declares == was.declares
    }

    /// The hash of each name a walk reaches otherwise through `self` than
    /// through `was`, the same declaration's then: each name of either
    /// when it writes otherwise, else each it declares otherwise. A
    /// crate-source module's walk reaches it neither way when the program
    /// owns it now and then.
    fn moved(&self, was: &Self, moved: &mut Moved) {
        let owned = self.owned && was.owned;
        if self.digest != was.digest {
            let names = self.declares.iter().chain(was.declares.iter());
            moved.add(names.map(|(name, _)| *name), owned);
            return;
        }
        let now = self.declares.iter().collect::<HashSet<_>>();
        let then = was.declares.iter().collect::<HashSet<_>>();
        let names = now.symmetric_difference(&then).map(|(name, _)| *name);
        moved.add(names, owned);
    }
}

/// Whether a walk's module doesn't see the private items of a source's
/// module, which its reader reads the declarations there without
/// (`Declarations::grown`).
type Outside<'o> = &'o dyn Fn(source::Id) -> bool;

/// What the walks that grow read of the declarations that are new
/// (`Declarations::grown`): each name a new declaration declares, by its
/// number, as it is spelled, the new declarations that declare it, and
/// by each way one is written, the declarations that write it so, in
/// order.
struct Growing<'d> {
    names: Vec<usize>,
    spelled: &'d [Arc<str>],
    declaring: HashMap<usize, Vec<(usize, Declared)>>,
    writers: HashMap<usize, BTreeMap<By, Vec<usize>>>,
}

impl<'d> Growing<'d> {
    /// What `declarations`' walks that grow read of the new ones, `added`
    /// by their places; `None` when no walk of `kept` grows.
    fn of(
        declarations: &'d Declarations,
        added: &[usize],
        kept: &[Option<KeptWalk>],
    ) -> Option<Self> {
        if !kept.iter().flatten().any(|kept| kept.grows) {
            return None;
        }
        let mut declaring = HashMap::<usize, Vec<(usize, Declared)>>::new();
        for &index in added {
            for &(number, declared) in &declarations.declarations[index].declares {
                declaring.entry(number).or_default().push((index, declared));
            }
        }
        let mut names: Vec<usize> = declaring.keys().copied().collect();
        names.sort_unstable();
        let mut wanted = vec![false; declarations.spelled.len()];
        for &name in &names {
            wanted[name] = true;
        }
        let mut writers = HashMap::<usize, BTreeMap<By, Vec<usize>>>::new();
        for (index, declaration) in declarations.declarations.iter().enumerate() {
            for &(written, by) in &declaration.writes {
                if wanted[written] {
                    let writing = writers.entry(written).or_default();
                    writing.entry(by).or_default().push(index);
                }
            }
        }
        Some(Self {
            names,
            spelled: &declarations.spelled,
            declaring,
            writers,
        })
    }
}

/// Each name, by its hash (`name_hash`), a declaration that moved from
/// one interface to the next declares (`Earlier::walks`): of each, which
/// a program source's walk asks; and of those a crate-source module's
/// walk may reach, one no program source owns. A crate-source module's
/// walk skips each declaration the program owns (`Declarations::
/// reached`), so a `use` of the app's that binds another name moves no
/// name that walk asked (#2698).
#[derive(Default)]
struct Moved {
    any: HashSet<u64, ahash::RandomState>,
    crates: HashSet<u64, ahash::RandomState>,
}

impl Moved {
    /// The declaration that declares `names` moved; `owned` when a
    /// program source owns it, now and then.
    fn add(&mut self, names: impl Iterator<Item = u64>, owned: bool) {
        for name in names {
            if !owned {
                self.crates.insert(name);
            }
            self.any.insert(name);
        }
    }

    /// The names of each declaration of `indices`, whose shapes are among
    /// `shapes`.
    fn of_all(shapes: &[Shape], indices: &[usize]) -> Self {
        let mut names = Self::default();
        for index in indices {
            let shape = &shapes[*index];
            names.add(shape.declares.iter().map(|(name, _)| *name), shape.owned);
        }
        names
    }

    /// Whether `asked`, the names a walk that sees `visible` asked, in
    /// order, holds one of these.
    fn asked(&self, visible: Visible, asked: &[u64]) -> bool {
        let names = match visible {
            Visible::All => &self.any,
            Visible::Crates => &self.crates,
        };
        if names.len().saturating_mul(16) < asked.len() {
            // Each is found by halves.
            names.iter().any(|name| asked.binary_search(name).is_ok())
        } else {
            asked.iter().any(|name| names.contains(name))
        }
    }
}

/// Which declarations a walk may reach (`Declarations::walked`).
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Visible {
    /// Every one: a program source's walk.
    All,
    /// None a program source owns: a crate-source module's walk.
    Crates,
}

impl Visible {
    /// What `source`'s walk may reach, `opened` the crate-source modules.
    fn of(source: source::Id, opened: &HashSet<source::Id>) -> Self {
        if opened.contains(&source) {
            Self::Crates
        } else {
            Self::All
        }
    }
}

/// A walk a later interface keeps (`Earlier::walks`): what it reached,
/// each declaration at its place now, the names it asked (`Walks::
/// asked`), and its number among the last interface's walks, the
/// sources' then the functions'.
#[derive(Clone)]
struct KeptWalk {
    reached: (Reached, Reached),
    asked: Arc<[u64]>,
    from: usize,
    /// It asked a name a new declaration declares, and none one that moved
    /// declares: it grows by what the new declarations reach.
    grows: bool,
}

/// The hash of the name `name` a walk asks (`Walks::asked`), by FNV-1a,
/// which every runner writes the same. Two names of one hash only make a
/// later interface walk again what it could keep.
fn name_hash(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Which kind of declaration one is (`Ident`).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Category {
    Item,
    Native,
    Mirror,
    Macro,
    StdTrait,
    Member,
    Unheld,
    Binding,
}

/// Which declaration one is from one interface to the next (#2698): its
/// kind, what a miss calls it, which names it and its source by its
/// identity, and its place among those of its kind called so.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
struct Ident<'d> {
    category: Category,
    label: &'d str,
    ordinal: usize,
}

/// The digest of what `held`, what the program holds of a declaration
/// beside its text, writes into the declaration's digest (`write_held`):
/// what a later build reads again before it reuses that digest
/// (`Reusing`). A template's and an impl's instances and an instance's
/// types are none of it, so a round that adds instances keeps it.
fn held_key(held: &[Held<'_>], tables: &instances::Instances) -> Option<[u8; 32]> {
    let mut written = Written(Sha256::new());
    written.0.update(b"rawr.lowering.held/v2");
    for held in held {
        match held {
            Held::Template(key, _) => {
                written.0.update(b"template");
                rmp_serde::encode::write(&mut written, key).ok()?;
            }
            Held::Impl(_) => written.0.update(b"impl"),
            held if held.instanced(tables) => {}
            held => {
                rawr_runtime::stored::digesting(|| rmp_serde::encode::write(&mut written, held))
                    .ok()?;
            }
        }
    }
    Some(written.0.finalize().into())
}

/// The digests of one source's items, of its inherent impls' functions
/// and of its `use`s' bindings, in order, each with where it is and what
/// the program holds of it (`held_key`), which of a binding is nothing.
#[derive(Clone, Default)]
struct SourceDigests {
    items: Vec<(HeldAt, Digest)>,
    members: Vec<(HeldAt, Digest)>,
    bindings: Vec<(HeldAt, Digest)>,
}

impl SourceDigests {
    /// Those of `category`: an impl's functions, bindings, or items.
    fn of(&self, category: Category) -> &Vec<(HeldAt, Digest)> {
        match category {
            Category::Member => &self.members,
            Category::Binding => &self.bindings,
            _ => &self.items,
        }
    }

    /// [`Self::of`], to add to.
    fn of_mut(&mut self, category: Category) -> &mut Vec<(HeldAt, Digest)> {
        match category {
            Category::Member => &mut self.members,
            Category::Binding => &mut self.bindings,
            _ => &mut self.items,
        }
    }
}

/// Where a declaration is and what the program holds of it beside its
/// text (`held_key`), which a reused digest's are (`Reusing`).
type HeldAt = (Span, [u8; 32]);

/// What a build reuses of the declarations the last one digested
/// (#2698): of each source whose resolution stamp and text are as they
/// were, by its index, each item's, each impl's function's and each
/// binding's digest while what the program holds of it is as it was, with
/// how many of each it took.
#[derive(Default)]
struct Reusing(Vec<(SourceDigests, Taken)>);

/// How many of a source's digests a build took, of each category
/// (`Reusing`).
#[derive(Clone, Copy, Default)]
struct Taken {
    items: usize,
    members: usize,
    bindings: usize,
}

impl Taken {
    /// The next one of `category`'s place.
    fn next(&mut self, category: Category) -> usize {
        let taken = match category {
            Category::Member => &mut self.members,
            Category::Binding => &mut self.bindings,
            _ => &mut self.items,
        };
        *taken += 1;
        *taken - 1
    }
}

impl Reusing {
    /// The digest of the next item, impl's function or binding of its
    /// source, as `category` says, which is where `held` says and which
    /// the program holds `held` of: the one kept while both are as they
    /// were, else what `make` makes.
    fn digest(
        &mut self,
        (source, category): (source::Id, Category),
        held: HeldAt,
        make: impl FnOnce() -> Option<Digest>,
    ) -> Option<Digest> {
        self.0
            .get_mut(source.index())
            .and_then(|(kept, taken)| kept.of(category).get(taken.next(category)))
            .filter(|(was, _)| *was == held)
            .map(|(_, digest)| *digest)
            .or_else(make)
    }
}

/// What the last build of an interface read (`Base::new`), which the next
/// keeps of each source whose resolution stamp and text are as they were
/// (`Program::resolution`, #2698): its declarations' digests and what it
/// resolved, and its walk, while it asked no name whose declarations
/// moved. Never on disk: a stamp is one process's.
struct Earlier {
    read: EarlierReads,
    declared: EarlierDeclared,
}

/// The declarations the last build of an interface read, which a build of
/// a later round of its compile adds to (`Declarations::join`), with what
/// a walk reads of each, by its index.
struct EarlierDeclared {
    declarations: Declarations,
    shapes: Vec<Shape>,
    /// Each function of its crate-source modules, and how many of the
    /// program's items it found them among.
    scoped: Vec<Scoped>,
    scoped_items: usize,
    /// Each source's outline's key (`Outline::key`), by its index: a source
    /// of a compile's later round is as it was while its outline is.
    outlines: Vec<[u8; 32]>,
    /// How many outputs the models had revealed (`Models::revealed`): a
    /// declaration that holds one revealed since is read again.
    revealed: usize,
}

/// What the last build of an interface read beside its declarations
/// (`Earlier`).
struct EarlierReads {
    /// What every walk reads beside the declarations and the sources'
    /// modules (`walking`).
    walking: [u8; 32],
    /// Each source's module, by its identity: a later build keeps its
    /// walks while each source is in the module it was
    /// (`EarlierReads::under`).
    modules: Modules,
    /// Each source's identity, by its index then.
    identities: Box<[Box<str>]>,
    /// What it read of each source a resolution stamped, by its identity.
    sources: HashMap<Box<str>, Earliest>,
    walked: Walked,
    /// Each crate-source module's function, by its number then: its
    /// source's index then and its place among its source's.
    items: Box<[(usize, usize)]>,
}

/// What the last build of an interface read of one source (`Earlier`).
struct Earliest {
    /// Its index then.
    source: source::Id,
    stamp: rawr_resolve::stamp::Stamp,
    /// Its outline's key: its text and its bodies.
    outline: [u8; 32],
    /// What the program resolved of its names (`resolved`).
    resolved: [u8; 32],
    /// Each of its functions' as a crate-source module's, in order: its
    /// body, what the program resolved of its names, and its item's text
    /// (`within`).
    items: Vec<(Span, [u8; 32], [u8; 32])>,
}

/// How a build's declarations differ from the last build's, as the walks
/// it keeps read them (`EarlierReads::walks`, #2698).
struct Moves {
    /// The names of each declaration that was and moved, now or then.
    moved: Moved,
    /// The names of each new declaration. One, as a joining source's,
    /// moves no declaration that was: a walk that asked a name it
    /// declares, or reached one that writes such a name, and asked none a
    /// declaration that was moved, keeps what it reached and grows by what
    /// the new ones reach (`Declarations::grown`).
    added: Moved,
    /// Each declaration's place now by its index then, while it writes as
    /// it did, but for names only new declarations declare.
    places: Vec<Option<usize>>,
    /// Which declarations then now write a name only new ones declare, and
    /// otherwise write as they did.
    wrote: Changed,
    /// Each new declaration, in order.
    new: Vec<usize>,
    /// Each declaration that was is where it was.
    stay: bool,
}

impl Moves {
    /// From the declarations `was`, whose shapes are `were`, to `now`, of
    /// the sources `within` names and says which are crate-source modules,
    /// with each one's shape now: each is found by its kind, label and
    /// ordinal (`Ident`).
    fn between(
        (was, were): (&Declarations, &[Shape]),
        now: &Declarations,
        within: (&[&str], &HashSet<source::Id>),
    ) -> (Self, Vec<Shape>) {
        let was = was.idents();
        let then = was.iter().copied().collect::<HashSet<_>>();
        let idents = now.idents();
        // Which declarations are new, and so which names only new ones
        // declare, which a declaration that was may now write.
        let marks = idents
            .iter()
            .map(|ident| !then.contains(ident))
            .collect::<Vec<_>>();
        let only = now.only_in(&marks);
        let shapes = (0..now.declarations.len())
            .map(|index| {
                now.shape(index, within, |name| {
                    only.get(name).copied().unwrap_or_default()
                })
            })
            .collect::<Vec<_>>();
        let at = idents
            .into_iter()
            .enumerate()
            .map(|(index, ident)| (ident, index))
            .collect::<HashMap<_, _>>();
        let mut moved = Moved::default();
        let mut places = vec![None; were.len()];
        let mut wrote = vec![false; were.len()];
        for (then, (ident, shape)) in was.into_iter().zip(were).enumerate() {
            match at.get(&ident).copied() {
                // One that writes as it did is where it is now: a walk
                // that reaches it through a name it still declares so
                // reaches it the same. One that writes a new name beside
                // is where it is too, and a walk that reaches it grows.
                Some(at) if shapes[at].writes_beside(shape) => {
                    places[then] = Some(at);
                    wrote[then] = true;
                }
                Some(at) => {
                    shapes[at].moved(shape, &mut moved);
                    places[then] = (shapes[at].digest == shape.digest).then_some(at);
                }
                None => {
                    let names = shape.declares.iter().map(|(name, _)| *name);
                    moved.add(names, shape.owned);
                }
            }
        }
        let new = marks
            .iter()
            .enumerate()
            .filter_map(|(index, new)| new.then_some(index))
            .collect::<Vec<_>>();
        let moves = Self {
            moved,
            added: Moved::of_all(&shapes, &new),
            stay: places
                .iter()
                .enumerate()
                .all(|(then, now)| *now == Some(then)),
            places,
            wrote: Changed::of(wrote),
            new,
        };
        (moves, shapes)
    }

    /// From declarations whose shapes are `shapes` to `now`, which added
    /// `joined` to them (`Declarations::join`): `shapes` is then each one's
    /// shape now.
    fn joined(
        now: &Declarations,
        joined: &Joined,
        shapes: &mut Vec<Shape>,
        within: (&[&str], &HashSet<source::Id>),
    ) -> Self {
        let only = |name: usize| name >= joined.names;
        let mut moved = Moved::default();
        let mut places = (0..joined.from).map(Some).collect::<Vec<_>>();
        let mut wrote = vec![false; joined.from];
        for &index in &joined.rewritten {
            let shape = now.shape(index, within, only);
            let was = &mut shapes[index];
            if shape.writes_beside(was) {
                wrote[index] = true;
            } else {
                shape.moved(was, &mut moved);
                places[index] = (shape.digest == was.digest).then_some(index);
            }
            *was = shape;
        }
        let new = (joined.from..now.declarations.len()).collect::<Vec<_>>();
        shapes.extend(new.iter().map(|index| now.shape(*index, within, only)));
        Self {
            moved,
            added: Moved::of_all(shapes, &new),
            stay: places.iter().all(Option::is_some),
            places,
            wrote: Changed::of(wrote),
            new,
        }
    }
}

impl EarlierReads {
    /// This build, when a later one whose walks read `walking` beside the
    /// declarations, of sources in `modules`, may keep its walks: every
    /// walk reads the same beside the declarations, and each source then
    /// is a source now in the module it was. A source that joins reads
    /// nothing of a walk but the declarations it declares, which are new,
    /// so they move their names (`walks`, #2698).
    fn under(&self, walking: &[u8; 32], modules: &Modules) -> Option<&Self> {
        (self.walking == *walking && self.modules.within(modules)).then_some(self)
    }

    /// Each walk of this build, by its place among the sources' then
    /// `scoped`'s, kept from these: one of a source whose resolution stamp
    /// and text are as they were (`kept`) that asked no name a declaration
    /// it may reach that moved declares, its declarations each at its
    /// place now, as `moves` says. The sources' identities are
    /// `identities`. A walk of one of `opened`, the crate-source modules,
    /// never reaches a declaration the program owns, so such a declaration
    /// moves none of its names (`Moved`). `None` for each other, which is
    /// walked again. A walk that asked a name only a declaration that
    /// wasn't declares grows instead (`KeptWalk::grows`).
    fn walks(
        &self,
        (identities, kept): (&[&str], &[Option<&Earliest>]),
        (scoped, opened): (&[Scoped], &HashSet<source::Id>),
        moves: &Moves,
    ) -> Vec<Option<KeptWalk>> {
        let identity = |source: source::Id| identities.get(source.index()).copied();
        let keep = |walk: usize, visible: Visible| -> Option<KeptWalk> {
            let asked = self.walked.asked.get(walk)?;
            if moves.moved.asked(visible, asked) {
                return None;
            }
            let (lowering, reveal) = self.walked.walk(walk)?;
            let grows = moves.added.asked(visible, asked) || moves.wrote.reached_by(lowering);
            let placed = |reached: &Reached| {
                // A walk whose declarations each stay where they were is
                // the one it was.
                let stays = moves.stay
                    || reached.0.iter().all(|entry| {
                        let index = Reached::split(*entry).0;
                        moves.places.get(index) == Some(&Some(index))
                    });
                if stays {
                    return Some(reached.clone());
                }
                let mut entries = reached
                    .0
                    .iter()
                    .map(|entry| {
                        let (index, unseen) = Reached::split(*entry);
                        Some(Reached::entry((*moves.places.get(index)?)?, unseen))
                    })
                    .collect::<Option<Vec<_>>>()?;
                entries.sort_unstable();
                Some(Reached(entries.into()))
            };
            Some(KeptWalk {
                reached: (placed(lowering)?, placed(reveal)?),
                asked: Arc::clone(asked),
                from: walk,
                grows,
            })
        };
        let sources = self
            .identities
            .iter()
            .enumerate()
            .map(|(index, identity)| (identity.as_ref(), index))
            .collect::<HashMap<_, _>>();
        let items = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(number, (source, place))| {
                Some(((self.identities.get(*source)?.as_ref(), *place), number))
            })
            .collect::<HashMap<_, _>>();
        let mut walks = identities
            .iter()
            .zip(kept)
            .enumerate()
            .map(|(index, (identity, kept))| {
                let visible = Visible::of(source::Id::from_index(index), opened);
                kept.and_then(|_| sources.get(identity))
                    .and_then(|walk| keep(*walk, visible))
            })
            .collect::<Vec<_>>();
        let earlier_sources = self.walked.sources.len();
        let mut place = HashMap::<source::Id, usize>::new();
        for item in scoped {
            let next = place.entry(item.source).or_default();
            let at = *next;
            *next += 1;
            let walk = kept
                .get(item.source.index())
                .copied()
                .flatten()
                .and_then(|_| items.get(&(identity(item.source)?, at)))
                .and_then(|number| {
                    keep(earlier_sources + number, Visible::of(item.source, opened))
                });
            walks.push(walk);
        }
        walks
    }
}

/// What every walk reads of `program` beside the declarations, its own
/// source's text and names, and the sources' modules (`Modules`): the
/// crates a path may start with, the facades' roots, and whether every
/// struct is read whole (`drops`). A source that joins moves none of it,
/// so it keeps the other sources' walks (#2698).
fn walking(program: &Program, native: &Native, drops: bool) -> [u8; 32] {
    let mut written = Written(Sha256::new());
    written.0.update(b"rawr.lowering.walking/v2");
    written.0.update([u8::from(drops)]);
    // A prelude's and a name's `Debug` can't fail to write.
    let _ = write_crates(&mut written, program);
    let _ = write!(written, "{:?}|{:?}|", program.own(), native.roots);
    written.0.finalize().into()
}

/// Each source's module, by the source's identity (`Earlier`): which
/// sources see which private fields and which are crate-source modules, as
/// every walk reads them. `None` for a source no script holds.
struct Modules(HashMap<Box<str>, Option<Box<str>>>);

impl Modules {
    /// The module of each of `program`'s sources, whose identities are
    /// `identities`.
    fn of(program: &Program, identities: &[&str]) -> Self {
        let mut modules = identities
            .iter()
            .map(|identity| (Box::from(*identity), None))
            .collect::<HashMap<_, _>>();
        for script in program.scripts() {
            let Some(identity) = identities.get(script.source().index()) else {
                continue;
            };
            if let Some(module) = modules.get_mut(*identity) {
                // A namespace's `Debug` writes its package and its path.
                *module = Some(format!("{:?}", script.namespace()).into());
            }
        }
        Self(modules)
    }

    /// Each of these sources is one of `now`'s, in the module it was in.
    fn within(&self, now: &Self) -> bool {
        self.0
            .iter()
            .all(|(identity, module)| now.0.get(identity) == Some(module))
    }
}

/// What one walk over the declarations marked (`Declarations::reached`),
/// unmarked after it, so the next walk marks only what it reaches.
struct Walk {
    /// Each declared name the walk saw, by its number, with how.
    seen: HashSet<(usize, By), ahash::RandomState>,
    /// Whether it reached each declaration, by its number.
    reached: Vec<bool>,
    /// The names it has yet to follow.
    next: Vec<(usize, By)>,
    /// The declarations it reached.
    found: Vec<usize>,
}

impl Walk {
    fn new(declarations: &Declarations) -> Self {
        Self {
            seen: HashSet::default(),
            reached: vec![false; declarations.declarations.len()],
            next: Vec::new(),
            found: Vec::new(),
        }
    }

    /// Follow the name `name`, written as `by`, next, unless the walk saw
    /// it so.
    fn see(&mut self, name: usize, by: By) {
        if self.seen.insert((name, by)) {
            self.next.push((name, by));
        }
    }

    /// Unmark what the walk marked.
    fn clear(&mut self) {
        self.seen.clear();
        for index in self.found.drain(..) {
            self.reached[index] = false;
        }
    }
}

/// What the program holds of an item beside its shell.
#[derive(Clone, Copy, Debug, serde::Serialize)]
enum Held<'p> {
    Type(&'p rawr_runtime::type_def::Definition),
    Method(&'p rawr_resolve::method::Definition),
    Impl(&'p [crate::instances::ImplInstance]),
    Template(
        &'p rawr_runtime::item::Key,
        &'p [crate::instances::Instance],
    ),
    Instance(
        &'p rawr_runtime::item::Key,
        &'p [(rawr_runtime::ImmutableString, resolved::Type)],
    ),
    #[cfg(not(target_arch = "wasm32"))]
    Native(&'p rawr_resolve::record::Native),
}

impl<'p> Held<'p> {
    /// The names a source knows it by when no item holds it, each once: a
    /// method's, its type's and its trait's, a type's, a template's and a
    /// native call's last segment; none for an impl's instances.
    fn names(self) -> Vec<&'p str> {
        let mut names = match self {
            Self::Type(definition) => vec![definition.name()],
            // A trait's provided function an impl receives, by its own name
            // alone, as an impl's own function is.
            Self::Method(definition) if definition.trait_default().is_some() => {
                vec![definition.name()]
            }
            Self::Method(definition) => std::iter::once(definition.name())
                .chain(Some(last(definition.owner_name())))
                .chain(definition.trait_name().map(|name| last(name)))
                .collect(),
            Self::Template(key, _) | Self::Instance(key, _) => vec![last(key.name())],
            Self::Impl(_) => Vec::new(),
            #[cfg(not(target_arch = "wasm32"))]
            Self::Native(native) => vec![last(&native.path)],
        };
        names.retain(|name| !name.is_empty());
        names.sort_unstable();
        names.dedup();
        names
    }

    /// Whether reveal reads it otherwise than a lowering does
    /// (`write_held`): an impl's instances, an instance method, or an
    /// instance's types.
    fn instanced(self, instances: &instances::Instances) -> bool {
        match self {
            Self::Instance(..) | Self::Impl(..) => true,
            Self::Method(definition) => instances.types.contains_key(definition.key()),
            _ => false,
        }
    }
}

/// The digest of `item`, a struct with a private field, as another module
/// reads it: its public fields alone, each written by its own places, so a
/// private field a save adds before one keeps it the same, and its type
/// but for its schema, which its private fields write too. `None` for any
/// other item. Its places are `places`, as its digest's are.
fn outside(
    item: Item<'_>,
    outline: &Outline,
    places: Option<&Places>,
    instances: &instances::Instances,
) -> Option<Option<[u8; 32]>> {
    let item::Kind::Struct(declared) = &item.shell.kind else {
        return Some(None);
    };
    let public = |field: &item::Field| {
        outline
            .private
            .binary_search(&field.name.span.start())
            .is_err()
    };
    if declared.form != rawr_runtime::item::StructForm::Named || declared.fields.iter().all(public)
    {
        return Some(None);
    }
    let mut bare = declared.clone();
    bare.fields = Box::default();
    let kind = outlined(&item::Kind::Struct(bare));
    let identity = item.identity;
    let shell = item.shell;
    let digest = digest(places, |written| {
        write!(
            written,
            "outside|{identity}|{:?}|{:?}|{:?}|{kind:?}|",
            shell.key,
            shell.span.start(),
            shell.facades,
        )?;
        for field in declared.fields.iter().filter(|field| public(field)) {
            let mut field = field.clone();
            meaningful(&mut field.attributes);
            outline
                .places
                .between(field.span.start(), field.span.end())
                .writing(|| write!(written, "{field:?}|"))?;
        }
        for held in item.held {
            match held {
                Held::Type(definition) => {
                    definition.write_without_schema(written)?;
                    write!(written, "|")?;
                }
                held => write_held(std::slice::from_ref(held), instances, written)?,
            }
        }
        Ok(())
    })?;
    Some(Some(digest))
}

/// The digest of `item`, a struct with a private field of a plain type,
/// as a lowering in another module reads it (#1885): each public field and
/// each private field of another type, by its own places and its slot,
/// which a field's access names, so a private field of a plain type a save
/// adds keeps it the same. `None` for any other item, and for a struct
/// that has a parameter or holds a reference, whose fields a borrow's
/// check reads. What else a lowering asks of the struct's type, whether a
/// value of it is `Send` or holds a cell, a plain field answers as none
/// does; what reads its fields whole, a struct pattern's discards or a
/// derived `Default`'s fields, the lowering reads again on reuse
/// (`kept::Read::Fields`). Its places are `places`, as its digest's are.
fn lowered(
    item: Item<'_>,
    outline: &Outline,
    places: Option<&Places>,
    instances: &instances::Instances,
) -> Option<Option<[u8; 32]>> {
    let item::Kind::Struct(declared) = &item.shell.kind else {
        return Some(None);
    };
    let public = |field: &item::Field| {
        outline
            .private
            .binary_search(&field.name.span.start())
            .is_err()
    };
    let referent = |field: &item::Field| {
        field.shared_str || matches!(field.ty, resolved::Type::Reference { .. })
    };
    let dropped =
        |field: &item::Field| !public(field) && plain(&super::ty::Ty::from_resolved(&field.ty));
    if declared.form != rawr_runtime::item::StructForm::Named
        || declared.lifetimes > 0
        || !declared.generics.is_empty()
        || declared.fields.iter().any(referent)
        || !declared.fields.iter().any(dropped)
    {
        return Some(None);
    }
    let mut bare = declared.clone();
    bare.fields = Box::default();
    let kind = outlined(&item::Kind::Struct(bare));
    let identity = item.identity;
    let shell = item.shell;
    let digest = digest(places, |written| {
        write!(
            written,
            "lowered|{identity}|{:?}|{:?}|{:?}|{kind:?}|",
            shell.key,
            shell.span.start(),
            shell.facades,
        )?;
        for (slot, field) in declared.fields.iter().enumerate() {
            if dropped(field) {
                continue;
            }
            let mut field = field.clone();
            meaningful(&mut field.attributes);
            write!(written, "{slot}|")?;
            outline
                .places
                .between(field.span.start(), field.span.end())
                .writing(|| write!(written, "{field:?}|"))?;
        }
        for held in item.held {
            match held {
                Held::Type(definition) => {
                    definition.write_without_schema(written)?;
                    write!(written, "|")?;
                }
                held => write_held(std::slice::from_ref(held), instances, written)?,
            }
        }
        Ok(())
    })?;
    Some(Some(digest))
}

/// Whether a field of type `ty` is plain: a scalar, a `String`, or a
/// tuple, an `Option` or a sequence of plain types, whose values hold no
/// reference, cell, pointer, thread, closure or program type, so whatever
/// a lowering asks of a type that holds one, it answers as for none.
fn plain(ty: &super::ty::Ty) -> bool {
    use super::ty::Ty;
    match ty {
        Ty::Unit | Ty::Bool | Ty::Char | Ty::Int(_) | Ty::Float(_) | Ty::String => true,
        Ty::Option(element) | Ty::Array { element, .. } => plain(element),
        Ty::Tuple(members) => members.iter().all(plain),
        _ => false,
    }
}

/// The digest of `item`, a program struct or enum, as an instance of a
/// crate-source module's template reads it when the template's body
/// reads it through its bounds alone (D1188.3): the body can't name the
/// type, so it builds, matches or reads no value of it but through the
/// impls its bounds select, which are each a declaration of the type's
/// name of their own (`types_of`). What else the instance's lowering asks
/// of the type, whether a value of it is `Send`, holds a cell or a
/// reference or needs a drop, a plain field or payload answers as none
/// does (`lowered`, #1885). So it is the type's declaration without its
/// plain fields and its variants whose payloads are plain, each other
/// written whole, with whether it has any variant or field, and written
/// with no place: a variant a save adds before another keeps it. Whether
/// its variants hold payloads is left out: only a body that names the
/// type asks it (an `as` cast, a pattern, a variant's path).
/// What the program holds of it is written but for its type's schema,
/// which its variants write too. `None` for any other item, and for a
/// type whose plain fields a lowering may read whole: one that derives
/// `Default`, whose value a lowering folds from its fields, or that
/// holds a borrow, whose fields a borrow's check reads.
fn bounded(item: Item<'_>, instances: &instances::Instances) -> Option<Option<[u8; 32]>> {
    let ty = |ty: &resolved::Type| super::ty::Ty::from_resolved(ty);
    let defaults = |header: &rawr_runtime::item::Header| {
        header
            .attributes
            .iter()
            .any(|attribute| attribute.text.contains("Default"))
    };
    let (kind, empty) = match &item.shell.kind {
        item::Kind::Struct(declared) => {
            if declared.lifetimes > 0
                || defaults(&declared.header)
                || declared.fields.iter().any(|field| {
                    field.shared_str || matches!(field.ty, resolved::Type::Reference { .. })
                })
            {
                return Some(None);
            }
            let mut bare = declared.clone();
            bare.unnamed = Box::default();
            bare.fields = declared
                .fields
                .iter()
                .filter(|field| !plain(&ty(&field.ty)))
                .cloned()
                .collect();
            let empty = declared.fields.is_empty();
            (item::Kind::Struct(bare), empty)
        }
        item::Kind::Enum(declared) => {
            if declared.lifetimes > 0
                || defaults(&declared.header)
                || declared.variants.iter().any(|variant| {
                    variant.default.is_some()
                        || variant
                            .payload
                            .iter()
                            .any(|ty| matches!(ty, resolved::Type::Reference { .. }))
                })
            {
                return Some(None);
            }
            let mut bare = declared.clone();
            bare.unnamed = Box::default();
            bare.variants = declared
                .variants
                .iter()
                .filter(|variant| {
                    variant.discriminant.is_some()
                        || variant
                            .attributes
                            .iter()
                            .any(|attribute| !attribute.inert())
                        || variant
                            .field_attributes
                            .iter()
                            .flatten()
                            .any(|attribute| !attribute.inert())
                        || !variant.payload.iter().all(|payload| plain(&ty(payload)))
                })
                .cloned()
                .collect();
            (item::Kind::Enum(bare), declared.variants.is_empty())
        }
        _ => return Some(None),
    };
    let kind = outlined(&kind);
    let identity = item.identity;
    let shell = item.shell;
    let unplaced = Places::new(Vec::new());
    let digest = digest(Some(&unplaced), |written| {
        write!(
            written,
            "bounded|{identity}|{:?}|{:?}|{kind:?}|{empty}|",
            shell.key, shell.facades,
        )?;
        for held in item.held {
            match held {
                Held::Type(definition) => {
                    definition.write_without_schema(written)?;
                    write!(written, "|")?;
                }
                held => write_held(std::slice::from_ref(held), instances, written)?,
            }
        }
        Ok(())
    })?;
    Some(Some(digest))
}

/// One item an interface digests, with what its digest is written from
/// besides: its source's identity and outline, and what the program holds
/// of it.
#[derive(Clone, Copy)]
struct Item<'a> {
    /// The key of its source's outline (`outlines`), which its places are
    /// counted in.
    outline: Option<[u8; 32]>,
    identity: &'a str,
    shell: &'a item::Shell,
    held: &'a [Held<'a>],
}

impl Item<'_> {
    /// The digest of what its digests are written from (`Digest`): its
    /// source's identity and outline, its shell as another source reads
    /// it (`outlined`), and what the program holds of it, each with
    /// whether reveal reads it otherwise. An item equal in each has the
    /// same digests. `None` when it has no outline or can't be written.
    fn key(self, instances: &instances::Instances) -> Option<[u8; 32]> {
        let outline = self.outline?;
        let mut written = Written(Sha256::new());
        written.0.update(b"rawr.lowering.item/v8");
        framed(&mut written.0, self.identity);
        written.0.update(outline);
        let shell = self.shell;
        let held = self
            .held
            .iter()
            .map(|held| (held, held.instanced(instances)))
            .collect::<Vec<_>>();
        let kind = outlined(&shell.kind);
        rawr_runtime::stored::digesting(|| {
            rmp_serde::encode::write(
                &mut written,
                &(&shell.key, shell.span, &shell.facades, &kind, &held),
            )
        })
        .ok()?;
        Some(written.0.finalize().into())
    }
}

/// Where a `Base` read each holding in its program, and which holds each
/// method: a round that reveals outputs of the same models reads again
/// the holdings that hold those members alone, rather than the whole
/// program (`Base::revealed`, #2698).
#[derive(Default)]
struct Holders {
    /// Each item declaration's place among the program's items.
    items: Box<[usize]>,
    /// The declaration each item of the program that is one is, by its
    /// place among the program's items.
    places: HashMap<usize, usize>,
    /// Each function of an impl: its impl's declaration and its
    /// span.
    members: Box<[(usize, Span)]>,
    /// What each item and each function of an impl holds.
    held: Box<[Box<[HeldIn]>]>,
    /// What the program holds of no item that a name reaches, each a
    /// declaration of its own, and what no name reaches.
    unheld: Box<[HeldIn]>,
    unnamed: Box<[HeldIn]>,
    /// The holding that holds each method reveal reads as a lowering does.
    methods: HashMap<rawr_resolve::method::Id, Holder>,
}

/// Which holding holds a method (`Holders::methods`).
#[derive(Clone, Copy)]
enum Holder {
    /// An item or a function of an impl, by its place among them.
    Declaration(usize),
    /// What the program holds of no item, by its place among them.
    Unheld(usize),
    /// What the program holds of no item and no name.
    Residual,
}

impl Holders {
    /// The holdings of the items at `indices` among the program's items,
    /// their inherent impls' `members`, what each holds, `held` at `at`,
    /// and what no item holds, `unheld` and `unnamed`.
    fn new(
        indices: &[usize],
        members: &[(usize, Span, &item::Function)],
        (held, at): (&[Vec<Held<'_>>], Vec<Vec<HeldIn>>),
        (unheld, unnamed): (&[NamedHeld<'_>], &[PlacedHeld<'_>]),
    ) -> Self {
        let mut methods = HashMap::new();
        let mut hold = |held: &Held<'_>, holder| {
            if let Held::Method(definition) = held {
                methods.entry(definition.id()).or_insert(holder);
            }
        };
        for (place, held) in held.iter().enumerate() {
            for held in held {
                hold(held, Holder::Declaration(place));
            }
        }
        for (offset, (_, _, held)) in unheld.iter().enumerate() {
            hold(held, Holder::Unheld(offset));
        }
        for (_, held) in unnamed {
            hold(held, Holder::Residual);
        }
        Self {
            items: indices.into(),
            places: indices
                .iter()
                .enumerate()
                .map(|(place, index)| (*index, place))
                .collect(),
            members: members
                .iter()
                .map(|(index, span, _)| (*index, *span))
                .collect(),
            held: at.into_iter().map(Vec::into_boxed_slice).collect(),
            unheld: unheld.iter().map(|(_, at, _)| at.clone()).collect(),
            unnamed: unnamed.iter().map(|(at, _)| at.clone()).collect(),
            methods,
        }
    }
}

/// What the program holds of each item and each function of an inherent
/// impl beside its text (`Declarations::new`), and what it holds of no
/// item.
struct Holding<'p> {
    items: Vec<&'p item::Shell>,
    /// Each item's place among the program's items.
    indices: Vec<usize>,
    members: Vec<(usize, Span, &'p item::Function)>,
    members_of: HashMap<usize, Vec<(Span, usize)>>,
    held: Holds<'p>,
}

/// What the program holds of each declaration, each where it is
/// (`HeldIn`), and what it holds of no item.
struct Holds<'p> {
    held: Vec<Vec<Held<'p>>>,
    at: Vec<Vec<HeldIn>>,
    unheld: Vec<PlacedHeld<'p>>,
}

impl<'p> Holds<'p> {
    /// The declaration at `index` holds `held`, at `at`: what no item
    /// holds when there is none.
    fn put(&mut self, index: Option<usize>, at: HeldIn, held: Held<'p>) {
        match index.and_then(|index| self.held.get_mut(index).zip(self.at.get_mut(index))) {
            Some((holding, places)) => {
                holding.push(held);
                places.push(at);
            }
            None => self.unheld.push((at, held)),
        }
    }
}

/// What the program holds of no item, where it holds it.
type PlacedHeld<'p> = (HeldIn, Held<'p>);

/// What the program holds of no item, with the names it is known by
/// (`named_holdings`) and where it holds it.
type NamedHeld<'p> = (Vec<&'p str>, HeldIn, Held<'p>);

/// Where a program and its tables hold what one declaration holds
/// (`Held`): what a later round of the same models reads it at again
/// (`Base::revealed`), as its program's items, types and methods and its
/// tables' entries are only ever added to (#2698).
#[derive(Clone, Eq, Hash, PartialEq)]
enum HeldIn {
    Type(usize),
    /// A method, by its place among the program's methods, or among its
    /// builtin methods.
    Method {
        builtin: bool,
        index: usize,
    },
    Impl(usize),
    Template(rawr_runtime::item::Key),
    Instance(rawr_runtime::item::Key),
    #[cfg(not(target_arch = "wasm32"))]
    Native(usize),
}

impl HeldIn {
    /// What `program` with `tables` holds here; `None` when it holds
    /// nothing here.
    fn held<'p>(
        &self,
        (program, tables): (&'p Program, &'p instances::Instances),
    ) -> Option<Held<'p>> {
        Some(match self {
            Self::Type(index) => Held::Type(program.types().get(*index)?),
            Self::Method { builtin, index } => {
                let methods = if *builtin {
                    program.builtin_methods()
                } else {
                    program.methods()
                };
                Held::Method(methods.get(*index)?)
            }
            Self::Impl(index) => Held::Impl(tables.impls.get(index)?),
            Self::Template(key) => {
                let (key, instances) = tables.templates.get_key_value(key)?;
                Held::Template(key, instances)
            }
            Self::Instance(key) => {
                let (key, types) = tables.types.get_key_value(key)?;
                Held::Instance(key, types)
            }
            #[cfg(not(target_arch = "wasm32"))]
            Self::Native(index) => Held::Native(program.natives().get(*index)?),
        })
    }

    /// What `program` with `tables` holds at each of `places`.
    fn all<'p>(
        places: &[Self],
        program: (&'p Program, &'p instances::Instances),
    ) -> Option<Vec<Held<'p>>> {
        places.iter().map(|at| at.held(program)).collect()
    }
}

impl<'p> Holding<'p> {
    /// What `program` with `tables` holds of each of its declarations.
    fn of((program, tables): (&'p Program, &'p instances::Instances)) -> Self {
        let namespaces = program
            .scripts()
            .iter()
            .map(|script| (script.source(), script.namespace()))
            .collect::<HashMap<_, _>>();
        Self::new((program, tables), |source| namespaces.get(&source).copied())
    }

    /// What `program` with `tables` holds of each of its declarations,
    /// each source's module `namespace` gives.
    fn new(
        (program, tables): (&'p Program, &'p instances::Instances),
        namespace: impl Fn(source::Id) -> Option<&'p rawr_resolve::Namespace>,
    ) -> Self {
        let (indices, items): (Vec<_>, Vec<_>) = declarations(program, tables).unzip();
        // Each function of an impl is a declaration of its own, after the
        // others, which its name reaches: a call names the function it
        // calls, so a round that adds a method to `impl Container` keeps
        // what reaches only the others (#2698). A trait impl's are too,
        // which an operator, a loop, a drop, a dispatcher or native code
        // calls without its name: each such lookup is a read of the kept
        // result that makes it (`Models::trait_functions`,
        // `kept::Read::TraitFunctions`), so a growth round that adds
        // `draw` to `impl Widget for Container` keeps each result that
        // neither names nor looks up `draw`. So is each of a crate-source
        // module's inherent methods of a crate type, which its module
        // holds as an impl of a trait of their own and that trait
        // (`naming::is_inherent`).
        let members = items
            .iter()
            .enumerate()
            .filter_map(|(index, shell)| Some((index, named_functions(&shell.kind)?)))
            .flat_map(|(index, (functions, _))| {
                functions
                    .iter()
                    .map(move |function| (index, whole(function), function))
            })
            .collect::<Vec<_>>();
        let mut members_of = HashMap::<usize, Vec<(Span, usize)>>::new();
        for (member, (index, span, _)) in members.iter().enumerate() {
            members_of
                .entry(*index)
                .or_default()
                .push((*span, items.len() + member));
        }
        // What the program holds of each item beside its shell, and of
        // each function of an impl after them: its type, the
        // methods its impl or trait declares, its instances.
        let mut held = Holds {
            held: vec![Vec::new(); items.len() + members.len()],
            at: vec![Vec::new(); items.len() + members.len()],
            unheld: Vec::new(),
        };
        let by_id = items
            .iter()
            .enumerate()
            .map(|(index, shell)| (shell.id, index))
            .collect::<HashMap<_, _>>();
        for (at, definition) in program.types().iter().enumerate() {
            let index = by_id.get(&definition.item()).copied();
            held.put(index, HeldIn::Type(at), Held::Type(definition));
        }
        let within = Within::new(&items);
        let mut by_key = items
            .iter()
            .enumerate()
            .filter_map(|(index, shell)| Some((shell.key.as_ref()?, index)))
            .collect::<HashMap<_, _>>();
        // A trait's provided function an impl takes as it is, whose text is
        // the trait's, std's for a std trait: the impl's, found by its
        // module, its trait and its type's name, so a program that gains
        // `impl Iterator for Added` holds `Iterator`'s provided functions
        // at `Added`'s impl rather than where no name reaches (#2698).
        let impls = items
            .iter()
            .enumerate()
            .filter_map(|(index, shell)| {
                let item::Kind::Impl(implementation) = &shell.kind else {
                    return None;
                };
                let (Some(item::TraitImpl::User { name, .. })
                | Some(item::TraitImpl::Native { name, .. })) = &implementation.trait_
                else {
                    return None;
                };
                let mut types = Vec::new();
                type_names(&implementation.owner, &mut types);
                let (owner, _) = types.first()?;
                let modules = namespace(shell.source)?.modules();
                Some(((modules, last(&name.text), *owner), index))
            })
            .collect::<HashMap<_, _>>();
        let methods = program
            .methods()
            .iter()
            .enumerate()
            .map(|(index, definition)| (false, index, definition));
        let builtin = program
            .builtin_methods()
            .iter()
            .enumerate()
            .map(|(index, definition)| (true, index, definition));
        for (builtin, at, definition) in methods.chain(builtin) {
            // A trait's provided function whose text is another's, a
            // facade trait's or std's, is at a place of that text, never
            // of its source's: the item of its source a place there falls
            // within is any, and another once a round adds items before
            // it, so it is its impl's alone (#2698).
            let foreign = definition.body_text().is_some();
            // A trait's provided function an impl receives, whose text is
            // the trait's, is a declaration of its own, which its name
            // reaches, as an impl's own function is (`Held::names`): an
            // impl that overrides it, as a growth round's crate module's
            // may, keeps what reaches the trait and the impl's other
            // functions (#2698).
            let received = definition.trait_default().is_some();
            let found = (!foreign && !received)
                .then(|| within.item(definition.source(), definition.name_span().start()))
                .flatten()
                .or_else(|| {
                    let trait_name = definition.trait_name().filter(|_| !received)?;
                    impls
                        .get(&(
                            definition.key().modules(),
                            last(trait_name),
                            last(definition.owner_name()),
                        ))
                        .copied()
                });
            // An impl's function's, its own.
            let found = found.map(|index| {
                if foreign {
                    return index;
                }
                let at = definition.name_span().start();
                members_of
                    .get(&index)
                    .and_then(|members| {
                        members
                            .iter()
                            .find(|(span, _)| span.start() <= at && at < span.end())
                    })
                    .map_or(index, |(_, member)| *member)
            });
            if let Some(index) = found {
                by_key.entry(definition.key()).or_insert(index);
            }
            let at = HeldIn::Method { builtin, index: at };
            held.put(found, at, Held::Method(definition));
        }
        for (index, instances) in &tables.impls {
            held.put(Some(*index), HeldIn::Impl(*index), Held::Impl(instances));
        }
        // A template's instances, which reveal found its sources' calls
        // take: the template's, as a source that names it reads them.
        for (key, instances) in &tables.templates {
            let index = by_key.get(key).copied();
            let at = HeldIn::Template(key.clone());
            held.put(index, at, Held::Template(key, instances));
        }
        for (key, types) in &tables.types {
            let index = by_key.get(key).copied();
            held.put(
                index,
                HeldIn::Instance(key.clone()),
                Held::Instance(key, types),
            );
        }
        // An instance native code calls a template at, the template's, by
        // the path native code's call names it by (#1725).
        #[cfg(not(target_arch = "wasm32"))]
        {
            let by_path = by_key
                .iter()
                .filter_map(|(key, index)| Some((key.island_path()?.1, *index)))
                .collect::<HashMap<_, _>>();
            // One at an instance is held by the instance's declaration,
            // which no name reaches (`declarations`).
            let instanced = tables
                .types
                .keys()
                .filter_map(|key| Some(key.island_path()?.1))
                .collect::<HashSet<_>>();
            for (at, native) in program.natives().iter().enumerate() {
                if instanced.contains(native.path.as_str()) {
                    continue;
                }
                let index = by_path.get(native.path.as_str()).copied();
                held.put(index, HeldIn::Native(at), Held::Native(native));
            }
        }

        Self {
            items,
            indices,
            members,
            members_of,
            held,
        }
    }
}

/// What `unheld`, which no item holds, writes, but for what reveal reads
/// as instances: each known by a name with its names
/// (`Declarations::new`), and those known by none.
fn named_holdings<'p>(
    unheld: Vec<PlacedHeld<'p>>,
    tables: &instances::Instances,
) -> (Vec<NamedHeld<'p>>, Vec<PlacedHeld<'p>>) {
    let (named, unnamed): (Vec<_>, Vec<_>) = unheld
        .into_iter()
        .filter(|(_, held)| !held.instanced(tables))
        .map(|(at, held)| (held.names(), at, held))
        .partition(|(names, ..)| !names.is_empty());
    let unnamed = unnamed
        .into_iter()
        .map(|(_, at, held)| (at, held))
        .collect();
    (named, unnamed)
}

/// The digest of `held`, what the program holds of no item.
fn holding_digest(held: &[Held<'_>], tables: &instances::Instances) -> Option<Digest> {
    digest(None, |written| write_held(held, tables, written)).map(Digest::plain)
}

/// The digest of the item `shell`, `outline`'s, which the program holds
/// `held` of: `digesting`'s where it holds one as it is now.
fn item_digest(
    digesting: &mut Digesting<'_, '_>,
    (program, tables): (&Program, &instances::Instances),
    outline: Option<&Outline>,
    shell: &item::Shell,
    held: &[Held<'_>],
) -> Option<Digest> {
    let identity = program.source().identity_at(shell.source);
    let item = Item {
        outline: outline.map(|outline| outline.key),
        identity,
        shell,
        held,
    };
    let make = || {
        let places =
            outline.map(|outline| outline.places.between(shell.span.start(), shell.span.end()));
        let lowering = digest(places.as_ref(), |written| {
            let kind = header(&shell.kind);
            // An inherent impl's text is its header's, its
            // functions' their own.
            let span = match &shell.kind {
                item::Kind::Use(_) => Span::new(shell.span.start(), shell.span.start()),
                kind => named_functions(kind).map_or(shell.span, |(_, span)| span),
            };
            write!(
                written,
                "{identity}|{:?}|{span:?}|{:?}|{kind:?}|",
                shell.key, shell.facades,
            )?;
            write_held(held, tables, written)
        })?;
        let (outside, lowered) = match outline {
            Some(outline) => (
                outside(item, outline, places.as_ref(), tables)?,
                lowered(item, outline, places.as_ref(), tables)?,
            ),
            None => (None, None),
        };
        Some(Digest {
            lowering,
            outside,
            lowered,
            bounded: bounded(item, tables)?,
        })
    };
    match item.key(tables) {
        Some(key) => digesting.digests.get_or_make(
            digesting.engine,
            digesting.disk.as_deref_mut(),
            &key,
            make,
        ),
        None => make(),
    }
}

/// The digest of the function `function` at `span` of the inherent impl
/// `shell`, `outline`'s, which the program holds `held` of.
fn member_digest(
    digesting: &mut Digesting<'_, '_>,
    (program, tables): (&Program, &instances::Instances),
    outline: Option<&Outline>,
    (shell, span, function): (&item::Shell, Span, &item::Function),
    held: &[Held<'_>],
) -> Option<Digest> {
    let identity = program.source().identity_at(shell.source);
    let impl_kind = header(&shell.kind);
    let function = outlined_function(function);
    // As an item's: its own places, its impl's header and what the
    // program holds of it.
    let make = || {
        let places = outline.map(|outline| outline.places.between(span.start(), span.end()));
        digest(places.as_ref(), |written| {
            write!(
                written,
                "{identity}|{:?}|{impl_kind:?}|{function:?}|",
                shell.key
            )?;
            write_held(held, tables, written)
        })
        .map(Digest::plain)
    };
    let key = outline.and_then(|outline| {
        let mut written = Written(Sha256::new());
        written.0.update(b"rawr.lowering.member/v3");
        framed(&mut written.0, identity);
        written.0.update(outline.key);
        let held = held
            .iter()
            .map(|held| (held, held.instanced(tables)))
            .collect::<Vec<_>>();
        rawr_runtime::stored::digesting(|| {
            rmp_serde::encode::write(
                &mut written,
                &(&shell.key, span, &impl_kind, &function, &held),
            )
        })
        .ok()?;
        Some(<[u8; 32]>::from(written.0.finalize()))
    });
    match key {
        Some(key) => digesting.digests.get_or_make(
            digesting.engine,
            digesting.disk.as_deref_mut(),
            &key,
            make,
        ),
        None => make(),
    }
}

/// What an interface's declarations digest their items with: the
/// compiler's digests, and a runner's disk, where an earlier runner kept
/// them.
struct Digesting<'d, 'e> {
    engine: &'e Engine,
    digests: &'d mut Memo<Digest>,
    disk: Option<&'d mut Disk>,
}

/// The items of each source by where they start, to find the one a place
/// is within.
struct Within(BTreeMap<source::Id, Vec<(Position, Position, usize)>>);

/// A text by its lines, each with where it starts, so an item's lines are
/// found without reading the text before them (`within`).
struct Lines<'t> {
    text: &'t str,
    /// Where each line starts, the first at 0: none for an empty text.
    starts: Vec<usize>,
}

impl<'t> Lines<'t> {
    fn of(text: &'t str) -> Self {
        let starts = std::iter::once(0)
            .filter(|_| !text.is_empty())
            .chain(
                text.match_indices('\n')
                    .map(|(at, _)| at + 1)
                    .filter(|at| *at < text.len()),
            )
            .collect();
        Self { text, starts }
    }

    /// Each line from `first` through `last`, counted from 1, with its
    /// number and its text, its `\n` among it, as `str::split_inclusive`
    /// splits the text.
    fn between(&self, first: usize, last: usize) -> impl Iterator<Item = (usize, &'t str)> + '_ {
        let from = first.max(1);
        let to = last.min(self.starts.len());
        (from..=to).map(move |line| {
            let start = self.starts[line - 1];
            let end = self.starts.get(line).copied().unwrap_or(self.text.len());
            (line, &self.text[start..end])
        })
    }
}

/// The items of `program` that are declarations: each but the instances a
/// reveal's rounds add (`Program::instantiate`), whose names,
/// `{template}#{suffix}`, no text writes, so no name reaches them, and
/// whose template's declaration writes its key alone (`write_held`). A
/// round that adds instances keeps each declaration as it was
/// (`Base`, #2698).
fn declarations<'p>(
    program: &'p Program,
    tables: &'p instances::Instances,
) -> impl Iterator<Item = (usize, &'p item::Shell)> {
    program.items().iter().enumerate().filter(|(_, shell)| {
        !shell
            .key
            .as_ref()
            .is_some_and(|key| tables.types.contains_key(key))
    })
}

impl Within {
    fn new(items: &[&item::Shell]) -> Self {
        let mut spans = BTreeMap::<source::Id, Vec<_>>::new();
        for (index, shell) in items.iter().enumerate() {
            spans.entry(shell.source).or_default().push((
                shell.span.start(),
                shell.span.end(),
                index,
            ));
        }
        for spans in spans.values_mut() {
            spans.sort_unstable();
        }
        Self(spans)
    }

    /// The innermost item of `source` that `at` is within.
    fn item(&self, source: source::Id, at: Position) -> Option<usize> {
        let spans = self.0.get(&source)?;
        let after = spans.partition_point(|(start, ..)| *start <= at);
        spans[..after]
            .iter()
            .rev()
            .find(|(_, end, _)| at <= *end)
            .map(|(.., index)| *index)
    }
}

/// The names `kind`, an item of `source` in the module `namespace`,
/// declares, which a text that writes one reaches it by, each with which
/// texts' names reach it. An impl of its own module's type is that
/// module's, as the type is; any other impl is any text's that names its
/// type or its trait, and an impl of a type parameter any text's that
/// names its trait or what the impl declares (`blanket_names`).
/// A function or a method of a crate-source module, whose kept results
/// read its own item's text and what its own names reach rather than its
/// module's whole (`Site::Item`): a growth round that makes the module
/// with more items keeps them (#2698).
struct Scoped {
    source: source::Id,
    /// Its body, by which a result finds it (`Interface::site`).
    body: Span,
    /// Its item's text: the function's, or its impl's or its trait's.
    item: Span,
    /// The other functions of its impl or trait, each whole, whose texts
    /// it doesn't read.
    others: Vec<Span>,
    /// Each name its item's text writes, but the other functions', with
    /// the path it is below, once.
    mentioned: Vec<(Box<str>, Head)>,
}

/// Each function and method of `program`'s crate-source modules `opened`
/// whose body is in its module's text, with the names each writes of
/// `outlines`, added to `scoped`: those of its items `from` on.
fn scoped(
    program: &Program,
    (opened, outlines): (&HashSet<source::Id>, &Outlines),
    from: usize,
    scoped: &mut Vec<Scoped>,
) {
    for shell in program.items().iter().skip(from) {
        if !opened.contains(&shell.source) || shell.scope().is_some() {
            continue;
        }
        let Some(outline) = outlines.sources.get(shell.source.index()) else {
            continue;
        };
        let (functions, alone) = match &shell.kind {
            item::Kind::Function(function) => (std::slice::from_ref(function), true),
            item::Kind::Impl(implementation) => (&implementation.functions[..], false),
            item::Kind::Trait(declaration) => (&declaration.functions[..], false),
            _ => continue,
        };
        for (index, function) in functions.iter().enumerate() {
            if function.body.text.is_some() || function.body.span.is_none() {
                continue;
            }
            let others = if alone {
                Vec::new()
            } else {
                functions
                    .iter()
                    .enumerate()
                    .filter(|(other, _)| *other != index)
                    .map(|(_, other)| whole(other))
                    .collect()
            };
            let inside = |at: Position, span: &Span| span.start() <= at && at < span.end();
            // The names are in order: the item's are found by halves.
            let from = outline
                .named
                .partition_point(|(_, at, _)| *at < shell.span.start());
            let to = outline
                .named
                .partition_point(|(_, at, _)| *at < shell.span.end())
                .max(from);
            let mut mentioned = outline.named[from..to]
                .iter()
                .filter(|(_, at, _)| !others.iter().any(|other| inside(*at, other)))
                .map(|(name, _, head)| (name.clone(), head.clone()))
                .collect::<Vec<_>>();
            mentioned.sort_unstable();
            mentioned.dedup();
            scoped.push(Scoped {
                source: shell.source,
                body: function.body.span,
                item: shell.span,
                others,
                mentioned,
            });
        }
    }
}

/// `function` whole: its attributes and signature through its body.
fn whole(function: &item::Function) -> Span {
    let end = if function.body.span.is_none() {
        function.header.span.end()
    } else {
        function.body.span.end()
    };
    function
        .header
        .written_span(Span::new(function.header.span.start(), end))
}

/// The digest of `text` within `item` but for the texts at `elided`,
/// written as it is, not where: what a function of a crate-source module
/// reads of its module's text beside its own body (`Scoped`).
fn within(lines: &Lines<'_>, item: Span, elided: Vec<Span>) -> [u8; 32] {
    let mut elided = elided;
    elided.sort_by_key(|span| span.start());
    let mut digest = Sha256::new();
    digest.update(b"rawr.lowering.item-outline/v1");
    let mut kept = String::new();
    let mut elided = elided.into_iter().peekable();
    let first = item.start().line().unwrap_or(1);
    let last = item.end().line().unwrap_or(usize::MAX);
    // Lines counted from 1 and columns from the line's first character,
    // as `entry::outline_of` counts them: the item's alone.
    for (line, text) in lines.between(first, last) {
        let mut column = 0_u16;
        let line = u16::try_from(line).unwrap_or(u16::MAX);
        for character in text.chars() {
            let position = if character == '\n' {
                Position::new(line.saturating_add(1), 0)
            } else {
                column = column.saturating_add(1);
                Position::new(line, column)
            };
            if position < item.start() || item.end() <= position {
                continue;
            }
            while elided.next_if(|span| span.end() <= position).is_some() {}
            if elided
                .peek()
                .is_some_and(|span| span.start() <= position && position < span.end())
            {
                continue;
            }
            kept.push(character);
        }
    }
    framed(&mut digest, &kept);
    digest.finalize().into()
}

/// What `program` resolved of `source`'s own names, those `named` holds
/// of them, each position written by `places`: their aliases and the
/// names it writes crate traits by, with `own`, what only its bodies read
/// (`own`). `None` when it can't be written.
fn resolved(
    program: &Program,
    (source, places): (source::Id, &Places),
    own: [u8; 32],
    named: impl Fn(&str) -> bool,
) -> Option<[u8; 32]> {
    let mut written = Written(Sha256::new());
    let aliases = program
        .aliases()
        .range(from(source))
        .take_while(|((at, _), _)| *at == source)
        .filter(|((_, name), _)| named(name));
    for ((at, name), alias) in aliases {
        places
            .writing(|| write!(written, "{at:?}|{name:?}|{alias:?}|"))
            .ok()?;
    }
    let trait_names = program
        .trait_names()
        .range(from(source))
        .take_while(|((at, _), _)| *at == source)
        .filter(|((_, name), _)| named(name));
    for ((at, name), path) in trait_names {
        write!(written, "{at:?}|{name:?}|{path:?}|").ok()?;
    }
    written.0.update(own);
    Some(written.0.finalize().into())
}

/// [`own`] of the item at `item` in `source` alone, but for its impl's or
/// trait's other functions at `others`, each position written by
/// `places`, the item's: the paths and the block imports its own text
/// resolves (`Scoped`). `None` when it can't be written.
fn own_within(
    program: &Program,
    source: source::Id,
    (item, others): (Span, &[Span]),
    places: &Places,
) -> Option<[u8; 32]> {
    let at =
        |span: &Span, within: &Span| within.start() <= span.start() && span.start() < within.end();
    let inside = |span: &Span| at(span, &item) && !others.iter().any(|other| at(span, other));
    fn in_source<V>(
        map: &BTreeMap<(source::Id, Span), V>,
        (source, item): (source::Id, Span),
    ) -> impl Iterator<Item = (&Span, &V)> {
        map.range((source, Span::new(item.start(), item.start()))..)
            .take_while(move |((at, span), _)| *at == source && span.start() < item.end())
            .map(|((_, span), value)| (span, value))
    }
    let mut written = Written(Sha256::new());
    places
        .writing(|| -> std::fmt::Result {
            let from = (source, item);
            for (span, key) in in_source(program.qualified_functions(), from) {
                if inside(span) {
                    write!(written, "f{span:?}|{key:?}|")?;
                }
            }
            for (span, owner) in in_source(program.qualified_owners(), from) {
                if inside(span) {
                    write!(written, "o{span:?}|{owner:?}|")?;
                }
            }
            for (span, owner) in in_source(program.qualified_pattern_owners(), from) {
                if inside(span) {
                    write!(written, "p{span:?}|{owner:?}|")?;
                }
            }
            for (span, path) in in_source(program.qualified_rust(), from) {
                if inside(span) {
                    write!(written, "r{span:?}|{path:?}|")?;
                }
            }
            for (span, name) in in_source(program.qualified_traits(), from) {
                if inside(span) {
                    write!(written, "t{span:?}|{name:?}|")?;
                }
            }
            // A module's own imports are its declarations, which the
            // item's names reach; a block's within the item are its own.
            let imports = program.lexical().get(&source).into_iter().flatten();
            for import in imports.filter(|import| import.scope.is_some_and(|scope| inside(&scope)))
            {
                write!(written, "l{import:?}|")?;
            }
            Ok(())
        })
        .ok()?;
    Some(written.0.finalize().into())
}

fn declared_names<'k>(
    kind: &'k item::Kind,
    source: source::Id,
    namespace: Option<&rawr_resolve::Namespace>,
) -> Vec<(&'k str, Declared)> {
    let own = |name: &'k str| (name, Declared::In(source));
    match kind {
        item::Kind::Use(declaration) => declaration
            .bindings
            .iter()
            .map(|binding| own(binding.name.text.as_str()))
            .collect(),
        item::Kind::Struct(declaration) => vec![own(declaration.name.text.as_str())],
        item::Kind::Enum(declaration) => vec![own(declaration.name.text.as_str())],
        item::Kind::Function(function) => vec![own(function.name.text.as_str())],
        item::Kind::Trait(declaration) => std::iter::once(&declaration.name)
            .chain(declaration.functions.iter().map(|function| &function.name))
            .chain(&declaration.associated)
            .map(|name| own(name.text.as_str()))
            .collect(),
        item::Kind::Impl(implementation) => {
            let mut types = Vec::new();
            type_names(&implementation.owner, &mut types);
            if types.is_empty() {
                return blanket_names(implementation);
            }
            let mut names = types
                .into_iter()
                .map(|(name, key)| {
                    let here = key.zip(namespace).is_some_and(|(key, namespace)| {
                        key.package() == namespace.package().as_str()
                            && key.modules() == namespace.modules()
                    });
                    (
                        name,
                        if here {
                            Declared::In(source)
                        } else {
                            Declared::Any
                        },
                    )
                })
                .collect::<Vec<_>>();
            match &implementation.trait_ {
                Some(item::TraitImpl::User { name, .. } | item::TraitImpl::Native { name, .. }) => {
                    names.push((last(&name.text), Declared::Any));
                }
                None => {}
            }
            names
        }
    }
}

/// `declared`, a std trait the program's items name, as a source that
/// reaches it reads it: without its provided functions, which it lists
/// only where an impl of the program overrides one (`ne` of `impl
/// PartialEq for State`), and whose text is std's, and without the text
/// written of it, which lists them too. An impl that overrides
/// one is the impl's own function, a declaration its name reaches
/// (`named_functions`), so a save that adds `ne` to an impl keeps what
/// each source that reaches `PartialEq` read (#2698).
fn required(declared: &item::Trait) -> item::Trait {
    let mut declared = declared.clone();
    let (functions, provided): (Vec<_>, Vec<_>) = declared
        .functions
        .iter()
        .zip(&declared.provided)
        .filter(|(_, provided)| !**provided)
        .map(|(function, provided)| (function.clone(), *provided))
        .unzip();
    declared.functions = functions.into_boxed_slice();
    declared.provided = provided.into_boxed_slice();
    // Its text as rustc's diagnostics write it, which lists each function
    // it lists, and so each provided function an impl overrides.
    declared.declaration = None;
    declared
}

/// The names an impl whose type names none, an impl of a type parameter
/// (`impl<T: Clone> Shown for T`), declares: its trait's and what it
/// declares, its functions' and its associated types', any text's. A
/// text reaches it by the trait it bounds by, calls through or names, or
/// by a method it calls, as a source of the program's own reaches a
/// crate's blanket impl of `Widget`; it is not what every source reads,
/// so a growth round that changes it keeps what each source that reaches
/// none of it read (#2698). None for an impl of no trait.
fn blanket_names(implementation: &item::Impl) -> Vec<(&str, Declared)> {
    let Some(item::TraitImpl::User { name, .. } | item::TraitImpl::Native { name, .. }) =
        &implementation.trait_
    else {
        return Vec::new();
    };
    std::iter::once(last(&name.text))
        .chain(
            implementation
                .functions
                .iter()
                .map(|function| function.name.text.as_str()),
        )
        .chain(
            implementation
                .associated
                .iter()
                .map(|(name, _)| name.text.as_str()),
        )
        .map(|name| (name, Declared::Any))
        .collect()
}

/// The names of the types `ty` writes, a type parameter's aside, each with
/// the key of the program's type it names, when it names one.
fn type_names<'t>(
    ty: &'t resolved::Type,
    names: &mut Vec<(&'t str, Option<&'t rawr_runtime::type_def::Key>)>,
) {
    match ty {
        resolved::Type::Unit(_) => {}
        resolved::Type::Tuple { members, .. } => {
            for member in members {
                type_names(member, names);
            }
        }
        resolved::Type::Reference { target, .. } => type_names(target, names),
        resolved::Type::Path(path) => {
            match &path.target {
                resolved::Target::Parameter => {}
                resolved::Target::Script {
                    identity: rawr_runtime::type_def::Identity::Script(key),
                    ..
                } => names.push((key.name(), Some(key))),
                _ => names.push((last(&path.name), None)),
            }
            for argument in &path.arguments {
                if let resolved::Argument::Type(argument) = argument {
                    type_names(argument, names);
                }
            }
        }
    }
}

/// The numbers of the declared names among `written`, each named through
/// a path that may lead to any module.
fn open<'n>(written: impl Iterator<Item = &'n str>, names: &Numbers) -> Vec<(usize, By)> {
    let mut writes = written
        .filter_map(|name| names.get(name).map(|number| (*number, By::Open)))
        .collect::<Vec<_>>();
    writes.sort_unstable_by_key(|(number, _)| *number);
    writes.dedup_by_key(|(number, _)| *number);
    writes
}

/// What a name a text writes can name (#1886): a declaration of its own
/// source, one of any module, or neither, a crate's alone.
#[derive(Clone, Copy, Default)]
struct Reach {
    local: bool,
    open: bool,
}

impl Reach {
    const NONE: Self = Self {
        local: false,
        open: false,
    };
    const LOCAL: Self = Self {
        local: true,
        open: false,
    };
    const OPEN: Self = Self {
        local: false,
        open: true,
    };

    /// How a name `source` writes so names a declared name.
    const fn by(self, source: source::Id) -> By {
        match self {
            Self { open: true, .. } => By::Open,
            Self { local: true, .. } => By::Local(source),
            _ => By::Foreign,
        }
    }
}

impl std::ops::BitOr for Reach {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self {
            local: self.local || other.local,
            open: self.open || other.open,
        }
    }
}

/// What each source's names can name (#1886). A name a source writes
/// alone names its own item, an import, or one a glob `use` brings in; one
/// below a path names what the path's first name leads to. So a name
/// reaches another module's declaration only through a path or an import
/// that may lead there, and a widget's `State` never reaches a screen's.
/// Each test errs toward reaching more: a path whose start the text
/// doesn't spell, `crate`, `self`, `super`, a module, or a name the source
/// doesn't know may lead to any module.
struct Scopes<'p> {
    sources: Vec<Names<'p>>,
    namespaces: BTreeMap<source::Id, &'p rawr_resolve::Namespace>,
    /// The crates of the extern prelude, the program's own and its path
    /// crates aside, which name no source's declaration.
    foreign: Option<&'p rawr_resolve::extern_prelude::Prelude>,
    /// The program's own crates and its path crates, by the names a path
    /// starts with.
    native: HashSet<String>,
    /// The source of each module, by its path from each of the program's
    /// own crates' roots, as a facade's entries are; `None` for a path two
    /// sources have.
    modules: HashMap<String, Option<source::Id>>,
}

/// What one source's names can name.
struct Names<'p> {
    /// The names its own structs, enums, traits and functions have.
    declared: HashSet<&'p str>,
    /// The modules its `mod`s declare.
    modules: HashSet<&'p str>,
    /// What each name its `use`s write reaches.
    imports: HashMap<&'p str, Reach>,
    /// What its glob `use`s bring in.
    globbed: Reach,
}

impl<'p> Scopes<'p> {
    fn new(
        (program, tables): (&'p Program, &'p instances::Instances),
        outlines: &'p Outlines,
        native: &Native,
    ) -> Self {
        let mut declared = vec![HashSet::new(); outlines.sources.len()];
        for (_, shell) in declarations(program, tables) {
            let name = match &shell.kind {
                item::Kind::Struct(declaration) => &declaration.name,
                item::Kind::Enum(declaration) => &declaration.name,
                item::Kind::Trait(declaration) => &declaration.name,
                item::Kind::Function(function) => &function.name,
                item::Kind::Use(_) | item::Kind::Impl(_) => continue,
            };
            if let Some(declared) = declared.get_mut(shell.source.index()) {
                declared.insert(name.text.as_str());
            }
        }
        let crates = program
            .own()
            .iter()
            .map(|own| own.as_str())
            .chain(native.roots.iter().map(AsRef::as_ref))
            .map(str::to_owned);
        let roots = program
            .own()
            .iter()
            .map(|own| own.replace('-', "_"))
            .collect::<Vec<_>>();
        let mut modules = HashMap::<String, Option<source::Id>>::new();
        for script in program.scripts() {
            for root in &roots {
                let path = std::iter::once(root.as_str())
                    .chain(
                        script
                            .namespace()
                            .modules()
                            .iter()
                            .map(|module| module.as_str()),
                    )
                    .collect::<Vec<_>>()
                    .join("::");
                let found = modules.entry(path).or_insert(Some(script.source()));
                if *found != Some(script.source()) {
                    *found = None;
                }
            }
        }
        let mut scopes = Self {
            sources: Vec::with_capacity(outlines.sources.len()),
            namespaces: program
                .scripts()
                .iter()
                .map(|script| (script.source(), script.namespace()))
                .collect(),
            foreign: program.crates(),
            native: crates
                .flat_map(|name| [name.replace('-', "_"), name])
                .collect(),
            modules,
        };
        for (outline, declared) in outlines.sources.iter().zip(declared) {
            let mut names = Names {
                declared,
                modules: outline.modules.iter().map(AsRef::as_ref).collect(),
                imports: HashMap::new(),
                globbed: Reach::NONE,
            };
            for (name, head) in outline.imports.iter() {
                let reach = scopes.start(&names, head, false);
                let entry = names.imports.entry(name).or_default();
                *entry = *entry | reach;
            }
            for head in outline.globs.iter() {
                names.globbed = names.globbed | scopes.start(&names, head, false);
            }
            scopes.sources.push(names);
        }
        scopes
    }

    /// The module of `source`.
    fn namespace(&self, source: source::Id) -> Option<&rawr_resolve::Namespace> {
        self.namespaces.get(&source).copied()
    }

    /// What the name `name`, which `source` writes below `head`, can name.
    fn reach(&self, source: source::Id, name: &str, head: &Head) -> Reach {
        let Some(names) = self.sources.get(source.index()) else {
            return Reach::LOCAL | Reach::OPEN;
        };
        match head {
            Head::Bare => {
                let imported = names.imports.get(name).copied().unwrap_or_default();
                Reach::LOCAL | imported | names.globbed
            }
            path => self.start(names, path, true),
        }
    }

    /// What a path that starts below `head` leads to in the source of
    /// `names`, through its imports when `imports` says so.
    fn start(&self, names: &Names<'_>, head: &Head, imports: bool) -> Reach {
        let start = match head {
            Head::Bare => return Reach::LOCAL,
            Head::Unknown => return Reach::LOCAL | Reach::OPEN,
            Head::Path(start) => start.as_ref(),
        };
        match start {
            "crate" | "self" | "super" => return Reach::OPEN,
            "Self" => return Reach::LOCAL,
            _ => {}
        }
        let imported = imports.then(|| names.imports.get(start)).flatten();
        let mut reach = imported.copied().unwrap_or_default();
        if names.declared.contains(start) {
            reach = reach | Reach::LOCAL;
        }
        if names.modules.contains(start) {
            reach = reach | Reach::OPEN;
        }
        let known =
            imported.is_some() || names.declared.contains(start) || names.modules.contains(start);
        if known || self.is_foreign(start) {
            reach
        } else {
            Reach::OPEN
        }
    }

    /// Whether a path that starts with `start` names a crate of the extern
    /// prelude that holds no declaration of the program.
    fn is_foreign(&self, start: &str) -> bool {
        let prelude = match self.foreign {
            Some(prelude) => prelude.holds(start),
            None => matches!(start, "std" | "core"),
        };
        prelude && !self.native.contains(start)
    }

    /// Which texts' names reach `entry`: the source whose module its paths
    /// are in, when one is.
    fn entry(&self, entry: &outline::Entry) -> Declared {
        let source = entry
            .module()
            .and_then(|module| self.modules.get(module).copied().flatten());
        match source {
            Some(source) => Declared::In(source),
            None if entry.declared() => Declared::Native,
            None => Declared::Any,
        }
    }

    /// The numbers of the declared names among `written`, which `source`
    /// writes, each as it names it.
    fn writes<'n>(
        &self,
        source: source::Id,
        written: impl Iterator<Item = (&'n str, &'n Head)>,
        names: &Numbers,
    ) -> Vec<(usize, By)> {
        let mut writes = written
            .filter_map(|(name, head)| {
                let number = *names.get(name)?;
                Some((number, self.reach(source, name, head).by(source)))
            })
            .collect::<Vec<_>>();
        // In one order whatever order the text writes them in, so the
        // names a later build carries over from the last (`Base::extend`)
        // are the ones it would write.
        writes.sort_unstable();
        writes.dedup();
        writes
    }
}

/// The last segment of the path `name`.
fn last(name: &str) -> &str {
    name.rsplit("::").next().unwrap_or(name)
}

/// The digest of what `write` writes, each position written by `places`
/// when there are some and each item and method id unnumbered; `None` when
/// it can't be written.
fn digest(
    places: Option<&Places>,
    write: impl FnOnce(&mut Written) -> std::fmt::Result,
) -> Option<[u8; 32]> {
    let mut written = Written(Sha256::new());
    rawr_runtime::item::unnumbered(|| match places {
        Some(places) => places.writing(|| write(&mut written)),
        None => write(&mut written),
    })
    .ok()?;
    Some(written.0.finalize().into())
}

/// What another source's lowering reads of `kind`: it, but for its
/// functions' and its impls' methods' bodies' tokens and its inert
/// attributes (`rawr_runtime::item::inert`). A body's spans and its text when
/// Rawr wrote it stay. A trait's provided bodies stay, as each impl that
/// doesn't override one receives it.
/// [`outlined`] of `kind`, an impl's without its functions, which are each
/// a declaration of their own (`Declarations::new`), as a crate-source
/// module's inherent trait's (`named_functions`).
fn header(kind: &item::Kind) -> item::Kind {
    let named = named_functions(kind).is_some();
    let mut kind = outlined(kind);
    match &mut kind {
        item::Kind::Impl(implementation) if named => {
            implementation.functions = Box::default();
        }
        item::Kind::Trait(declaration) if named => {
            declaration.functions = Box::default();
            declaration.provided = Box::default();
        }
        // A `use`'s header: each binding is a declaration of its own, with
        // the traits it names, and the `use` is written where it starts.
        item::Kind::Use(declaration) => {
            let bound = |name: &rawr_runtime::ImmutableString| {
                declaration
                    .bindings
                    .iter()
                    .any(|binding| binding.name.text.as_str() == last(name))
            };
            declaration.traits = declaration
                .traits
                .iter()
                .filter(|name| !bound(name))
                .cloned()
                .collect();
            declaration.bindings = Box::default();
            let start = declaration.span.start();
            declaration.span = Span::new(start, start);
            declaration.header.span = Span::new(start, start);
        }
        _ => {}
    }
    kind
}

/// What a miss calls `kind`, an item with no key: an impl by its trait
/// and its type, a `use` as one.
fn unkeyed(kind: &item::Kind) -> String {
    match kind {
        item::Kind::Impl(implementation) => {
            let mut types = Vec::new();
            type_names(&implementation.owner, &mut types);
            let owner = types.first().map_or("a type", |(name, _)| name);
            match &implementation.trait_ {
                Some(item::TraitImpl::User { name, .. } | item::TraitImpl::Native { name, .. }) => {
                    format!("the impl of `{}` for `{owner}`", last(&name.text))
                }
                None => format!("the impl of `{owner}`"),
            }
        }
        item::Kind::Use(_) => "a `use`".to_owned(),
        _ => "an item".to_owned(),
    }
}

/// The functions of `kind` a call reaches by their names, each a
/// declaration of its own, with its header's span, which its own
/// declaration's text is: an impl's, and those of the trait that holds a
/// crate type's inherent methods a crate-source module gives it
/// (`naming::is_inherent`), whose functions a call names as an inherent
/// one's. A trait impl's function code calls without its name is a read
/// of what looked it up (`Models::trait_functions`). `None` for any other
/// item.
fn named_functions(kind: &item::Kind) -> Option<(&[item::Function], Span)> {
    match kind {
        item::Kind::Impl(implementation) => {
            Some((&implementation.functions[..], implementation.header.span))
        }
        item::Kind::Trait(declaration)
            if rawr_runtime::naming::is_inherent(&declaration.name.text) =>
        {
            Some((&declaration.functions[..], declaration.header.span))
        }
        _ => None,
    }
}

/// `function` of an inherent impl as another source reads it, as
/// [`outlined`] writes an impl's.
fn outlined_function(function: &item::Function) -> item::Function {
    let mut function = function.clone();
    meaningful(&mut function.header.attributes);
    if !function.body.constant {
        function.body.syntax = rawr_runtime::item::BodySyntax::default();
    }
    function
}

fn outlined(kind: &item::Kind) -> item::Kind {
    let mut kind = kind.clone();
    match &mut kind {
        item::Kind::Use(declaration) => meaningful(&mut declaration.header.attributes),
        item::Kind::Struct(declaration) => {
            meaningful(&mut declaration.header.attributes);
            for field in &mut declaration.fields {
                meaningful(&mut field.attributes);
            }
        }
        item::Kind::Enum(declaration) => {
            meaningful(&mut declaration.header.attributes);
            for variant in &mut declaration.variants {
                meaningful(&mut variant.attributes);
                for attributes in &mut variant.field_attributes {
                    meaningful(attributes);
                }
            }
        }
        item::Kind::Impl(implementation) => {
            meaningful(&mut implementation.header.attributes);
            for function in &mut implementation.functions {
                meaningful(&mut function.header.attributes);
                if !function.body.constant {
                    function.body.syntax = rawr_runtime::item::BodySyntax::default();
                }
            }
        }
        item::Kind::Trait(declaration) => {
            meaningful(&mut declaration.header.attributes);
            for function in &mut declaration.functions {
                meaningful(&mut function.header.attributes);
            }
        }
        item::Kind::Function(function) => {
            meaningful(&mut function.header.attributes);
            if !function.body.constant {
                function.body.syntax = rawr_runtime::item::BodySyntax::default();
            }
        }
    }
    kind
}

/// `attributes` without the inert ones.
fn meaningful(attributes: &mut Box<[rawr_runtime::item::Attribute]>) {
    if attributes.iter().any(rawr_runtime::item::Attribute::inert) {
        *attributes = attributes
            .iter()
            .filter(|attribute| !attribute.inert())
            .cloned()
            .collect();
    }
}

/// The source of each function's and method's body, by its key.
fn callers(program: &Program) -> BTreeMap<&rawr_runtime::item::Key, source::Id> {
    program
        .items()
        .iter()
        .filter_map(|shell| Some((shell.key.as_ref()?, shell.source)))
        .chain(
            program
                .methods()
                .iter()
                .chain(program.builtin_methods())
                .map(|definition| (definition.key(), definition.source())),
        )
        .collect()
}

/// What only `source`'s bodies read: the paths and imports its bodies
/// resolve; zeros when they resolve none. The instances their calls take
/// are `Calls`'.
fn own(program: &Program, source: source::Id) -> Option<[u8; 32]> {
    fn in_source<V>(
        map: &BTreeMap<(source::Id, Span), V>,
        source: source::Id,
    ) -> impl Iterator<Item = (&Span, &V)> {
        map.range((source, Span::new(Position::NONE, Position::NONE))..)
            .take_while(move |((at, _), _)| *at == source)
            .map(|((_, span), value)| (span, value))
    }
    let mut written = Written(Sha256::new());
    let mut wrote = false;
    for (span, key) in in_source(program.qualified_functions(), source) {
        write!(written, "f{span:?}|{key:?}|").ok()?;
        wrote = true;
    }
    for (span, owner) in in_source(program.qualified_owners(), source) {
        write!(written, "o{span:?}|{owner:?}|").ok()?;
        wrote = true;
    }
    for (span, owner) in in_source(program.qualified_pattern_owners(), source) {
        write!(written, "p{span:?}|{owner:?}|").ok()?;
        wrote = true;
    }
    for (span, path) in in_source(program.qualified_rust(), source) {
        write!(written, "r{span:?}|{path:?}|").ok()?;
        wrote = true;
    }
    for (span, name) in in_source(program.qualified_traits(), source) {
        write!(written, "t{span:?}|{name:?}|").ok()?;
        wrote = true;
    }
    if let Some(imports) = program.lexical().get(&source) {
        write!(written, "l{imports:?}|").ok()?;
        wrote = true;
    }
    Some(if wrote {
        written.0.finalize().into()
    } else {
        [0; 32]
    })
}

/// The digest among `written` of what only `source`'s bodies read.
fn of(
    written: &mut BTreeMap<Option<source::Id>, Written>,
    source: Option<source::Id>,
) -> &mut Written {
    written
        .entry(source)
        .or_insert_with(|| Written(Sha256::new()))
}

/// `text`, after its length, so two texts never run together.
pub(super) fn framed(digest: &mut Sha256, text: &str) {
    digest.update(text.len().to_le_bytes());
    digest.update(text.as_bytes());
}

/// A digest written to as text, as `Debug` writes a value.
pub(super) struct Written(pub(super) Sha256);

impl std::fmt::Write for Written {
    fn write_str(&mut self, text: &str) -> std::fmt::Result {
        self.0.update(text.as_bytes());
        Ok(())
    }
}

impl std::io::Write for Written {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What another source's lowering reads of one source's text (#1646): its
/// tokens outside its function and method bodies and its inert attributes
/// (`item::inert`), where each of them starts, which its positions are
/// written by, and the names its whole text writes, which reach the
/// declarations its lowering reads (#1718).
#[derive(Clone, serde::Deserialize, serde::Serialize)]
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct Outline {
    /// What it is the outline of: its text and bodies (`outlines`).
    key: [u8; 32],
    /// What a walk over the declarations reads of it (`Declarations::
    /// key`): the names it mentions, its imports, its glob imports and the
    /// modules it declares, which a save that edits a body without a new
    /// name keeps.
    names: [u8; 32],
    tokens: [u8; 32],
    places: Places,
    /// Each name its tokens write, with where it starts and the path it is
    /// below, but the names a declaration gives (a function, a field, a
    /// parameter).
    identifiers: rawr_runtime::Shared<[(Box<str>, Position, Head)]>,
    /// Each name its whole text writes, its bodies' too, with the path it
    /// is below, once.
    mentioned: rawr_runtime::Shared<[(Box<str>, Head)]>,
    /// Each name its whole text writes, its bodies' too, with where it
    /// starts and the path it is below, in order: what one function of a
    /// crate-source module writes of them (`Scoped`).
    named: rawr_runtime::Shared<[(Box<str>, Position, Head)]>,
    /// Each name a `use` writes, with the path the `use` starts with.
    imports: rawr_runtime::Shared<[(Box<str>, Head)]>,
    /// The path each glob `use` starts with.
    globs: rawr_runtime::Shared<[Head]>,
    /// Each module a `mod` declares.
    modules: rawr_runtime::Shared<[Box<str>]>,
    /// Where each name no visibility marks starts, in order: a struct's
    /// private fields' among them (`outside`).
    private: rawr_runtime::Shared<[Position]>,
}

/// Each entry of `mentioned`, the names a text writes in order, that is
/// `name`.
fn named<'m>(mentioned: &'m [(Box<str>, Head)], name: &str) -> &'m [(Box<str>, Head)] {
    let from = mentioned.partition_point(|(written, _)| **written < *name);
    let count = mentioned[from..].partition_point(|(written, _)| **written == *name);
    &mentioned[from..from + count]
}

/// The path a name is below, as a text writes it (#1886): what the name
/// can name follows from it (`Names::reach`).
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize)]
enum Head {
    /// Written alone: `State`.
    Bare,
    /// Below a path that starts with this name: `home` of `home::Model`,
    /// or of each name a `use` statement writes.
    Path(Box<str>),
    /// Below a path whose start the text doesn't spell as names:
    /// `Vec::<T>::new`, `<T as Trait>::N`, `::std::mem::take`.
    Unknown,
}

impl Head {
    /// Write it into `digest` (`Declarations::key`).
    fn write(&self, digest: &mut Sha256) {
        match self {
            Self::Bare => digest.update([0]),
            Self::Path(start) => {
                digest.update([1]);
                framed(digest, start);
            }
            Self::Unknown => digest.update([2]),
        }
    }
}

impl Outline {
    /// The outline of `text`, whose function and method bodies are
    /// `bodies`, in order, which `key` digests.
    fn new(engine: &Engine, text: &str, bodies: &[Span], key: [u8; 32]) -> Self {
        // A body within another body is the outer body's.
        let mut merged = Vec::<(Position, Position)>::with_capacity(bodies.len());
        for (start, end) in bodies
            .iter()
            .filter(|span| !span.is_none())
            .map(|span| (span.start(), span.end()))
        {
            match merged.last_mut() {
                Some((_, last)) if start <= *last => *last = (*last).max(end),
                _ => merged.push((start, end)),
            }
        }
        let tokens = rawr_runtime::tokenizer::rust::lex_rust(engine, text);
        let private = private_names(&tokens);
        let paths = Paths::new(&tokens);
        let mut starts = Vec::new();
        let mut identifiers = Vec::new();
        let mut mentioned = Vec::new();
        let mut named = Vec::new();
        let mut written = Written(Sha256::new());
        let mut next = 0;
        let mut index = 0;
        while let Some((token, position)) = tokens.get(index) {
            if *token == Token::EOF {
                break;
            }
            if let Token::Identifier(name) = token {
                mentioned.push((Box::<str>::from(name.as_str()), paths.heads[index].clone()));
                named.push((
                    Box::<str>::from(name.as_str()),
                    *position,
                    paths.heads[index].clone(),
                ));
            }
            while merged.get(next).is_some_and(|(_, end)| end <= position) {
                next += 1;
            }
            if merged.get(next).is_some_and(|(start, _)| start <= position) {
                index += 1;
                continue;
            }
            if let Some(length) = inert_attribute(&tokens[index..]) {
                index += length;
                continue;
            }
            // A token's `Debug` can't fail to write.
            let _ = write!(written, "{token:?}|");
            starts.push(*position);
            // A name a declaration gives, a function's, a field's, a
            // parameter's or a generic parameter's, names nothing it
            // reads (#1725).
            let given = index
                .checked_sub(1)
                .is_some_and(|before| matches!(tokens[before].0, Token::Fn))
                || matches!(tokens.get(index + 1), Some((Token::Colon, _)));
            if let Token::Identifier(name) = token
                && !given
            {
                identifiers.push((
                    Box::<str>::from(name.as_str()),
                    *position,
                    paths.heads[index].clone(),
                ));
            }
            index += 1;
        }
        mentioned.sort_unstable();
        mentioned.dedup();
        let mut names = Written(Sha256::new());
        // A name's and a head's `Debug` can't fail to write.
        let _ = write!(
            names,
            "{mentioned:?}|{:?}|{:?}|{:?}",
            paths.imports, paths.globs, paths.modules
        );
        Self {
            key,
            names: names.0.finalize().into(),
            tokens: written.0.finalize().into(),
            places: Places::new(starts),
            identifiers: identifiers.into(),
            mentioned: mentioned.into(),
            named: named.into(),
            imports: paths.imports.into(),
            globs: paths.globs.into(),
            modules: paths.modules.into(),
            private,
        }
    }

    /// Each way its whole text writes `name`.
    fn mentions(&self, name: &str) -> &[(Box<str>, Head)] {
        named(&self.mentioned, name)
    }

    /// [`Self::identifiers`] within `span` but those within `but`.
    fn identifiers_but<'s>(
        &'s self,
        span: Span,
        but: &'s [Span],
    ) -> impl Iterator<Item = (&'s str, &'s Head)> {
        let from = self
            .identifiers
            .partition_point(|(_, at, _)| *at < span.start());
        let to = self
            .identifiers
            .partition_point(|(_, at, _)| *at <= span.end())
            .max(from);
        self.identifiers[from..to]
            .iter()
            .filter(|(_, at, _)| {
                !but.iter()
                    .any(|span| span.start() <= *at && *at <= span.end())
            })
            .map(|(name, _, head)| (name.as_ref(), head))
    }

    /// The names its tokens within `span` write, each with the path it is
    /// below.
    fn identifiers(&self, span: Span) -> impl Iterator<Item = (&str, &Head)> {
        let from = self
            .identifiers
            .partition_point(|(_, at, _)| *at < span.start());
        let to = self
            .identifiers
            .partition_point(|(_, at, _)| *at <= span.end())
            .max(from);
        self.identifiers[from..to]
            .iter()
            .map(|(name, _, head)| (name.as_ref(), head))
    }
}

/// The paths a text's names are below (`Head`), and what its `use` and
/// `mod` statements write.
struct Paths {
    /// Each token's head, by its index: `Bare` for a token not a name.
    heads: Vec<Head>,
    imports: Vec<(Box<str>, Head)>,
    globs: Vec<Head>,
    modules: Vec<Box<str>>,
}

impl Paths {
    fn new(tokens: &[(Token, Position)]) -> Self {
        let mut paths = Self {
            heads: vec![Head::Bare; tokens.len()],
            imports: Vec::new(),
            globs: Vec::new(),
            modules: Vec::new(),
        };
        // The tokens but comments, by their indices.
        let read = (0..tokens.len())
            .filter(|index| !matches!(tokens[*index].0, Token::Comment(_)))
            .collect::<Vec<_>>();
        let token = |at: usize| &tokens[read[at]].0;
        // Within a `use` statement: the path it starts with, once read, and
        // how many groups deep it is.
        let mut statement: Option<(Option<Box<str>>, usize)> = None;
        for at in 0..read.len() {
            let current = token(at);
            if let Some((start, depth)) = &mut statement {
                match current {
                    Token::SemiColon | Token::EOF if *depth == 0 => statement = None,
                    Token::LeftBrace => *depth += 1,
                    Token::RightBrace => *depth = depth.saturating_sub(1),
                    Token::Multiply => paths.globs.push(head(start.as_deref())),
                    _ => {
                        if let Some(name) = word(current) {
                            let start = start.get_or_insert_with(|| name.into());
                            paths.heads[read[at]] = Head::Path(start.clone());
                            if let Token::Identifier(name) = current {
                                paths
                                    .imports
                                    .push((name.as_str().into(), Head::Path(start.clone())));
                            }
                        }
                    }
                }
                continue;
            }
            match current {
                Token::Use => statement = Some((None, 0)),
                Token::Mod => {
                    if let Some(Token::Identifier(name)) = read.get(at + 1).map(|_| token(at + 1)) {
                        paths.modules.push(name.as_str().into());
                    }
                }
                Token::Identifier(_) => paths.heads[read[at]] = Self::head(at, &token),
                _ => {}
            }
        }
        paths
    }

    /// The head of the name at `at` among the read tokens `token` gives:
    /// the first name of the `a::b::` it follows, if any.
    fn head<'t>(at: usize, token: &impl Fn(usize) -> &'t Token) -> Head {
        let follows = |at: usize| at.checked_sub(1).map(token);
        if !matches!(follows(at), Some(Token::DoubleColon)) {
            return Head::Bare;
        }
        // The `::` before the name.
        let mut colons = at - 1;
        loop {
            let Some(start) = colons.checked_sub(1) else {
                return Head::Unknown;
            };
            let Some(name) = word(token(start)) else {
                return Head::Unknown;
            };
            match follows(start) {
                Some(Token::DoubleColon) => colons = start - 1,
                _ => return Head::Path(name.into()),
            }
        }
    }
}

/// The name `token` writes as a path segment: a name, a keyword the lexer
/// keeps as written (`crate`, `super`), or `self`.
fn word(token: &Token) -> Option<&str> {
    match token {
        Token::Identifier(name) | Token::Reserved(name) => Some(name.as_str()),
        Token::SelfValue => Some("self"),
        _ => None,
    }
}

/// The head of a path that starts with `start`: `Unknown` when the text
/// doesn't spell it.
fn head(start: Option<&str>) -> Head {
    start.map_or(Head::Unknown, |start| Head::Path(start.into()))
}

/// Where each name in `tokens` that no visibility marks and a `:` follows
/// starts, after a `{`, a `,` or an attribute's `]`: a private field's
/// among them. A field a macro names (`$name: u32`) isn't, so it is read
/// as public.
fn private_names(tokens: &[(Token, Position)]) -> rawr_runtime::Shared<[Position]> {
    let mut names = Vec::new();
    let mut before: Option<&Token> = None;
    for (index, (token, position)) in tokens.iter().enumerate() {
        if matches!(token, Token::Comment(_)) {
            continue;
        }
        if matches!(token, Token::Identifier(_))
            && matches!(
                before,
                Some(Token::LeftBrace | Token::Comma | Token::RightBracket)
            )
            && matches!(tokens.get(index + 1), Some((Token::Colon, _)))
        {
            names.push(*position);
        }
        before = Some(token);
    }
    names.into()
}

/// How many tokens the inert attribute `tokens` starts with spans, through
/// its `]` (`item::inert`); `None` when they start no inert attribute.
fn inert_attribute(tokens: &[(Token, Position)]) -> Option<usize> {
    let mut rest = tokens.iter().map(|(token, _)| token).enumerate();
    let (_, Token::Hash) = rest.next()? else {
        return None;
    };
    let mut next = rest.next()?;
    if matches!(next, (_, Token::Bang)) {
        next = rest.next()?;
    }
    let (_, Token::LeftBracket) = next else {
        return None;
    };
    let mut path = Vec::new();
    let mut depth = 1_usize;
    let mut reading = true;
    for (index, token) in rest {
        match token {
            Token::Identifier(name) if reading => path.push(name.as_str()),
            Token::DoubleColon if reading && !path.is_empty() => {}
            Token::LeftBracket => {
                reading = false;
                depth += 1;
            }
            Token::RightBracket if depth == 1 => {
                return rawr_runtime::item::inert(path.into_iter()).then_some(index + 1);
            }
            Token::RightBracket => depth -= 1,
            Token::EOF => return None,
            _ => reading = false,
        }
    }
    None
}

/// The outlines a compiler wrote, by their texts and bodies: a text or
/// bodies that didn't change aren't outlined again.
struct Outlined {
    /// Each outline by its key (`Outline::key`).
    by_key: BTreeMap<[u8; 32], Outline>,
    /// Each text the last outlines read, framed, by where it is: a text
    /// the program still holds where it was is the one framed, so its
    /// outline's key starts from it rather than reading the text again.
    framed: BTreeMap<usize, Framed>,
}

/// A text with its digest framed (`framed`), which holds the text, so no
/// other text is where it is while it is kept.
struct Framed {
    text: ImmutableString,
    digest: Sha256,
}

impl Outlined {
    const fn new() -> Self {
        Self {
            by_key: BTreeMap::new(),
            framed: BTreeMap::new(),
        }
    }
}

/// Which text of a source an outline is of, which names its file on disk.
#[derive(Clone, Copy)]
pub(super) enum Text {
    /// The source's text.
    Source,
    /// Its script: its statements outside its items.
    Script,
}

/// The outlines of the program's sources and scripts, those `outlined`
/// keeps reused, and `outlined` then the outlines this program has. An
/// outline `outlined` doesn't keep is read from `disk`, a runner's, where
/// an earlier runner kept it at the same key (#1898), or made and kept
/// there.
fn outlines(
    engine: &Engine,
    program: &Program,
    outlined: &mut Outlined,
    mut disk: Option<&mut Disk>,
) -> Outlines {
    let mut bodies = BTreeMap::<source::Id, Vec<Span>>::new();
    for shell in program.items().iter() {
        // A trait's provided bodies are left out whether or not an impl
        // receives one, whose method's body it is: an impl that overrides
        // the last that received one keeps the trait's outline (#2698).
        let functions = match &shell.kind {
            item::Kind::Function(function) => std::slice::from_ref(function),
            item::Kind::Trait(declaration) => &declaration.functions[..],
            _ => &[],
        };
        for function in functions {
            if !function.body.constant
                && function.body.text.is_none()
                && !function.body.span.is_none()
            {
                bodies
                    .entry(shell.source)
                    .or_default()
                    .push(function.body.span);
            }
        }
    }
    for definition in program.methods().iter().chain(program.builtin_methods()) {
        if !definition.constant() && definition.body_text().is_none() {
            bodies
                .entry(definition.source())
                .or_default()
                .push(definition.body());
        }
    }
    // An instance's body is its template's, in its template's source.
    for spans in bodies.values_mut() {
        spans.sort_unstable();
        spans.dedup();
    }
    let mut earlier = std::mem::take(&mut outlined.by_key);
    let mut was_framed = std::mem::take(&mut outlined.framed);
    let mut outline = |identity: &str, of: Text, text: &ImmutableString, spans: &[Span]| {
        // The program holds a text it held before where it was: an
        // earlier round's of the compile, or a save's whose source is as
        // it was.
        let at = text.as_ptr() as usize;
        let digest = match was_framed.remove(&at) {
            Some(was) if was.text.ptr_eq(text) => was.digest,
            _ => {
                let mut digest = Sha256::new();
                framed(&mut digest, text);
                digest
            }
        };
        let mut written = Written(digest.clone());
        outlined.framed.insert(
            at,
            Framed {
                text: text.clone(),
                digest,
            },
        );
        // A span's `Debug` can't fail to write.
        let _ = write!(written, "{spans:?}");
        let key: [u8; 32] = written.0.finalize().into();
        let entry = disk::Entry {
            identity,
            kind: disk::Kind::Text(of),
            key: &key,
        };
        let outline = earlier
            .remove(&key)
            .or_else(|| outlined.by_key.get(&key).cloned())
            .or_else(|| disk.as_deref_mut()?.read::<Outline>(engine, entry))
            .unwrap_or_else(|| {
                let outline = Outline::new(engine, text, spans, key);
                if let Some(disk) = disk.as_deref_mut() {
                    disk.write_later(engine, entry, outline.clone());
                }
                outline
            });
        outlined.by_key.insert(key, outline.clone());
        outline
    };
    let sources = program
        .source()
        .shared_texts()
        .enumerate()
        .map(|(index, text)| {
            let source = source::Id::from_index(index);
            let spans = bodies.get(&source).map_or(&[][..], Vec::as_slice);
            outline(
                program.source().identity_at(source),
                Text::Source,
                text,
                spans,
            )
        })
        .collect();
    let scripts = program
        .scripts()
        .iter()
        .map(|script| {
            let identity = program.source().identity_at(script.source());
            outline(identity, Text::Script, script.shared_text(), &[])
        })
        .collect();
    Outlines { sources, scripts }
}

/// The outlines of a program's sources and of their scripts, each by its
/// index.
struct Outlines {
    sources: Vec<Outline>,
    scripts: Vec<Outline>,
}

#[cfg(test)]
mod tests {
    use super::{disk, outlines, Disk, Interface, Models, Native, Outline, Outlined};
    use super::{write_held, Held, Instances, Remembered, Text, Written};
    use rawr_resolve::Program;
    use rawr_runtime::program::source;
    use rawr_runtime::Engine;
    use rawr_runtime::ImmutableString;
    use sha2::{Digest as _, Sha256};
    use std::collections::{BTreeMap, BTreeSet};

    const SOURCE: &str = "struct State { title: String }\n\
        impl State { fn title(&self) -> &str { &self.title } }\n\
        fn main() { let state = State { title: String::new() }; state.title(); }\n";

    fn program(engine: &Engine, text: &str) -> Program {
        rawr_resolve::resolve(engine.parse_unit(text).unwrap(), engine.host_registry()).unwrap()
    }

    /// What each source's lowering reads of `text`'s program, what an
    /// earlier interface made reused from `remembered`, and from `disk`,
    /// a runner's, where an earlier runner kept it.
    fn interface(
        engine: &Engine,
        text: &str,
        remembered: &mut Remembered,
        disk: Option<&mut Disk>,
    ) -> Interface {
        let program = program(engine, text);
        let runtime =
            rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
        let models = Models::new(
            &program,
            &Default::default(),
            runtime,
            engine.host_registry().share(),
            engine,
        );
        let native = Native::new(&program, &models.host);
        Interface::new(engine, &program, &models, remembered, disk, &native, None).unwrap()
    }

    /// A key that misses names the first of its inputs that differs: a
    /// field a declaration the source names gains is the program's
    /// declarations it reaches, and an unchanged program differs in none
    /// (D1167.1).
    #[test]
    fn a_miss_names_the_input_that_changed() {
        let engine = Engine::new();
        let root = source::Id::from_index(0);
        let mut remembered = Remembered::new();
        let before = interface(&engine, SOURCE, &mut remembered, None);
        let again = interface(&engine, SOURCE, &mut remembered, None);
        assert_eq!(before.of(root).first_difference(again.of(root)), None);
        let field = SOURCE
            .replace("title: String }", "title: String, seen: bool }")
            .replace("String::new() }", "String::new(), seen: false }");
        let after = interface(&engine, &field, &mut remembered, None);
        assert_eq!(
            before.of(root).first_difference(after.of(root)),
            Some(super::Input::ProgramDeclarations)
        );
    }

    /// An interface whose walks an earlier one made reads each walk's
    /// declarations as an interface made anew reads them: a declaration
    /// whose digest changed is read again by the walks that reach it, and
    /// each other walk's reads are reused (#2698).
    #[test]
    fn reused_reads_of_the_walks_are_those_read_anew() {
        let engine = Engine::new();
        let text = |limit: u32| {
            format!(
                "const LIMIT: u32 = {limit};\n\
                 struct State {{ title: String }}\n\
                 fn main() {{ let state = State {{ title: String::new() }}; \
                 let _ = (state.title, LIMIT); }}\n"
            )
        };
        let mut remembered = Remembered::new();
        let before = interface(&engine, &text(3), &mut remembered, None);
        let walks = remembered.walks_made();
        let after = interface(&engine, &text(4), &mut remembered, None);
        assert_eq!(remembered.walks_made(), walks, "the walks are reused");
        assert_ne!(after, before, "the constant's digest is read");
        assert_eq!(
            after,
            interface(&engine, &text(4), &mut Remembered::new(), None)
        );
        let again = interface(&engine, &text(4), &mut remembered, None);
        assert_eq!(again, after);
    }

    /// An item's lines are those `split_inclusive` finds, read from where
    /// the item starts, and a walk reaches a changed declaration whether
    /// it finds it by halves or by marks.
    #[test]
    fn an_items_lines_and_a_walks_changed_declarations_are_found_directly() {
        for text in ["", "a", "a\n", "a\nbc\n\nd", "a\nbc\n\nd\n"] {
            let lines = super::Lines::of(text);
            let split = text
                .split_inclusive('\n')
                .enumerate()
                .map(|(line, text)| (line + 1, text))
                .collect::<Vec<_>>();
            for (first, last) in [(1, usize::MAX), (2, 3), (3, 2), (4, 9), (0, 1)] {
                let expected = split
                    .iter()
                    .filter(|(line, _)| (first..=last).contains(line))
                    .copied()
                    .collect::<Vec<_>>();
                assert_eq!(lines.between(first, last).collect::<Vec<_>>(), expected);
            }
        }
        let entries = (0..64)
            .map(|index| super::Reached::entry(index * 2, index % 3 == 0))
            .collect();
        let walk = super::Reached(entries);
        let marks = |indices: &[usize]| {
            let mut changed = vec![false; 160];
            for index in indices {
                changed[*index] = true;
            }
            changed
        };
        for (indices, reached) in [
            (&[5][..], false),
            (&[6][..], true),
            (&[0][..], true),
            (&[127][..], false),
            (&(1..=99).step_by(2).collect::<Vec<_>>()[..], false),
            (&(1..=99).collect::<Vec<_>>()[..], true),
        ] {
            assert_eq!(
                walk.reaches((&marks(indices), indices)),
                reached,
                "{indices:?}"
            );
        }
    }

    /// What every source reads of the package and its crates is the same
    /// with the program's hidden dependencies on the crates a growth round
    /// runs from source, and another with a dependency the manifest names
    /// (#2698).
    #[test]
    fn a_hidden_dependency_keeps_what_identifies_the_package_and_crates() {
        let written = |dependencies: &[&str]| {
            let dependencies = dependencies
                .iter()
                .map(|name| ImmutableString::from(*name))
                .collect::<Vec<_>>();
            let crates = rawr_resolve::extern_prelude::Prelude::new(
                &dependencies,
                std::path::Path::new("/project"),
            );
            let mut written = Written(Sha256::new());
            super::write_package(&mut written, ("app", None), Some(&crates)).unwrap();
            <[u8; 32]>::from(written.0.finalize())
        };
        let own = written(&["iced"]);
        assert_eq!(
            written(&[
                "iced",
                "__rawr_source_iced_widget",
                "__rawr_source_iced_core"
            ]),
            own
        );
        assert_ne!(written(&["iced", "palette"]), own);
    }

    /// A method a growth round adds to a crate-source module's inherent
    /// methods of a crate type, which the module holds as an impl of a
    /// trait of their own, and an item a round adds before the items of a
    /// source with an impl that takes a std trait's provided functions,
    /// keep each declaration a source that calls another method reaches as
    /// it was: each function of that trait and of its impl is a
    /// declaration of its own, and a provided function whose text is std's
    /// is its impl's (#2698).
    #[test]
    fn a_method_or_an_item_a_round_adds_keeps_the_declarations_its_siblings_reach() {
        let engine = Engine::new();
        let root = source::Id::from_index(0);
        let text = |added: &str, before: &str| {
            format!(
                "{before}struct Tree {{ size: i64 }}\n\
                 pub trait __rawr_inherent__Tree {{\n    fn size(&self) -> i64;\n{}}}\n\
                 impl __rawr_inherent__Tree for Tree {{\n    \
                 fn size(&self) -> i64 {{ self.size }}\n{}}}\n\
                 struct Counter {{ left: i64 }}\n\
                 impl Iterator for Counter {{\n    type Item = i64;\n    \
                 fn next(&mut self) -> Option<i64> {{ self.left -= 1; \
                 if self.left < 0 {{ None }} else {{ Some(self.left) }} }}\n}}\n\
                 fn main() {{ let tree = Tree {{ size: 2 }}; let _ = tree.size(); \
                 let counter = Counter {{ left: 3 }}; let _ = counter.count(); }}\n",
                if added.is_empty() {
                    String::new()
                } else {
                    format!("    fn {added}(&self) -> i64;\n")
                },
                if added.is_empty() {
                    String::new()
                } else {
                    format!("    fn {added}(&self) -> i64 {{ self.size * 2 }}\n")
                },
            )
        };
        let reached = |text: &str| {
            let reached = interface(&engine, text, &mut Remembered::new(), None).reached(root);
            reached.list().cloned().unwrap_or_default()
        };
        let before = reached(&text("", ""));
        for after in [
            text("double", ""),
            // Before each item: a place in std's text that was the
            // trait's falls in it now.
            text("", "fn helper() -> i64 { 1 }\n\n\n"),
        ] {
            let now = reached(&after);
            // The root's text is each declaration's: it reaches the added
            // method too.
            let kept = before.iter().filter(|lookup| !now.contains(lookup));
            assert_eq!(
                kept.collect::<Vec<_>>(),
                Vec::<&super::Lookup>::new(),
                "{after}"
            );
        }
    }

    /// What the program holds of no item a growth round adds, a template
    /// no item declares here, is a declaration of its own, which its name
    /// reaches: a source that names it reads it, and one that doesn't
    /// reads what it read, its declarations no name reaches among it
    /// (#2698).
    #[test]
    fn what_no_item_holds_is_read_by_the_sources_that_name_it() {
        let engine = Engine::new();
        let root = source::Id::from_index(0);
        let read = |text: &str, phantom: bool| {
            let program = program(&engine, text);
            let runtime =
                rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), &program);
            let mut instances = crate::instances::Instances::default();
            if phantom {
                let key = rawr_resolve::Namespace::new("elsewhere", &["far"])
                    .item_key("phantom", rawr_runtime::item::Kind::Function);
                instances.templates.insert(key, Vec::new());
            }
            let models = Models::new(
                &program,
                &instances,
                runtime,
                engine.host_registry().share(),
                &engine,
            );
            let native = Native::new(&program, &models.host);
            Interface::new(
                &engine,
                &program,
                &models,
                &mut Remembered::new(),
                None,
                &native,
                None,
            )
            .unwrap()
            .of(root)
            .clone()
        };
        assert_eq!(
            read(SOURCE, false).first_difference(&read(SOURCE, true)),
            None
        );
        let naming = SOURCE.replace("fn main() {", "fn phantom() {}\nfn main() { phantom();");
        assert!(
            read(&naming, false)
                .first_difference(&read(&naming, true))
                .is_some(),
            "a source that names it reads it"
        );
    }

    /// A binding a `use` gains before another keeps what a source that
    /// names the other reads of it: each binding of a `use` is a
    /// declaration of its own, written from its own place, and the `use`
    /// its header (#2698).
    #[test]
    fn a_binding_a_use_gains_keeps_what_another_binding_reads() {
        let engine = Engine::new();
        let root = source::Id::from_index(0);
        let text = |list: &str| {
            format!(
                "use std::collections::{{{list}}};\n\
                 fn main() {{ let mut counts = HashMap::new(); counts.insert(1, 2); }}\n"
            )
        };
        let reached = |text: &str| {
            let reached = interface(&engine, text, &mut Remembered::new(), None).reached(root);
            reached.list().cloned().unwrap_or_default()
        };
        let before = reached(&text("HashMap"));
        let now = reached(&text("BTreeMap, HashMap"));
        assert!(
            before
                .iter()
                .any(|lookup| lookup.label.contains("import `HashMap`")),
            "{before:#?}"
        );
        let kept = before
            .iter()
            .filter(|lookup| !now.contains(lookup))
            .collect::<Vec<_>>();
        assert_eq!(kept, Vec::<&super::Lookup>::new(), "{before:#?}\n{now:#?}");
    }

    /// Each round that reveals outputs updates the base it kept to the one
    /// a base read anew of the program with those outputs is: it digests
    /// again the holdings of the members, a function's, an inherent impl's
    /// function's or what the program holds of no item, a crate trait's
    /// provided function no impl is found for, and reads again the walks
    /// that reach them, round after round (#2698).
    #[test]
    fn a_base_updated_for_a_revealed_output_is_the_one_read_anew() {
        use rawr_resolve::instantiation::Member;
        let mut engine = Engine::new();
        // `dep::Shown`, a crate's trait, which a program's `impl` output
        // names as rustc's opaque type.
        let mut facade = rawr_runtime::host::facade::Builder::new(
            "dep",
            rawr_runtime::host::facade::Abi::new(1).unwrap(),
        )
        .unwrap();
        facade.module("Shown").unwrap();
        // `dep::Paint`, a crate's trait whose provided function an impl for
        // a tuple takes, which no item holds.
        struct Painted;
        facade
            .implementable_trait::<Painted>(
                "Paint",
                &[],
                "pub trait Paint { fn painted(&self) -> impl ::dep::Shown { 1i64 } }",
            )
            .unwrap();
        engine
            .register_host_facade(facade.finish().unwrap())
            .unwrap();
        let text = "struct State { title: String }\n\
            struct Panel;\n\
            impl Panel { fn drawn(&self) -> impl dep::Shown { 3i64 } }\n\
            fn shown() -> impl dep::Shown { 1i64 }\n\
            fn other() -> impl dep::Shown { 2i64 }\n\
            impl dep::Paint for (i64, i64) {}\n\
            fn main() { let state = State { title: String::new() }; \
            let _ = (state.title, shown(), other(), Panel.drawn(), (1i64, 2i64).painted()); }\n";
        let mut program = program(&engine, text);
        let models = |program: &Program| {
            let runtime =
                rawr_resolve::model::new(rawr_runtime::program::GenerationId::issue(), program);
            Models::new(
                program,
                &Default::default(),
                runtime,
                engine.host_registry().share(),
                &engine,
            )
        };
        let mut remembered = Remembered::new();
        let mut kept = models(&program);
        let native = Native::new(&program, &kept.host);
        let mut base = super::Base::new(
            &engine,
            &program,
            &kept,
            &mut remembered,
            None,
            &native,
            None,
        )
        .unwrap();
        let function = |name: &str| {
            let index = program
                .items()
                .iter()
                .position(|shell| shell.key.as_ref().is_some_and(|key| key.name() == name))
                .unwrap();
            Member::Function(index)
        };
        let method = |name: &str| {
            program
                .methods()
                .iter()
                .chain(program.builtin_methods())
                .find(|definition| definition.name() == name)
                .unwrap()
                .id()
        };
        let (drawn, painted) = (method("drawn"), method("painted"));
        // One method is its inherent impl's function's, a declaration of
        // its own, and the other held by no item.
        let holders = &base.digested.holders;
        assert!(matches!(
            holders.methods.get(&drawn),
            Some(super::Holder::Declaration(at)) if *at >= base.digested.layout.items.len()
        ));
        assert!(matches!(
            holders.methods.get(&painted),
            Some(super::Holder::Unheld(_))
        ));
        let hidden = rawr_runtime::resolved::Type::Path(rawr_runtime::resolved::Path {
            name: "i64".into(),
            target: rawr_runtime::resolved::Target::Builtin,
            arguments: Box::new([]),
            span: rawr_runtime::Span::default(),
        });
        let rounds = [
            vec![function("shown")],
            vec![Member::Method(drawn), function("other")],
            vec![Member::Method(painted)],
        ];
        for revealed in rounds {
            for member in &revealed {
                program.reveal_output(*member, hidden.clone());
            }
            kept.reveal(&engine, &program, &kept.instances.clone(), &revealed);
            // Each walk's lists made before the round, which it keeps
            // where they read as they did (`Lists::carried`).
            let sources = (0..program.source().texts().count()).map(source::Id::from_index);
            let made = base.finish(&program, &kept.instances).unwrap();
            for source in sources.clone() {
                let _ = (
                    made.reached(source),
                    made.revealed_reached_at(super::Site::Source(source)),
                );
            }
            let updated = base
                .revealed(
                    (&engine, None),
                    (&program, &kept.instances),
                    &mut remembered,
                    &revealed,
                )
                .expect("only outputs changed");
            let fresh = models(&program);
            let anew = super::Base::new(
                &engine,
                &program,
                &fresh,
                &mut Remembered::new(),
                None,
                &Native::new(&program, &fresh.host),
                None,
            )
            .unwrap();
            let finished = |base: &super::Base, models: &Models| {
                base.finish(&program, &models.instances).unwrap()
            };
            assert_ne!(
                finished(&base, &kept),
                finished(&anew, &fresh),
                "the outputs are read"
            );
            assert_eq!(finished(&updated, &kept), finished(&anew, &fresh));
            let (carried, read) = (finished(&updated, &kept), finished(&anew, &fresh));
            for source in sources {
                assert_eq!(carried.reached(source), read.reached(source));
                assert_eq!(
                    carried.revealed_reached_at(super::Site::Source(source)),
                    read.revealed_reached_at(super::Site::Source(source))
                );
            }
            assert_eq!(updated.digested.digests, anew.digested.digests);
            assert_eq!(updated.digested.residual, anew.digested.residual);
            base = updated;
        }
    }

    /// What the root's lowering reads of `text`'s program, what an earlier
    /// interface made reused from `remembered` where it is as it was.
    fn read(engine: &Engine, text: &str, remembered: &mut Remembered) -> [u8; 32] {
        interface(engine, text, remembered, None)
            .of(source::Id::from_index(0))
            .key(b"")
    }

    /// A runner's files in a directory of their own, for the test `name`.
    fn disk(name: &str) -> (std::path::PathBuf, Disk) {
        let directory =
            std::env::temp_dir().join(format!("rawr-interface-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        (directory.clone(), Disk::new(directory, "a build"))
    }

    /// An item's digest an interface reuses is the one it would write
    /// again, and one whose item changed is written again (#1878).
    #[test]
    fn an_interface_reuses_only_the_digests_of_items_as_they_were() {
        let engine = Engine::new();
        let mut remembered = Remembered::new();
        let first = read(&engine, SOURCE, &mut remembered);
        assert_eq!(read(&engine, SOURCE, &mut remembered), first);
        let changed = SOURCE.replace("title: String }", "title: String, visits: u32 }");
        let changed = changed.replace("String::new() }", "String::new(), visits: 0 }");
        let after = read(&engine, &changed, &mut remembered);
        assert_ne!(after, first);
        assert_eq!(after, read(&engine, &changed, &mut Remembered::new()));
        assert_eq!(read(&engine, SOURCE, &mut remembered), first);
    }

    /// Each outline a runner's interface lexed is on disk at its key, and
    /// the outline a respawned runner reads there is the one it would lex
    /// (#1898).
    #[test]
    fn a_runner_reads_each_outline_an_earlier_runner_kept_as_it_lexes_it() {
        let engine = Engine::new();
        let (directory, mut disk) = disk("outlines");
        interface(&engine, SOURCE, &mut Remembered::new(), Some(&mut disk));
        disk.settle();
        let program = program(&engine, SOURCE);
        let lexed = outlines(&engine, &program, &mut Outlined::new(), None);
        let kept = |identity: &str, of: Text, outline: &Outline, disk: &mut Disk| {
            let entry = disk::Entry {
                identity,
                kind: disk::Kind::Text(of),
                key: &outline.key,
            };
            disk.read::<Outline>(&engine, entry)
        };
        for (index, outline) in lexed.sources.iter().enumerate() {
            let identity = program.source().identity_at(source::Id::from_index(index));
            assert_eq!(
                kept(identity, Text::Source, outline, &mut disk).as_ref(),
                Some(outline),
                "the runner kept the outline it lexed of the source"
            );
        }
        for (script, outline) in program.scripts().iter().zip(&lexed.scripts) {
            let identity = program.source().identity_at(script.source());
            assert_eq!(
                kept(identity, Text::Script, outline, &mut disk).as_ref(),
                Some(outline),
                "the runner kept the outline it lexed of the script"
            );
        }
        let reread = outlines(&engine, &program, &mut Outlined::new(), Some(&mut disk));
        assert_eq!(reread.sources, lexed.sources);
        assert_eq!(reread.scripts, lexed.scripts);
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// The walks a runner's compile made are on disk once it succeeds, and
    /// the interface a respawned runner writes from them is the one it
    /// would walk: of the same program, and of a changed one, whose walks
    /// it makes again (#1899).
    #[test]
    fn a_respawned_runner_writes_from_kept_walks_the_interface_it_walks() {
        let engine = Engine::new();
        let (directory, mut disk) = disk("walks");
        let walked = interface(&engine, SOURCE, &mut Remembered::new(), None);
        let mut exiting = Remembered::new();
        exiting.begin();
        assert_eq!(
            interface(&engine, SOURCE, &mut exiting, Some(&mut disk)),
            walked
        );
        exiting.succeeded(&engine, Some(&mut disk));
        assert_eq!(
            exiting.walks.stored(&engine, &mut disk).as_ref(),
            Some(exiting.walks.kept()),
            "the exiting runner kept the walks its compile made"
        );
        let mut respawned = Remembered::new();
        respawned.begin();
        assert_eq!(
            interface(&engine, SOURCE, &mut respawned, Some(&mut disk)),
            walked
        );
        let changed = SOURCE.replace("title: String }", "title: String, visits: u32 }");
        let changed = changed.replace("String::new() }", "String::new(), visits: 0 }");
        assert_eq!(
            interface(&engine, &changed, &mut Remembered::new(), Some(&mut disk)),
            interface(&engine, &changed, &mut Remembered::new(), None)
        );
        disk.settle();
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// The digest of each item a runner's compile read is on disk once it
    /// succeeds, at what it was written from, and each digest a respawned
    /// runner reads there is the one it would write: of the same program,
    /// and of a changed one, whose changed items it digests again (#1755).
    #[test]
    fn a_respawned_runner_reads_each_items_digest_an_earlier_runner_kept_as_it_writes_it() {
        let engine = Engine::new();
        let (directory, mut disk) = disk("digests");
        let mut fresh = Remembered::new();
        let written = interface(&engine, SOURCE, &mut fresh, None);
        let mut exiting = Remembered::new();
        exiting.begin();
        interface(&engine, SOURCE, &mut exiting, Some(&mut disk));
        exiting.succeeded(&engine, Some(&mut disk));
        assert_eq!(
            exiting.digests.stored(&engine, &mut disk).as_ref(),
            Some(fresh.digests.kept()),
            "the exiting runner kept the digests its compile wrote"
        );
        let changed = SOURCE.replace("title: String }", "title: String, visits: u32 }");
        let changed = changed.replace("String::new() }", "String::new(), visits: 0 }");
        for text in [SOURCE, &changed] {
            let mut fresh = Remembered::new();
            let written = interface(&engine, text, &mut fresh, None);
            let mut respawned = Remembered::new();
            respawned.begin();
            assert_eq!(
                interface(&engine, text, &mut respawned, Some(&mut disk)),
                written
            );
            assert_eq!(
                respawned.digests.kept(),
                fresh.digests.kept(),
                "each digest the respawned runner read is the one it would write"
            );
        }
        assert_eq!(
            interface(&engine, SOURCE, &mut Remembered::new(), Some(&mut disk)),
            written
        );
        disk.settle();
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// A kept demand read looked up its templates' instances by name, so it
    /// stays valid when a template it calls gains an instance at other
    /// types, as `Element::from` does at a save's new widget, and misses
    /// when an instance it looked up changes or one it found missing
    /// appears (D1166.3, #2698).
    #[test]
    fn a_kept_demand_read_holds_while_the_instances_it_looked_up_do() {
        let template = rawr_runtime::item::Key::new(
            "app".into(),
            Box::default(),
            "from".into(),
            rawr_runtime::item::Kind::Function,
        );
        let names = |name: &str| Box::<[ImmutableString]>::from([ImmutableString::from(name)]);
        let instances = |each: &[(&str, u8)]| {
            let each = each
                .iter()
                .map(|(name, digest)| (names(name), [*digest; 32]))
                .collect();
            Instances::digested(BTreeMap::from([(template.clone(), each)]))
        };
        let bound = BTreeSet::from([
            (template.clone(), names("Text")),
            (template.clone(), names("Row")),
        ]);
        let read = instances(&[("Text", 1)]);
        let looked = read.looked(&bound);
        let gained = instances(&[("Text", 1), ("Column", 2)]);
        assert_ne!(gained.of(&template), read.of(&template));
        assert!(
            gained.holds(&looked),
            "an instance it didn't look up keeps it"
        );
        let changed = instances(&[("Text", 3), ("Column", 2)]);
        assert!(!changed.holds(&looked), "a change to one it found misses");
        let appeared = instances(&[("Text", 1), ("Row", 2)]);
        assert!(!appeared.holds(&looked), "one it found missing misses");
    }

    /// A lowering reads a template's instances as those its calls bind,
    /// not the template's whole list, so a crate-source lowering that
    /// reaches `Element::from` stays kept when a save adds an instance of
    /// it at a widget the lowering doesn't bind, and misses when an
    /// instance it binds changes (D1167.2, #2698).
    #[test]
    fn a_lowering_stays_kept_while_the_instances_it_binds_do() {
        let template = rawr_runtime::item::Key::new(
            "app".into(),
            Box::default(),
            "from".into(),
            rawr_runtime::item::Kind::Function,
        );
        let names = |name: &str| Box::<[ImmutableString]>::from([ImmutableString::from(name)]);
        let instance = |name: &str| (names(name), template.renamed(format!("from#{name}").into()));
        let declared = |each: &[crate::instances::Instance]| {
            let mut written = Written(Sha256::new());
            let instances = crate::instances::Instances::default();
            let held = [Held::Template(&template, each)];
            write_held(&held, &instances, &mut written).unwrap();
            <[u8; 32]>::from(written.0.finalize())
        };
        let text = [instance("Text")];
        let gained = [instance("Text"), instance("Row")];
        assert_eq!(
            declared(&gained),
            declared(&text),
            "an instance it doesn't bind keeps what it reaches"
        );
        let instances = |each: &[(&str, u8)]| {
            let each = each
                .iter()
                .map(|(name, digest)| (names(name), [*digest; 32]))
                .collect();
            Instances::digested(BTreeMap::from([(template.clone(), each)]))
        };
        let bound = BTreeSet::from([(template.clone(), names("Text"))]);
        let looked = instances(&[("Text", 1)]).looked(&bound);
        assert!(
            instances(&[("Text", 1), ("Row", 2)]).holds(&looked),
            "an instance it doesn't bind keeps it"
        );
        assert!(
            !instances(&[("Text", 3), ("Row", 2)]).holds(&looked),
            "a change to an instance it binds misses"
        );
    }

    /// A lowering and reveal read an impl's instances through its
    /// functions' instances, which each checks against those its calls
    /// look up, so an instance a save adds to an impl, as `impl From<Row>
    /// for Element` gains one at a new row, keeps what each body that
    /// names the impl's types reads and lowers to (D1166.3, D1167.2,
    /// #2698).
    #[test]
    fn an_impl_s_new_instance_keeps_what_a_body_reads_of_it() {
        let written = |impls: &[crate::instances::ImplInstance]| {
            let mut written = Written(Sha256::new());
            let instances = crate::instances::Instances::default();
            write_held(&[Held::Impl(impls)], &instances, &mut written).unwrap();
            <[u8; 32]>::from(written.0.finalize())
        };
        let instance = crate::instances::ImplInstance {
            names: Box::from([ImmutableString::from("Message")]),
            types: Box::default(),
            arguments: Box::default(),
        };
        assert_eq!(written(&[instance]), written(&[]));
    }

    /// A walk that grows merges what it adds into what it had, as sorting
    /// the two together with each once would (`Declarations::grown`): each
    /// added entry lands in order, and one it had already is kept once.
    #[test]
    fn a_grown_walks_entries_are_merged_in_order_each_once() {
        let sorted = [2, 5, 9, 14];
        for more in [
            vec![],
            vec![1],
            vec![20, 7, 3],
            vec![9, 9, 2, 15, 0],
            vec![14, 5],
        ] {
            let mut expected = sorted.to_vec();
            expected.extend(&more);
            expected.sort_unstable();
            expected.dedup();
            let mut more = more;
            more.sort_unstable();
            more.dedup();
            assert_eq!(super::merged(&sorted, &more), expected, "{more:?}");
        }
        assert_eq!(super::merged(&[], &[1, 4]), vec![1, 4]);
    }
}
