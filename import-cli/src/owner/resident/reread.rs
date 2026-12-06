//! A save that changes only the program's own sources, compiled with no
//! load of the program (D1152.1): the last swapped save's snapshot, with
//! those sources' texts as they are now, goes to the runner, whose compile
//! parses only what changed. A save to anything else loads the program, as
//! does one whose snapshot the runner finds lacking a file its edit made
//! the program read.

use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use rawr_cli::color;
use rawr_import::process::resident;
use rawr_package::reload::source;

use super::{Attempt, Respawn, Watched};

/// The program a preparation or a load read, which a later save that
/// changes only the program's sources starts from: its snapshot, the files
/// of its sources and its limits.
pub struct Base {
    snapshot: source::Snapshot,
    /// The files of the program's sources, which a save edits.
    sources: BTreeSet<PathBuf>,
    limits: rawr_import_vocabulary::limits::Limits,
}

impl Base {
    /// The base of `snapshot`, of the program `graph` loaded.
    #[must_use]
    pub fn new(snapshot: source::Snapshot, graph: &rawr_package::Graph) -> Self {
        Self {
            snapshot,
            sources: graph
                .sources()
                .iter()
                .map(|source| source.path().to_path_buf())
                .collect(),
            limits: graph.rust_limits(),
        }
    }
}

/// The last program the runner runs, swapped in or started, which the
/// next save that changes only the program's sources starts from.
pub(super) struct Saved {
    base: Base,
    inputs: Arc<source::Inputs>,
    observation: Arc<[u8]>,
}

impl Saved {
    /// The save of `base`, that `inputs` watch and the runner observes as
    /// `observation`.
    pub(super) const fn new(
        base: Base,
        inputs: Arc<source::Inputs>,
        observation: Arc<[u8]>,
    ) -> Self {
        Self {
            base,
            inputs,
            observation,
        }
    }

    /// The next save's snapshot, read again from this one's.
    pub(super) fn set_snapshot(&mut self, snapshot: source::Snapshot) {
        self.base.snapshot = snapshot;
    }
}

/// How a save's attempt with no load of the program went.
pub(super) enum Reread {
    /// The save is settled, as this attempt says.
    Settled(Attempt),
    /// The save loads the program, with the compile this begins, when the
    /// runner can take one.
    Load(Option<rawr_import::process::hot::Started>),
}

/// Compile the save in the runner `started` began, from the last swapped
/// save's snapshot with the program's sources read again, when the save
/// changed nothing else.
#[allow(clippy::too_many_arguments)]
pub(super) fn attempt(
    lane: &mut crate::owner::Lane,
    adapter: &mut rawr_watch::Adapter,
    watch_request: &rawr::reload::scheduler::Request,
    native_baseline: &rawr_watch::native::Baseline,
    started: rawr_import::process::hot::Started,
    revision: rawr_import_model::supervisor::Revision,
    watched: &mut Watched,
    scope: &rawr_import::supervisor::snapshot::attempt::Scope,
    diagnostic: &rawr_runtime::diagnostic::Source,
) -> Result<Reread, rawr_runtime::diagnostic::Report> {
    let framework =
        |error: &dyn std::fmt::Display| crate::owner::framework(error, diagnostic.clone());
    let proof = lane
        .native_fingerprint()
        .map_err(|error| framework(&error))?;
    let Some(saved) = watched.saved(&proof) else {
        return Ok(Reread::Load(Some(started)));
    };
    let base = &saved.base;
    let Some(snapshot) = base.snapshot.reread(|path| base.sources.contains(path)) else {
        return Ok(Reread::Load(Some(started)));
    };
    let observation = Arc::clone(&saved.observation);
    let bytes = match snapshot
        .imported(&base.limits)
        .map_err(|error| framework(&error))
        .and_then(|expected| {
            snapshot
                .imported_transport(expected, &base.limits)
                .map_err(|error| framework(&error))
        }) {
        Ok(bytes) => bytes,
        Err(report) => {
            lane.cancel_compile(Some(started))
                .map_err(|error| framework(&error))?;
            return Err(report);
        }
    };
    let staged = match adapter.prepare_inputs(Arc::clone(&saved.inputs)) {
        Ok(staged) => staged,
        Err(error) => {
            lane.cancel_compile(Some(started))
                .map_err(|error| framework(&error))?;
            return Err(framework(&error));
        }
    };
    let freshness = match scope.observe(&bytes) {
        Ok(freshness) => freshness,
        // A newer write; its own attempt follows.
        Err(_) if !adapter.is_current(watch_request) => {
            lane.cancel_compile(Some(started))
                .map_err(|error| framework(&error))?;
            return Ok(Reread::Settled(Attempt::Settled));
        }
        Err(error) => {
            lane.cancel_compile(Some(started))
                .map_err(|error| framework(&error))?;
            return Err(framework(&error));
        }
    };
    if !adapter.is_current(watch_request) {
        lane.cancel_compile(Some(started))
            .map_err(|error| framework(&error))?;
        return Ok(Reread::Settled(Attempt::Settled));
    }
    let outcome = match lane.prepare_resident(started, revision, &bytes, freshness, &observation) {
        Ok(outcome) => outcome,
        Err(error) => {
            return super::failed(error, adapter, watch_request, diagnostic).map(Reread::Settled);
        }
    };
    let settled = match outcome {
        resident::Outcome::Prepared(prepared) => {
            if !adapter.resident_eligible(native_baseline) || !adapter.is_current(watch_request) {
                lane.abort_resident(prepared)
                    .map_err(|error| framework(&error))?;
                return Ok(Reread::Settled(Attempt::Settled));
            }
            if let Err(error) = lane.commit_resident(prepared) {
                return super::failed(error, adapter, watch_request, diagnostic)
                    .map(Reread::Settled);
            }
            for warning in adapter
                .commit_inputs(staged)
                .map_err(|error| framework(&error))?
            {
                rawr_import::process::say(format_args!(
                    "{}: file watcher: {warning}",
                    color::label(color::Level::Warning)
                ));
            }
            watched.keep_snapshot(&proof, snapshot);
            Attempt::Swapped(Respawn::new(bytes, observation))
        }
        // The runner's compile found what a load of the program answers: a
        // file the snapshot lacks, a native use its build doesn't cover or
        // a crate derive to expand again. The load attempts the save again.
        resident::Outcome::NeedsPreparation | resident::Outcome::Unstarted
            if adapter.is_current(watch_request) =>
        {
            for warning in adapter.withdraw(staged) {
                rawr_import::process::say(format_args!(
                    "{}: file watcher: {warning}",
                    color::label(color::Level::Warning)
                ));
            }
            return Ok(Reread::Load(
                lane.begin_compile().map_err(|error| framework(&error))?,
            ));
        }
        resident::Outcome::Refused(reason) if adapter.is_current(watch_request) => {
            Attempt::Restart(reason, Respawn::new(bytes, observation), staged)
        }
        resident::Outcome::NeedsPreparation
        | resident::Outcome::Unstarted
        | resident::Outcome::Refused(_) => Attempt::Settled,
        resident::Outcome::Obsolete => super::obsolete(adapter, watch_request, diagnostic)?,
        _ if !adapter.is_current(watch_request) => Attempt::Settled,
        resident::Outcome::Source(report) => {
            return Err(rawr_runtime::diagnostic::Report::decode(&report)
                .unwrap_or_else(|error| framework(&error)));
        }
        resident::Outcome::Resource(reason) => return Err(framework(&reason)),
    };
    Ok(Reread::Settled(settled))
}
