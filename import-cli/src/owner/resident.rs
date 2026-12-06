//! The short Rawr edit path, before Cargo, extraction or symbolic compilation.

use std::path::PathBuf;
use std::sync::Arc;

use rawr_cli::color;
use rawr_import::{process::resident, supervisor::snapshot::attempt::Scope};
use rawr_package::reload::source;

mod reread;

pub use reread::Base;
#[cfg(test)]
mod tests;

/// The exact `Cargo.toml` the admitted native owner consumed, and what
/// native code sees of the marked modules when the crate root is native
/// (D501). Comparing them conservatively routes any declaration edit, and
/// any edit that changes a trampoline, to preparation; a new derive or a
/// new item native code can see goes to the running program's compile
/// first, which prepares only for a native use it finds uncovered
/// (#1737, #1741). The third field is a marked root's async `main` entry
/// (D513.4). The last is what the native code built from them uses of
/// the marked modules, as its check recorded it: a change to what native
/// code sees prepares only when it reaches one of these uses (D935.3).
#[derive(Clone, Eq, PartialEq)]
pub struct Manifests(
    Box<[(PathBuf, Box<str>)]>,
    Option<rawr_package::Shape>,
    Option<Box<str>>,
    Option<Arc<rawr_import_model::uses::Uses>>,
);

impl Manifests {
    pub fn from_graph(graph: &rawr_package::Graph) -> Self {
        Self(
            graph
                .entry_package()
                .cargo_manifest()
                .map(|(path, text)| (path.to_path_buf(), text.into()))
                .into_iter()
                .collect(),
            graph.island_shape(),
            graph.entry_package().entry().map(Box::from),
            None,
        )
    }

    /// These manifests, whose native build's check recorded `uses`.
    #[must_use]
    pub fn with_uses(mut self, uses: Option<rawr_import_model::uses::Uses>) -> Self {
        self.3 = uses.map(Arc::new);
        self
    }

    /// Why native code built against `shape` must be built again for
    /// `next`, in one line: judged by the uses its check recorded, or, for
    /// a build with no record of them, by the shape alone.
    fn native_change(
        &self,
        shape: &rawr_package::Shape,
        next: &rawr_package::Shape,
    ) -> Option<String> {
        match &self.3 {
            Some(uses) => shape.used_change(next, uses),
            None => shape.change(next),
        }
    }

    /// What changed from these manifests to `next`, in one line; `None`
    /// when nothing did.
    fn change(&self, next: &Self) -> Option<String> {
        if self.0 != next.0 {
            return Some("`Cargo.toml` changed".to_owned());
        }
        match (&self.1, &next.1) {
            (Some(shape), Some(next_shape)) => {
                if let Some(change) = self.native_change(shape, next_shape) {
                    return Some(change);
                }
            }
            (None, None) => {}
            _ => return Some("whether the crate root is native changed".to_owned()),
        }
        (self.2 != next.2).then(|| "`main`'s async entry changed".to_owned())
    }

    /// The reason a marked `main` restarts when its next preparation is
    /// `next`, as `rawr run` says it in one line.
    pub fn restart_line(&self, next: &Self) -> String {
        if self.0 != next.0 {
            "`Cargo.toml` changed".to_owned()
        } else if self.2 != next.2 {
            "`main`'s async entry changed".to_owned()
        } else {
            "the source changed".to_owned()
        }
    }

    /// Whether the program's crate root is native and calls marked
    /// modules (D501).
    pub fn has_islands(&self) -> bool {
        self.1.is_some()
    }

    /// Why a program with native islands restarts when its next
    /// preparation is `next`, in one line. `None` for a program without
    /// islands, whose host says what a new runner means. When what native
    /// code sees of the marked modules is the same, the new runner's own
    /// reason is `native`'s: the input or native use that changed.
    pub fn restart_reason(
        &self,
        next: &Self,
        native: impl FnOnce() -> Option<String>,
    ) -> Option<String> {
        let (Some(shape), Some(next_shape)) = (&self.1, &next.1) else {
            return None;
        };
        if self.0 != next.0 {
            return Some("`Cargo.toml` changed".to_owned());
        }
        Some(
            self.native_change(shape, next_shape)
                .or_else(native)
                // A change no recorded use reaches, which the new runner's
                // build key still holds.
                .or_else(|| shape.change(next_shape))
                // A new derive or item needs a new native build only for a
                // native use of it, as a marked call at a native bound.
                .or_else(|| shape.derived(next_shape))
                .or_else(|| shape.added(next_shape))
                // No runner runs to compare with, or an earlier native
                // build is still owed.
                .unwrap_or_else(|| "the program needs a new native build".to_owned()),
        )
    }
}

/// Why a save takes the full preparation instead of compiling in the
/// running program, as `rawr run` says it in one line.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Reason {
    /// The running program asked for a refresh.
    Refresh,
    /// The native build the running program was checked against may no
    /// longer stand.
    Native(rawr_watch::native::Change),
    /// What native code sees of the program changed, as this line says.
    Manifests(String),
    /// An earlier save's new native build is still owed.
    Owed,
    /// The running program's compiler found a native use its build doesn't
    /// cover.
    Uncovered,
    /// The running program compiles no save in place yet.
    Unstarted,
}

impl std::fmt::Display for Reason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refresh => formatter.write_str("the program asked for a refresh"),
            Self::Native(change) => write!(formatter, "{change}"),
            Self::Manifests(change) => formatter.write_str(change),
            Self::Owed => formatter.write_str("an earlier save's native build is still owed"),
            Self::Uncovered => formatter.write_str(
                "the running program's native build doesn't cover this save's native uses",
            ),
            Self::Unstarted => formatter.write_str("the running program can't compile a save yet"),
        }
    }
}

impl Reason {
    /// The first reason, in the order `attempt` checks them, that a save
    /// can't take the resident route; `None` when it can.
    fn of(
        refresh_required: bool,
        native: Option<rawr_watch::native::Change>,
        baseline: &Manifests,
        next: &Manifests,
    ) -> Option<Self> {
        if refresh_required {
            return Some(Self::Refresh);
        }
        if let Some(change) = native {
            return Some(Self::Native(change));
        }
        baseline.change(next).map(Self::Manifests)
    }
}

/// What `project`'s native build watches of its proof's `watch`: nothing
/// under the directories builds write, which hold Rawr's store, generated
/// runner sources and kept files (#1890), and Cargo's checkouts left
/// unwatched. A change there is a build's own write, never a save.
pub(crate) fn native_inputs(
    project: &std::path::Path,
    watch: impl IntoIterator<Item = rawr_import_model::input::proof::Watch>,
) -> source::Inputs {
    source::Inputs::imported(watch)
        .outside(&rawr_location::outputs_here(project))
        .with_checkouts(&rawr_location::checkouts_here())
}

/// What a resident save watches: the running native build's inputs,
/// derived once for its proof, joined with the marked sources of the last
/// save. A save that changes only a marked source's text joins, encodes and
/// stages nothing again (#1604).
#[derive(Default)]
pub(super) struct Watched {
    native: Option<Native>,
    /// The program the runner last ran against the build its proof names,
    /// started or swapped in, which a save that changes only the program's
    /// sources starts from (D1152.1).
    saved: Option<(rawr_import::input::fingerprint::Fingerprint, reread::Saved)>,
}

/// One native generation's inputs and the last join with them.
struct Native {
    /// The running native build's input proof, which names its watch.
    proof: rawr_import::input::fingerprint::Fingerprint,
    inputs: source::Inputs,
    joined: Option<Joined>,
}

/// The marked sources of one save joined with the native inputs, and the
/// observation the runner checks them as.
struct Joined {
    marked: source::Inputs,
    inputs: Arc<source::Inputs>,
    observation: Arc<[u8]>,
}

impl Watched {
    /// What a runner of the build `proof` names watches once it runs
    /// `base`, which `inputs` watch and it observes as `observation`: the
    /// first save after a start or a preparation starts from it.
    pub(super) fn ran(
        proof: rawr_import::input::fingerprint::Fingerprint,
        base: Base,
        inputs: Arc<source::Inputs>,
        observation: Arc<[u8]>,
    ) -> Self {
        Self {
            native: None,
            saved: Some((proof, reread::Saved::new(base, inputs, observation))),
        }
    }

    /// The native inputs of the build `proof` names, derived from `watch`
    /// unless these are its own and no native event came since. A native
    /// event, or another build, drops the saved program.
    fn native<I>(
        &mut self,
        proof: rawr_import::input::fingerprint::Fingerprint,
        current: bool,
        project: &std::path::Path,
        watch: impl FnOnce() -> Result<I, crate::native::Error>,
    ) -> Result<&mut Native, crate::native::Error>
    where
        I: Iterator<Item = rawr_import_model::input::proof::Watch>,
    {
        if !current
            || self
                .saved
                .as_ref()
                .is_some_and(|(saved, _)| *saved != proof)
        {
            self.saved = None;
        }
        if !current
            || self
                .native
                .as_ref()
                .is_none_or(|native| native.proof != proof)
        {
            self.native = Some(Native {
                proof,
                inputs: native_inputs(project, watch()?),
                joined: None,
            });
        }
        Ok(self.native.as_mut().expect("derived above"))
    }

    /// The last program run against the build `proof` names.
    fn saved(
        &self,
        proof: &rawr_import::input::fingerprint::Fingerprint,
    ) -> Option<&reread::Saved> {
        self.saved
            .as_ref()
            .filter(|(saved, _)| saved == proof)
            .map(|(_, saved)| saved)
    }

    /// Keep `saved`, swapped in against the build `proof` names.
    fn keep(&mut self, proof: &rawr_import::input::fingerprint::Fingerprint, saved: reread::Saved) {
        self.saved = Some((*proof, saved));
    }

    /// Keep `snapshot`, the last save's read again and swapped in against
    /// the build `proof` names.
    fn keep_snapshot(
        &mut self,
        proof: &rawr_import::input::fingerprint::Fingerprint,
        snapshot: source::Snapshot,
    ) {
        if let Some((_, saved)) = self.saved.as_mut().filter(|(saved, _)| saved == proof) {
            saved.set_snapshot(snapshot);
        }
    }
}

impl Native {
    /// `marked` joined with these native inputs: the last save's join when
    /// its marked sources are the same.
    fn join(&mut self, marked: source::Inputs) -> Result<&Joined, source::observation::Error> {
        if self
            .joined
            .as_ref()
            .is_none_or(|joined| joined.marked != marked)
        {
            let inputs = marked.clone().with_native(&self.inputs);
            let observation = inputs.encode_observation()?.into();
            self.joined = Some(Joined {
                marked,
                inputs: Arc::new(inputs),
                observation,
            });
        }
        Ok(self.joined.as_ref().expect("joined above"))
    }
}

/// What this process had done when a program's start began: Cargo's
/// resolutions, the nightly's builds, the probes, the runner builds and
/// the check's rounds, and its walks of runner read sets. A restart that
/// needs no native build runs none of the first four (#1739), and a start
/// walks its runner's read set once its build is done (#1760).
pub(super) struct Start {
    api: rawr_import::progress::Work,
    runner_builds: usize,
    rounds: usize,
    walks: usize,
}

impl Start {
    /// What this process has done so far.
    pub(super) fn now() -> Self {
        Self {
            api: rawr_import::progress::work(),
            runner_builds: rawr_import::progress::runner_builds(),
            rounds: rawr_import::progress::rounds().len(),
            walks: rawr_import::progress::read_set_walks(),
        }
    }

    /// With `RAWR_VERBOSE`, say each round of the preparation a save took
    /// since `self`: what each stage read, canonicalized and probed (#1776).
    pub(super) fn tell_preparation(self) {
        if !rawr_cli::cells::verbose() {
            return;
        }
        let rounds = rawr_import::progress::rounds();
        for (index, round) in rounds.iter().enumerate().skip(self.rounds) {
            rawr_import::process::say(format_args!("rawr-import: a save's round: {round}"));
            rawr_import::process::say(format_args!(
                "rawr-import: the round's phases took: {}",
                rawr_import::progress::phases(index)
            ));
        }
    }

    /// With `RAWR_VERBOSE`, say what the start since `self` did, and each
    /// of its check's rounds.
    pub(super) fn tell(self) {
        if !rawr_cli::cells::verbose() {
            return;
        }
        let api = rawr_import::progress::work();
        let rounds = rawr_import::progress::rounds();
        let rounds = rounds.get(self.rounds..).unwrap_or_default();
        rawr_import::process::say(format_args!(
            "rawr-import: a start ran Cargo resolutions {}, nightly builds {}, probes {}, runner builds {}, rounds {}, read-set walks {}",
            api.resolved() - self.api.resolved(),
            api.built() - self.api.built(),
            api.probed() - self.api.probed(),
            rawr_import::progress::runner_builds() - self.runner_builds,
            rounds.len(),
            rawr_import::progress::read_set_walks() - self.walks,
        ));
        for (index, round) in rounds.iter().enumerate() {
            rawr_import::process::say(format_args!("rawr-import: a start's round: {round}"));
            rawr_import::process::say(format_args!(
                "rawr-import: the start's round's phases took: {}",
                rawr_import::progress::phases(self.rounds + index)
            ));
        }
    }
}

/// What this process had done when a save began: the sources it parsed,
/// Cargo's resolutions, the API tables it read, the facades it registered
/// and the watcher roots it derived. A save of a marked file parses that
/// file again and needs none of the rest (#1604).
pub(super) struct Work {
    parsed: usize,
    api: rawr_import::progress::Work,
    registered: usize,
    roots: usize,
    compared: usize,
    loads: usize,
    resolved: usize,
}

impl Work {
    /// What this process has done so far, its parses through `cells`.
    pub(super) fn now(cells: &rawr_package::Cells) -> Self {
        Self {
            parsed: cells.counts().parsed,
            api: rawr_import::progress::work(),
            registered: rawr_runtime::Engine::registered_facades(),
            roots: rawr_watch::derived_roots(),
            compared: rawr_package::compare_reads(),
            loads: rawr_package::Graph::loads(),
            resolved: rawr_location::resolutions(),
        }
    }

    /// With `RAWR_VERBOSE`, say what files the save since `self` read
    /// again: the shadow crate's copies it compared, the program's loads
    /// from its files and the Rawr directory's resolutions (#1849).
    pub(super) fn tell_reads(&self) {
        if !rawr_cli::cells::verbose() {
            return;
        }
        rawr_import::process::say(format_args!(
            "rawr-import: a save compare-read {} copies, loaded the program {} times, resolved the Rawr directory {} times",
            rawr_package::compare_reads() - self.compared,
            rawr_package::Graph::loads() - self.loads,
            rawr_location::resolutions() - self.resolved,
        ));
    }

    /// With `RAWR_VERBOSE`, say what the save since `self` did.
    pub(super) fn tell(self, cells: &rawr_package::Cells) {
        if !rawr_cli::cells::verbose() {
            return;
        }
        let now = Self::now(cells);
        rawr_import::process::say(format_args!(
            "rawr-import: a save parsed {} sources, Cargo resolutions {}, API tables loaded {}, facades registered {}, watch roots staged {}",
            now.parsed - self.parsed,
            now.api.resolved() - self.api.resolved(),
            now.api.loaded() - self.api.loaded(),
            now.registered - self.registered,
            now.roots - self.roots,
        ));
        self.tell_reads();
    }
}

pub(super) enum Attempt {
    Settled,
    /// The runner committed the new generation compiled against it, which a
    /// restart starts from when the program refuses it as it admits it.
    Swapped(Respawn),
    /// The save takes the full preparation, for this reason, from the
    /// program as the attempt loaded it (#1849).
    Prepare(
        Option<rawr_watch::StagedInputs>,
        Reason,
        Box<rawr_package::Graph>,
    ),
    /// The running program can't take the save, for this reason (D553.6):
    /// it restarts from the save, with no preparation first, and the save's
    /// inputs are watched once it runs.
    Restart(Box<str>, Respawn, rawr_watch::StagedInputs),
}

/// A save the running runner compiled against its own native build: what a
/// new process of that runner starts the program from when the program
/// restarts, with no check and no native build (D553.6).
pub(super) struct Respawn {
    snapshot: rawr_import_model::supervisor::snapshot::Bytes,
    observation: Arc<[u8]>,
}

impl Respawn {
    /// A save of `snapshot`, which `observation` watches, that the running
    /// runner compiled against its own build in the full preparation's
    /// route (#1761).
    pub(super) const fn new(
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
        observation: Arc<[u8]>,
    ) -> Self {
        Self {
            snapshot,
            observation,
        }
    }

    /// Restart the program in a new process of `lane`'s runner, from this
    /// save; with `unchanged`, it walks no read set. On an error no runner
    /// runs.
    pub(super) fn start(
        self,
        lane: &mut super::Lane,
        unchanged: Option<rawr_watch::native::Unchanged>,
    ) -> Result<rawr_import_model::supervisor::GenerationKey, crate::native::Error> {
        // The runner's rounds may have grown what runs from source as they
        // compiled the save: the new process reads those records.
        let snapshot = self
            .snapshot
            .carried_now()
            .map_err(|error| crate::native::Error::Process(error.into()))?;
        lane.respawn(snapshot, &self.observation, unchanged)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn attempt(
    lane: &mut super::Lane,
    adapter: &mut rawr_watch::Adapter,
    watch_request: &rawr::reload::scheduler::Request,
    started: Option<rawr_import::process::hot::Started>,
    revision: rawr_import_model::supervisor::Revision,
    target: &rawr_resolve::project::Target,
    baseline: &Manifests,
    native_baseline: &rawr_watch::native::Baseline,
    refresh_required: bool,
    watched: &mut Watched,
    scope: &Scope,
    parser: &rawr_runtime::Engine,
    cells: &rawr_package::Cells,
    answers: &mut rawr_resolve::project::cargo::Answers,
    diagnostic: &rawr_runtime::diagnostic::Source,
) -> Result<Attempt, rawr_runtime::diagnostic::Report> {
    let native_change = adapter.resident_change(native_baseline);
    let native_current = native_change.is_none();
    // A save that changes only the program's sources compiles the last
    // swapped save's snapshot with their texts, and loads no program
    // (D1152.1).
    let started = match started {
        Some(started) if native_current && !refresh_required => {
            match reread::attempt(
                lane,
                adapter,
                watch_request,
                native_baseline,
                started,
                revision,
                watched,
                scope,
                diagnostic,
            )? {
                reread::Reread::Settled(attempt) => return Ok(attempt),
                reread::Reread::Load(started) => started,
            }
        }
        started => started,
    };
    let capture = (|| {
        let mut load = || {
            rawr_package::Graph::load_with_cells(parser, target, cells, answers)
                .map_err(|error| crate::report::package(&error, diagnostic.clone()))
        };
        let mut graph = load()?;
        // An edit to an item a crate derive expanded expands it again here,
        // so its expansion's source changes in place and an edit to its
        // bodies alone swaps in (#1040). One that fails prepares, which
        // expands it again and says why.
        if crate::plain::refresh_expansions(&graph, lane.cargo()).unwrap_or(false) {
            graph = load()?;
        }
        // The resident route uses the same limits profile.
        let limits = graph.rust_limits();
        let reason = Reason::of(
            refresh_required,
            native_change,
            baseline,
            &Manifests::from_graph(&graph),
        );
        let project = graph.entry_package().root().to_path_buf();
        let loaded = graph;
        let graph = source::Graph::from_package(&loaded);
        let snapshot = source::Snapshot::from_graph(&graph);
        let expected = snapshot
            .imported(&limits)
            .map_err(|error| super::framework(error, diagnostic.clone()))?;
        let bytes = snapshot
            .imported_transport(expected, &limits)
            .map_err(|error| super::framework(error, diagnostic.clone()))?;
        // No native event since the baseline: the native part derived for
        // the running build's proof still stands; a Rawr edit derives only
        // its own, and one that keeps the marked sources' set reuses the
        // last join whole.
        let proof = lane
            .native_fingerprint()
            .map_err(|error| super::framework(error, diagnostic.clone()))?;
        let joined = watched
            .native(proof, native_current, &project, || lane.native_watch())
            .map_err(|error| super::framework(error, diagnostic.clone()))?
            .join(source::Inputs::from_graph(&graph))
            .map_err(|error| super::framework(error, diagnostic.clone()))?;
        let observation = Arc::clone(&joined.observation);
        let inputs = Arc::clone(&joined.inputs);
        // Register before the initial source check; this preserves complete
        // current+staged watch coverage throughout candidate work.
        let staged = adapter
            .prepare_inputs(Arc::clone(&inputs))
            .map_err(|error| super::framework(error, diagnostic.clone()))?;
        let freshness = scope
            .observe(&bytes)
            .map_err(|error| super::framework(error, diagnostic.clone()))?;
        let saved = reread::Saved::new(
            reread::Base::new(snapshot, &loaded),
            inputs,
            Arc::clone(&observation),
        );
        Ok((
            bytes,
            freshness,
            observation,
            staged,
            reason,
            loaded,
            (proof, saved),
        ))
    })();
    let captured = match capture {
        Ok(captured) => captured,
        Err(error) => {
            lane.cancel_compile(started)
                .map_err(|error| super::framework(error, diagnostic.clone()))?;
            if !adapter.is_current(watch_request) {
                return Ok(Attempt::Settled);
            }
            return Err(error);
        }
    };
    let (bytes, freshness, observation, staged, reason, loaded, (proof, saved)) = captured;
    if !adapter.is_current(watch_request) {
        lane.cancel_compile(started)
            .map_err(|error| super::framework(error, diagnostic.clone()))?;
        return Ok(Attempt::Settled);
    }
    // A previous failed native replacement can suppress HotBegin while the
    // last-good child remains live. Its next cold attempt still needs the
    // newly discovered Rawr roots observed throughout full preparation.
    let started = match (reason, started) {
        (None, Some(started)) => started,
        (reason, started) => {
            lane.cancel_compile(started)
                .map_err(|error| super::framework(error, diagnostic.clone()))?;
            return Ok(Attempt::Prepare(
                Some(staged),
                reason.unwrap_or(Reason::Owed),
                Box::new(loaded),
            ));
        }
    };
    let outcome = match lane.prepare_resident(started, revision, &bytes, freshness, &observation) {
        Ok(outcome) => outcome,
        Err(error) => return failed(error, adapter, watch_request, diagnostic),
    };
    match outcome {
        resident::Outcome::Prepared(prepared) => {
            if !adapter.resident_eligible(native_baseline) || !adapter.is_current(watch_request) {
                lane.abort_resident(prepared)
                    .map_err(|error| super::framework(error, diagnostic.clone()))?;
                return Ok(Attempt::Settled);
            }
            if let Err(error) = lane.commit_resident(prepared) {
                return failed(error, adapter, watch_request, diagnostic);
            }
            for warning in adapter
                .commit_inputs(staged)
                .map_err(|error| super::framework(error, diagnostic.clone()))?
            {
                rawr_import::process::say(format_args!(
                    "{}: file watcher: {warning}",
                    color::label(color::Level::Warning)
                ));
            }
            watched.keep(&proof, saved);
            Ok(Attempt::Swapped(Respawn {
                snapshot: bytes,
                observation,
            }))
        }
        resident::Outcome::NeedsPreparation if adapter.is_current(watch_request) => Ok(
            Attempt::Prepare(Some(staged), Reason::Uncovered, Box::new(loaded)),
        ),
        resident::Outcome::Unstarted if adapter.is_current(watch_request) => Ok(Attempt::Prepare(
            Some(staged),
            Reason::Unstarted,
            Box::new(loaded),
        )),
        resident::Outcome::Refused(reason) if adapter.is_current(watch_request) => {
            Ok(Attempt::Restart(
                reason,
                Respawn {
                    snapshot: bytes,
                    observation,
                },
                staged,
            ))
        }
        resident::Outcome::NeedsPreparation
        | resident::Outcome::Unstarted
        | resident::Outcome::Refused(_) => Ok(Attempt::Settled),
        resident::Outcome::Obsolete => obsolete(adapter, watch_request, diagnostic),
        _ if !adapter.is_current(watch_request) => Ok(Attempt::Settled),
        // The error the runner's compile found, in its own file, as the
        // owner's own compile reports it (#397).
        resident::Outcome::Source(report) => Err(rawr_runtime::diagnostic::Report::decode(&report)
            .unwrap_or_else(|error| super::framework(error, diagnostic.clone()))),
        resident::Outcome::Resource(reason) => Err(super::framework(reason, diagnostic.clone())),
    }
}

/// The runner's own watcher revoked its request, possibly for the very write
/// this owner already scheduled. Unless a newer request supersedes this one,
/// nothing else would retry: re-arm so the current bytes are compiled again.
fn obsolete(
    adapter: &mut rawr_watch::Adapter,
    request: &rawr::reload::scheduler::Request,
    diagnostic: &rawr_runtime::diagnostic::Source,
) -> Result<Attempt, rawr_runtime::diagnostic::Report> {
    if adapter.is_current(request) {
        adapter
            .observe(std::time::Instant::now())
            .map_err(|error| super::framework(error, diagnostic.clone()))?;
    }
    Ok(Attempt::Settled)
}

fn failed(
    error: crate::native::Error,
    adapter: &mut rawr_watch::Adapter,
    request: &rawr::reload::scheduler::Request,
    diagnostic: &rawr_runtime::diagnostic::Source,
) -> Result<Attempt, rawr_runtime::diagnostic::Report> {
    use crate::native::Error;
    use rawr_import::process::RunnerError;
    // The runner's own watcher revoked the commit: same race as `obsolete`.
    if matches!(error, Error::Process(RunnerError::HotSuperseded)) {
        return obsolete(adapter, request, diagnostic);
    }
    // These errors follow proven no-install/abort completion. Never suppress
    // uncertain cleanup, lost ownership, or an unexpected protocol failure.
    let consumed = matches!(
        error,
        Error::Process(
            RunnerError::Node(_) | RunnerError::Snapshot(_) | RunnerError::HotConsumedRejected(_)
        )
    );
    if consumed && !adapter.is_current(request) {
        return Ok(Attempt::Settled);
    }
    Err(super::framework(error, diagnostic.clone()))
}
