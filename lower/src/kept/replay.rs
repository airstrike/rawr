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

use std::sync::Arc;

use super::{name, write_body, Asking, Found, Lowerings, Outside, Reading, Recording};
use crate::instances::BodySourced;
use crate::interface::framed;
use crate::models::Models;
use rawr_resolve::Program;
use rawr_runtime::program::source;
use rawr_runtime::{host, Position, Span};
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
    steps: Vec<Arc<Step>>,
    /// Whether each step so far could be kept.
    recording: bool,
    /// While it replays, the place of the next of `earlier`'s steps.
    at: Option<usize>,
    /// What differed first, once something did.
    first: Option<&'static str>,
    /// Whether it began by replaying.
    began: bool,
}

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
            Ok(()) => {
                self.at = Some(0);
                self.began = true;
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

    /// What the reading `body` with `sourced` asks, and its body's digest.
    pub(super) fn asking(body: Reading<'_>, sourced: &BodySourced) -> (Asked, [u8; 32]) {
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
        match body.body {
            Some(read) => {
                framed(&mut digest, &format!("{:?}", read.span()));
                write_body(&mut digest, body.program, read);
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

    /// Keep `step`, the last reveal's, as this one's too.
    pub(super) fn again(&mut self, step: Arc<Step>) {
        if self.recording {
            self.steps.push(step);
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
        if self.recording {
            self.steps.push(Arc::new(Step {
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
            self.steps.push(Arc::new(Step {
                asked,
                told,
                found: None,
            }));
        }
    }

    /// The reveal succeeded: `lowerings` keep its transcript for the next
    /// one, and how it found what it found. Whether it replayed the last
    /// reveal whole.
    pub(super) fn succeeded(&mut self, lowerings: &mut Lowerings) -> bool {
        // Readings no reveal started keep the last reveal's transcript.
        let Some(before) = self.before.take() else {
            if let Some(earlier) = self.earlier.take() {
                lowerings.transcript = Some(earlier);
            }
            return false;
        };
        let replayed = self.at.is_some();
        lowerings.revealing = Some(match self.first {
            Some(first) if !replayed => Revealing::Read { first },
            _ => Revealing::Replayed,
        });
        if rawr_resolve::miss::verbose() {
            match self.first.filter(|_| !replayed) {
                Some(first) => eprintln!("rawr: the reveal read its bodies again: by {first}"),
                None => eprintln!("rawr: the reveal replayed the last one's readings"),
            }
        }
        self.earlier = None;
        lowerings.transcript = self.recording.then(|| Transcript {
            before,
            steps: std::mem::take(&mut self.steps),
        });
        replayed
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
        // `Debug` into a digest can't fail to write.
        let _ = std::fmt::Write::write_fmt(
            &mut written,
            format_args!(
                "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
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
                program.natives(),
                models.access,
                models.features,
            ),
        );
        Self {
            registry: models.host.clone(),
            how,
            carrier: lowerings.carrier,
            carried: lowerings.carried.len(),
            configuration: written.0.finalize().into(),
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
    fn replays(&self, now: &Self, program: &Program) -> Result<(), &'static str> {
        if !rawr_runtime::Shared::ptr_eq(&self.registry, &now.registry) {
            return Err("the registry");
        }
        if self.how != now.how {
            return Err("what the reveal is for");
        }
        if (self.carrier, self.carried) != (now.carrier, now.carried) {
            return Err("the instances the runner carries");
        }
        if self.configuration != now.configuration {
            return Err("the program's configuration");
        }
        if self.counts != now.counts || self.sources.len() != now.sources.len() {
            return Err("the program's items");
        }
        for (at, (then, now)) in self.sources.iter().zip(&now.sources).enumerate() {
            if then.identity != now.identity {
                return Err("the program's sources");
            }
            if then.text != now.text {
                now.edited_within(then, program, source::Id::from_index(at))?;
            }
        }
        Ok(())
    }
}

impl Text {
    /// Whether this text differs from `then`'s only inside function and
    /// method bodies, with every position where it was, and with no item,
    /// `use` or macro declared in an edited body, which other bodies'
    /// readings may read, nor an `IndexMut::index_mut` the models inline.
    fn edited_within(
        &self,
        then: &Self,
        program: &Program,
        source: source::Id,
    ) -> Result<(), &'static str> {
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
        for (index, (line, was)) in lines.iter().zip(&earlier).enumerate() {
            if line == was {
                continue;
            }
            let (written, was) = (
                line.chars().collect::<Vec<_>>(),
                was.chars().collect::<Vec<_>>(),
            );
            if written.len() != was.len() {
                return Err(OUTSIDE);
            }
            let first = written.iter().zip(&was).take_while(|(a, b)| a == b).count();
            let last = written.len()
                - written
                    .iter()
                    .rev()
                    .zip(was.iter().rev())
                    .take_while(|(a, b)| a == b)
                    .count();
            if declares(&written, first, last) || declares(&was, first, last) {
                return Err("a declaration in an edited body");
            }
            let line = u16::try_from(index + 1).map_err(|_| OUTSIDE)?;
            let at = |column: usize| {
                u16::try_from(column + 1)
                    .map(|column| Position::new(line, column))
                    .map_err(|_| OUTSIDE)
            };
            let (start, end) = (at(first)?, at(last)?);
            let body = self
                .bodies
                .iter()
                .find(|body| body.start() < start && end < body.end())
                .ok_or(OUTSIDE)?;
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
        Ok(())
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

/// A digest of the opaque outputs one stage revealed, and the members
/// that wait, each written out.
pub(super) fn outputs(revealed: &dyn std::fmt::Debug, waiting: &dyn std::fmt::Debug) -> [u8; 32] {
    let mut written = crate::interface::Written(Sha256::new());
    // `Debug` into a digest can't fail to write.
    let _ = std::fmt::Write::write_fmt(&mut written, format_args!("{revealed:?}|{waiting:?}"));
    written.0.finalize().into()
}

/// Read `read` again, as a reading no reveal kept is read, charging
/// `allocation`: what it found, with what it read outside the program.
pub(super) fn read_again(
    lowerings: &mut Lowerings,
    allocation: &mut dyn host::ImportAllocation,
    read: impl FnOnce(
        &mut dyn host::ImportAllocation,
        &mut Vec<super::Read>,
    ) -> Result<Found, rawr_import_vocabulary::Error>,
) -> Result<(Found, Outside), rawr_import_vocabulary::Error> {
    let mut recording = Recording {
        inner: allocation,
        charges: Vec::new(),
    };
    let mut reads = Vec::new();
    let asking = Asking::begin();
    let found = read(&mut recording, &mut reads);
    reads.extend(asking.end());
    name(&reads, &mut lowerings.named);
    Ok((found?, Outside::new(recording.charges, reads)))
}
