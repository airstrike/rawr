//! A reveal that reads again only the bodies a save edited (#2698).
//!
//! A reveal is the same function of its program, its registry, what it is
//! for and the instances its runner carries, step by step: each round
//! reads the bodies in one order, and what each reading finds decides the
//! next round. A successful reveal keeps what it asked for in order
//! (`Transcript`). The next reveal of a program that differs only inside
//! function and method bodies, with no item, `use` or macro declared there
//! and every position where it was, replays it: each reading of a body
//! whose text is as it was finds what it found then, and each reading of
//! an edited body is read again and compared, with its calls and their
//! types, its native uses, callbacks and impl uses, and the opaque output
//! it reveals. While each holds, the rounds see what they saw, so no
//! other body's reading is read or checked again (D1152.2). The first
//! fact that differs ends the replay: the reveal goes on as a full one,
//! whose kept readings each hold by their own reads (D1167.2), so only the
//! readers of what changed read again.

use std::collections::BTreeMap;
use std::sync::Arc;

use super::{Found, Hashed, Lowerings, Outside, Own, Read, Reading};
use crate::instances::BodySourced;
use crate::interface::framed;
use crate::models::Models;
use rawr_resolve::Program;
use rawr_runtime::program::source;
use rawr_runtime::types::position::{self, Edited};
use rawr_runtime::{host, resolved, Position, Span};
use sha2::{Digest as _, Sha256};

/// How a compile's reveal found what it found (#2698).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Revealing {
    /// It replayed the last reveal: each body it read again found what
    /// it found then, and no other was read.
    Replayed,
    /// It read its bodies as a full reveal does, from the first fact or
    /// input that differed from the last reveal's.
    Read {
        /// What differed first.
        first: &'static str,
    },
}

/// What a successful reveal asked for, in order, and what it read it of.
pub(super) struct Transcript {
    before: Before,
    steps: Vec<Arc<Step>>,
}

/// What a reveal is for, which its rounds read beside its program.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct How {
    /// What it reveals for (`imported::Purpose`), by number.
    pub(crate) purpose: u8,
    /// Whether a verdict decides its crate uses, and whether it appends
    /// pieces (`Sourcing::appends`).
    pub(crate) sourcing: Option<bool>,
}

/// What a reveal's rounds read beside its readings: the program, but for
/// its bodies' texts, which each reading reads of its own, the registry,
/// and what its runner lends it.
pub(super) struct Before {
    registry: rawr_runtime::Shared<host::Registry>,
    how: How,
    carrier: Option<[u8; 32]>,
    carried: usize,
    /// The digest of what the program holds beside its sources' texts.
    configuration: [u8; 32],
    /// How many items, types, methods, builtin types' methods and checked
    /// defaults the program has.
    counts: [usize; 5],
    sources: Box<[Text]>,
}

/// One source of a program as a reveal read it (`Before`).
struct Text {
    identity: Box<str>,
    text: Box<str>,
    /// Where its function and method bodies are.
    bodies: Box<[Span]>,
}

/// One thing a reveal asked, with what it found.
pub(super) struct Step {
    asked: Asked,
    /// The digest of the asked body's own text, or of what a stage
    /// revealed.
    told: [u8; 32],
    found: Option<(Found, Outside)>,
}

/// What a reading or a stage asked, but for its body's text.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct Asked {
    /// The reading's purpose (`kept::Purpose`), or `OUTPUTS`.
    purpose: u8,
    item: Option<rawr_runtime::item::Key>,
    source: Option<source::Id>,
    /// A demand read's node: its fixed types and its other reads.
    node: [u8; 32],
    sourced: BodySourced,
}

/// A step that reveals opaque outputs (`Replay::outputs`).
const OUTPUTS: u8 = u8::MAX;

/// What one reveal does with the last one's transcript, and its own.
pub(super) struct Replay {
    earlier: Option<Transcript>,
    before: Option<Before>,
    /// Each step so far, in the order the reveal asked them: `None` for
    /// one whose body is still being read ([`Self::reserve`]).
    steps: Vec<Option<Arc<Step>>>,
    /// Whether each step so far could be kept.
    recording: bool,
    /// While it replays, the place of the next of `earlier`'s steps.
    at: Option<usize>,
    /// What differed first, once something did.
    first: Option<&'static str>,
    /// Whether it began by replaying.
    began: bool,
    /// Each line of each source the save made longer or shorter within a
    /// body, which a reading of the body read again finds moved.
    edits: BTreeMap<source::Id, Vec<Edited>>,
}

/// The place of a step whose body is still being read
/// (`Replay::reserve`).
#[derive(Clone, Copy)]
pub(super) struct Slot(usize);

/// What a step of a replay finds (`Replay::step`).
pub(super) enum Replayed {
    /// The last reveal asked the same of the same body text, and found
    /// this.
    Same(Arc<Step>),
    /// It asked the same of a body the save edited.
    Edited(Arc<Step>),
}

impl Replay {
    /// A reveal's replay of `earlier`, the last successful reveal's
    /// transcript, once it starts (`start`).
    pub(super) const fn new(earlier: Option<Transcript>) -> Self {
        Self {
            earlier,
            before: None,
            steps: Vec::new(),
            recording: false,
            at: None,
            first: None,
            began: false,
            edits: BTreeMap::new(),
        }
    }

    /// Start with `program` as it is before its first round, which
    /// `models` model: replay the last reveal when nothing it read but
    /// its bodies' texts differs, and keep each step either way.
    pub(super) fn start(
        &mut self,
        (program, models): (&Program, &Models),
        how: How,
        lowerings: &Lowerings,
    ) {
        let before = Before::of(program, models, how, lowerings);
        let earlier = self.earlier.as_ref().map(|earlier| &earlier.before);
        match earlier.map_or(Err("nothing kept of an earlier reveal"), |earlier| {
            earlier.replays(&before, program)
        }) {
            Ok(edits) => {
                self.at = Some(0);
                self.began = true;
                self.edits = edits;
            }
            Err(first) => self.first = Some(first),
        }
        self.before = Some(before);
        self.recording = true;
    }

    /// Whether it began by replaying the last reveal, whose readings it
    /// then read none of from the kept ones.
    pub(super) const fn began(&self) -> bool {
        self.began
    }

    /// Whether it replays the last reveal still.
    pub(super) const fn replaying(&self) -> bool {
        self.at.is_some()
    }

    /// Stop replaying: `first` differed. The reveal goes on as a full one.
    pub(super) fn leave(&mut self, first: &'static str) {
        if self.at.take().is_some() {
            self.first.get_or_insert(first);
        }
    }

    /// What the reading `body`, whose own text is `own`, asks with
    /// `sourced`, and its body's digest.
    pub(super) fn asking(
        body: Reading<'_>,
        own: Option<&Own<'_>>,
        sourced: &BodySourced,
    ) -> (Asked, [u8; 32]) {
        let (purpose, node) = match body.purpose {
            super::Purpose::Calls => (0, [0; 32]),
            super::Purpose::Erased => (1, [0; 32]),
            super::Purpose::Selection => (2, [0; 32]),
            super::Purpose::Demand(node) => {
                let mut digest = Sha256::new();
                digest.update(node.types());
                digest.update(node.reads().key(b"rawr.reveal.replay.node/v1"));
                (3, digest.finalize().into())
            }
        };
        let mut digest = Sha256::new();
        // Its text where it is: what a reading holds of its places is
        // where they were.
        match body.body.zip(own) {
            Some((read, own)) => {
                framed(&mut digest, &format!("{:?}", read.span()));
                own.write(&mut digest);
            }
            None => framed(&mut digest, body.program.source().text_at(body.source)),
        }
        let asked = Asked {
            purpose,
            item: Some(body.key.clone()),
            source: Some(body.source),
            node,
            sourced: sourced.clone(),
        };
        (asked, digest.finalize().into())
    }

    /// A round adds the carried instance at `at`, by its place among the
    /// carried ones, which the program neither lists nor adds by the
    /// round's own uses. One the last reveal carried, it added there too.
    /// One carried since changes what the round adds: the replay ends
    /// there, before the round reads anything more.
    pub(super) fn carries(&mut self, at: usize) {
        let carried = self
            .earlier
            .as_ref()
            .map_or(0, |earlier| earlier.before.carried);
        if at >= carried {
            self.leave("a carried instance the last reveal didn't carry");
        }
    }

    /// The step of the last reveal that this one's next step, `asked` of a
    /// body whose text's digest is `told`, replays. `None` ends the
    /// replay: the last reveal asked otherwise.
    pub(super) fn step(&mut self, asked: &Asked, told: [u8; 32]) -> Option<Replayed> {
        let at = self.at?;
        let step = self
            .earlier
            .as_ref()
            .and_then(|earlier| earlier.steps.get(at))
            .filter(|step| step.asked == *asked)
            .cloned();
        let Some(step) = step else {
            self.leave("what a round asked");
            return None;
        };
        self.at = Some(at + 1);
        Some(if step.told == told {
            Replayed::Same(step)
        } else {
            Replayed::Edited(step)
        })
    }

    /// What the last reveal's reading of a body found, `was`, with what
    /// it read outside the program, where the body's text now is: the
    /// body in `source` on `lines`, which the save made longer or shorter
    /// within its lines, read against `engine` for a compile against
    /// `carrier`. `None` when no edit moved it, or when it holds a place
    /// outside the body, among the columns an edit wrote over, or that its
    /// code writes, which it can't tell where the edit put.
    pub(super) fn moved(
        &self,
        (was, outside): &(Found, Outside),
        (source, lines): (source::Id, Option<(u16, u16)>),
        (registry, carrier): (&host::Registry, Option<[u8; 32]>),
    ) -> Option<Found> {
        let (first, last) = lines?;
        let edits = self
            .edits
            .get(&source)?
            .iter()
            .filter(|edit| (first..=last).contains(&edit.line))
            .cloned()
            .collect::<Vec<_>>();
        if edits.is_empty() || outside.reads.iter().any(|read| matches!(read, Read::Place)) {
            return None;
        }
        let bytes = rawr_import_vocabulary::written::whole(|| rmp_serde::to_vec(was)).ok()?;
        let (moved, outside) = crate::disk::Disk::in_memory(registry, carrier, || {
            position::edited(first..=last, &edits, || {
                rmp_serde::from_slice::<Found>(&bytes).ok()
            })
        });
        moved.filter(|_| !outside)
    }

    /// Keep `step`, the last reveal's, as this one's too.
    pub(super) fn again(&mut self, step: Arc<Step>) {
        if self.recording {
            self.steps.push(Some(step));
        }
    }

    /// Keep what the reading `asked` of a body whose text's digest is
    /// `told` found, and read outside the program.
    pub(super) fn keep(
        &mut self,
        (asked, told): (Asked, [u8; 32]),
        found: &Found,
        outside: Outside,
    ) {
        let slot = self.reserve();
        self.fill(slot, (asked, told), found, outside);
    }

    /// The place among the steps of a body looked up now and read later.
    pub(super) fn reserve(&mut self) -> Slot {
        let slot = Slot(self.steps.len());
        if self.recording {
            self.steps.push(None);
        }
        slot
    }

    /// Keep, at `slot`, what the reading `asked` of a body whose text's
    /// digest is `told` found, and read outside the program.
    pub(super) fn fill(
        &mut self,
        Slot(at): Slot,
        (asked, told): (Asked, [u8; 32]),
        found: &Found,
        outside: Outside,
    ) {
        if self.recording {
            self.steps[at] = Some(Arc::new(Step {
                asked,
                told,
                found: Some((found.clone(), outside)),
            }));
        }
    }

    /// A step this reveal can't keep, as a reading that failed: the next
    /// reveal reads its bodies.
    pub(super) fn unkept(&mut self) {
        self.recording = false;
        self.steps.clear();
    }

    /// A stage revealed the opaque outputs whose digest is `told`: what
    /// the rounds after it read of the program, which the replay holds
    /// only while it is what the last reveal's stage revealed.
    pub(super) fn outputs(&mut self, told: [u8; 32]) {
        let asked = Asked {
            purpose: OUTPUTS,
            item: None,
            source: None,
            node: [0; 32],
            sourced: BodySourced::new(),
        };
        if let Some(Replayed::Edited(_)) = self.step(&asked, told) {
            self.leave("an opaque output");
        }
        if self.recording {
            self.steps.push(Some(Arc::new(Step {
                asked,
                told,
                found: None,
            })));
        }
    }

    /// The reveal succeeded: `lowerings` keep its transcript for the next
    /// one, and how it found what it found. Whether it read no pass: each
    /// reading it found was the last reveal's, or read again.
    pub(super) fn succeeded(&mut self, lowerings: &mut Lowerings) -> bool {
        // Readings no reveal started keep the last reveal's transcript.
        let Some(before) = self.before.take() else {
            if let Some(earlier) = self.earlier.take() {
                lowerings.transcript = Some(earlier);
            }
            return false;
        };
        let replaying = self.at.is_some();
        // It replayed the last reveal whole only once it took each of its
        // steps: a reveal whose rounds ended sooner found less than it.
        let first = match self.at {
            Some(at)
                if self
                    .earlier
                    .as_ref()
                    .is_some_and(|earlier| earlier.steps.len() == at) =>
            {
                None
            }
            Some(_) => Some("fewer steps than the last reveal took"),
            None => Some(self.first.unwrap_or("nothing kept of an earlier reveal")),
        };
        lowerings.revealing = Some(match first {
            Some(first) => Revealing::Read { first },
            None => Revealing::Replayed,
        });
        if rawr_resolve::miss::verbose() {
            match first {
                Some(first) => eprintln!("rawr: the reveal read its bodies again: by {first}"),
                None => eprintln!("rawr: the reveal replayed the last one's readings"),
            }
        }
        self.earlier = None;
        lowerings.transcript = self
            .recording
            .then(|| std::mem::take(&mut self.steps).into_iter().collect())
            .flatten()
            .map(|steps| Transcript { before, steps });
        replaying
    }

    /// The last reveal's transcript, which a reveal that failed leaves
    /// for the next.
    pub(super) const fn earlier(&mut self) -> &mut Option<Transcript> {
        &mut self.earlier
    }
}

impl Step {
    /// What the reading found, with what it read outside the program.
    pub(super) const fn found(&self) -> Option<&(Found, Outside)> {
        self.found.as_ref()
    }
}

/// Whether `found` and `other` say the same.
pub(super) fn same(found: &Found, other: &Found) -> bool {
    match (rmp_serde::to_vec(found), rmp_serde::to_vec(other)) {
        (Ok(found), Ok(other)) => found == other,
        _ => false,
    }
}

/// The words that declare an item, a `use` or a macro: an edit that
/// writes or removes one inside a body may change what other bodies read.
const DECLARING: [&str; 13] = [
    "fn",
    "struct",
    "enum",
    "union",
    "impl",
    "trait",
    "mod",
    "use",
    "macro_rules",
    "static",
    "const",
    "type",
    "extern",
];

impl Before {
    /// What `program`'s reveal for `how` reads beside its bodies' texts.
    fn of(program: &Program, models: &Models, how: How, lowerings: &Lowerings) -> Self {
        let spans = super::body_spans(program);
        let sources = (0..program.source().len())
            .map(source::Id::from_index)
            .map(|id| Text {
                identity: program.source().identity_at(id).into(),
                text: program.source().text_at(id).into(),
                bodies: spans
                    .get(&id)
                    .map(|spans| spans.clone().into_boxed_slice())
                    .unwrap_or_default(),
            })
            .collect();
        let mut written = crate::interface::Written(Sha256::new());
        // `Debug` into a digest can't fail to write. The recorded native
        // instances' types are hashed by their structure, after: `Debug`
        // writes out each crate type's whole shape (#2698).
        let _ = std::fmt::Write::write_fmt(
            &mut written,
            format_args!(
                "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|",
                program.package(),
                program.features(),
                program.editions(),
                program.workspace(),
                program.entry_crate(),
                program.mirrors(),
                program.native_root(),
                program.own(),
                program.crates(),
                program.native().is_some(),
                models.access,
                models.features,
            ),
        );
        #[cfg_attr(target_arch = "wasm32", allow(unused_mut))]
        let mut hashed = Hashed(written.0);
        // A wasm32 runner records no native instances (resolve's `record`).
        #[cfg(not(target_arch = "wasm32"))]
        std::hash::Hash::hash(program.natives(), &mut hashed);
        Self {
            registry: models.host.clone(),
            how,
            carrier: lowerings.carrier,
            carried: lowerings.carried.len(),
            configuration: hashed.0.finalize().into(),
            counts: [
                program.items().len(),
                program.types().len(),
                program.methods().len(),
                program.builtin_methods().len(),
                program.checked_defaults().len(),
            ],
            sources,
        }
    }

    /// Whether a reveal that reads `now` of `program` replays the one that
    /// read this: `Err` names the first input that differs otherwise than
    /// inside a body.
    /// With each line of each source an edit made longer or shorter.
    fn replays(
        &self,
        now: &Self,
        program: &Program,
    ) -> Result<BTreeMap<source::Id, Vec<Edited>>, &'static str> {
        if !rawr_runtime::Shared::ptr_eq(&self.registry, &now.registry) {
            return Err("the registry");
        }
        if self.how != now.how {
            return Err("what the reveal is for");
        }
        // A runner's carried instances only grow (`Lowerings::carry`): at
        // the same carrier, as many or more hold the ones this reveal ran
        // with as their first. A round that adds one carried since leaves
        // the replay there (`Replay::carries`).
        if self.carrier != now.carrier || self.carried > now.carried {
            return Err("the instances the runner carries");
        }
        if self.configuration != now.configuration {
            return Err("the program's configuration");
        }
        if self.counts != now.counts || self.sources.len() != now.sources.len() {
            return Err("the program's items");
        }
        let mut edits = BTreeMap::new();
        for (at, (then, now)) in self.sources.iter().zip(&now.sources).enumerate() {
            if then.identity != now.identity {
                return Err("the program's sources");
            }
            if then.text != now.text {
                let source = source::Id::from_index(at);
                let moved = now.edited_within(then, program, source)?;
                if !moved.is_empty() {
                    edits.insert(source, moved);
                }
            }
        }
        Ok(edits)
    }
}

impl Text {
    /// Whether this text differs from `then`'s only inside function and
    /// method bodies, with every position outside them where it was, and
    /// with no item, `use` or macro declared in an edited body, which
    /// other bodies' readings may read, nor an `IndexMut::index_mut` the
    /// models inline. With each line an edit made longer or shorter: one
    /// within a body that goes on past the line, so no position outside
    /// the body moves.
    fn edited_within(
        &self,
        then: &Self,
        program: &Program,
        source: source::Id,
    ) -> Result<Vec<Edited>, &'static str> {
        const OUTSIDE: &str = "a source's text outside its bodies";
        if self.bodies != then.bodies {
            return Err(OUTSIDE);
        }
        let lines = self.text.split('\n').collect::<Vec<_>>();
        let earlier = then.text.split('\n').collect::<Vec<_>>();
        if lines.len() != earlier.len() {
            return Err(OUTSIDE);
        }
        let mut edited = Vec::new();
        let mut moved = Vec::new();
        for (index, (line, was)) in lines.iter().zip(&earlier).enumerate() {
            if line == was {
                continue;
            }
            let (written, was) = (
                line.chars().collect::<Vec<_>>(),
                was.chars().collect::<Vec<_>>(),
            );
            let first = written.iter().zip(&was).take_while(|(a, b)| a == b).count();
            // What both lines end with, after what they begin with.
            let after = written
                .iter()
                .rev()
                .zip(was.iter().rev())
                .take_while(|(a, b)| a == b)
                .count()
                .min(written.len().min(was.len()) - first);
            let (last, last_was) = (written.len() - after, was.len() - after);
            if declares(&written, first, last) || declares(&was, first, last_was) {
                return Err("a declaration in an edited body");
            }
            let line = u16::try_from(index + 1).map_err(|_| OUTSIDE)?;
            let column = |column: usize| u16::try_from(column + 1).map_err(|_| OUTSIDE);
            let (start, end) = (
                Position::new(line, column(first)?),
                Position::new(line, column(last)?),
            );
            let body = self
                .bodies
                .iter()
                .find(|body| body.start() < start && end < body.end())
                .ok_or(OUTSIDE)?;
            if written.len() != was.len() {
                // A body that ends on the line would end elsewhere, and
                // so would what follows it there.
                if body.end().line() <= Some(usize::from(line)) {
                    return Err(OUTSIDE);
                }
                let by = i32::try_from(written.len()).map_err(|_| OUTSIDE)?
                    - i32::try_from(was.len()).map_err(|_| OUTSIDE)?;
                moved.push(Edited {
                    line,
                    columns: column(first)?..column(last_was)?,
                    by,
                });
            }
            edited.push(*body);
        }
        // An item, a `use` or a macro a block of an edited body declares
        // is one other bodies may read, as a model inlines `index_mut`.
        let within = |span: Span| {
            edited
                .iter()
                .any(|body| body.start() <= span.start() && span.end() <= body.end())
        };
        if program
            .items()
            .iter()
            .filter(|shell| shell.source == source)
            .filter_map(rawr_resolve::item::Shell::scope)
            .any(within)
        {
            return Err("an item an edited body declares");
        }
        if program.methods().iter().any(|definition| {
            definition.source() == source
                && definition.name() == "index_mut"
                && within(definition.body())
        }) {
            return Err("an edited `index_mut`");
        }
        Ok(moved)
    }
}

/// Whether the characters `line[first..last]`, widened to whole words,
/// write a word that declares (`DECLARING`).
fn declares(line: &[char], first: usize, last: usize) -> bool {
    let word = |c: &char| c.is_alphanumeric() || *c == '_';
    let start = line[..first].iter().rev().take_while(|c| word(c)).count();
    let end = line[last.min(line.len())..]
        .iter()
        .take_while(|c| word(c))
        .count();
    let text = line[first - start..last.min(line.len()) + end]
        .iter()
        .collect::<String>();
    text.split(|c: char| !(c.is_alphanumeric() || c == '_'))
        .any(|word| DECLARING.contains(&word))
}

/// A digest of the opaque outputs one stage revealed, each member with
/// its hidden type, and of the members that wait, by their structure: a
/// crate's type by its path and identity, and a facade's proof by its
/// content's digest, rather than by `Debug`, which writes out each crate
/// type's whole shape (#2698).
pub(super) fn outputs(
    revealed: &[(rawr_resolve::instantiation::Member, resolved::Type)],
    waiting: &[rawr_resolve::instantiation::Member],
) -> [u8; 32] {
    use std::hash::Hash as _;
    let mut hashed = Hashed(Sha256::new());
    revealed.hash(&mut hashed);
    waiting.hash(&mut hashed);
    hashed.0.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::{Before, How, Replay, Revealing, Transcript};
    use crate::kept::Lowerings;
    use rawr_runtime::host;

    /// What a reveal that carried `carried` instances read beside its
    /// bodies, of a program with none.
    fn before(registry: &rawr_runtime::Shared<host::Registry>, carried: usize) -> Before {
        Before {
            registry: registry.clone(),
            how: How {
                purpose: 0,
                sourcing: None,
            },
            carrier: None,
            carried,
            configuration: [0; 32],
            counts: [0; 5],
            sources: Box::new([]),
        }
    }

    /// A replay begun of a transcript of two stages that revealed `1`s
    /// and `2`s, whose reveal carried `carried` instances.
    fn replaying(carried: usize) -> Replay {
        let registry = rawr_runtime::Shared::new(host::Registry::default());
        let mut earlier = Replay::new(None);
        earlier.before = Some(before(&registry, carried));
        earlier.recording = true;
        earlier.outputs([1; 32]);
        earlier.outputs([2; 32]);
        let steps = std::mem::take(&mut earlier.steps)
            .into_iter()
            .flatten()
            .collect();
        let mut replay = Replay::new(Some(Transcript {
            before: before(&registry, carried),
            steps,
        }));
        replay.before = Some(before(&registry, carried));
        replay.recording = true;
        replay.at = Some(0);
        replay.began = true;
        replay
    }

    /// A replay that took each of the last reveal's steps replayed it.
    #[test]
    fn a_transcript_taken_whole_replays() {
        let mut replay = replaying(0);
        replay.outputs([1; 32]);
        replay.outputs([2; 32]);
        let mut lowerings = Lowerings::new();
        assert!(replay.succeeded(&mut lowerings));
        assert_eq!(lowerings.revealing(), Some(&Revealing::Replayed));
    }

    /// A reveal whose rounds ended before the last reveal's last step
    /// found less than it did: it never says it replayed it.
    #[test]
    fn a_transcript_taken_in_part_never_reports_a_replay() {
        let mut replay = replaying(0);
        replay.outputs([1; 32]);
        let mut lowerings = Lowerings::new();
        replay.succeeded(&mut lowerings);
        assert_eq!(
            lowerings.revealing(),
            Some(&Revealing::Read {
                first: "fewer steps than the last reveal took"
            })
        );
    }

    /// A round that adds a carried instance the last reveal carried too
    /// keeps replaying; one carried since ends the replay.
    #[test]
    fn a_carried_instance_added_since_ends_the_replay() {
        let mut replay = replaying(2);
        replay.carries(1);
        assert!(replay.replaying());
        replay.carries(2);
        assert!(!replay.replaying());
        assert_eq!(
            replay.first,
            Some("a carried instance the last reveal didn't carry")
        );
    }

    /// The builtin type `name`, as a body's opaque output reveals it.
    fn builtin(name: &str) -> rawr_runtime::resolved::Type {
        rawr_runtime::resolved::Type::Path(rawr_runtime::resolved::Path {
            name: name.into(),
            target: rawr_runtime::resolved::Target::Builtin,
            arguments: Box::default(),
            span: rawr_runtime::Span::NONE,
        })
    }

    /// A stage's outputs digest the same when they are equal, and
    /// otherwise when a hidden type or a waiting member differs.
    #[test]
    fn the_outputs_digest_changes_exactly_with_the_outputs() {
        use rawr_resolve::instantiation::Member;
        let outputs = |ty: &str, waiting: &[Member]| {
            super::outputs(&[(Member::Function(3), builtin(ty))], waiting)
        };
        let waiting = [Member::Function(4)];
        assert_eq!(outputs("i64", &waiting), outputs("i64", &waiting));
        assert_ne!(outputs("i64", &waiting), outputs("u32", &waiting));
        assert_ne!(outputs("i64", &waiting), outputs("i64", &[]));
    }
}
