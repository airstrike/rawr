//! Deterministic miss-side reclamation of whole released DAG closures.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::accounting::{self, Allocation, Class, Reference, Registered};
use super::{bundle, entry, index, lease, pins, recovery, session, targets};
use crate::node::codec::Envelope;
use crate::node::{ActionKey, Digest, Error, Kind};

#[derive(Clone, Eq, PartialEq)]
struct Candidate {
    project: Digest,
    runner: Reference,
    action: Registered,
    physical: bool,
    allocations: Box<[Registered]>,
}

#[derive(Clone, Eq, PartialEq)]
struct Interrupted {
    allocations: Box<[Registered]>,
}

pub(super) fn recover_one(
    store: &Path,
    requesting: Digest,
    local_only: bool,
    keep_roots: bool,
    budget: &mut recovery::Budget,
) -> Result<bool, Error> {
    if recover_interrupted(store, budget)? {
        return Ok(true);
    }
    if recover_garbage(store, budget)? {
        return Ok(true);
    }
    let selected = lease::with_publication(store, |publication| {
        current_candidates(
            publication,
            store,
            requesting,
            local_only,
            keep_roots,
            budget,
        )
    })?;
    for candidate in selected {
        let mut evictions = Vec::new();
        let mut blocked = false;
        for registered in candidate
            .allocations
            .iter()
            .filter(|registered| registered.allocation().class == Class::Bundle)
        {
            let Some(eviction) = bundle::prepare_eviction(store, registered.allocation())? else {
                blocked = true;
                break;
            };
            evictions.push((eviction, *registered));
        }
        if blocked {
            continue;
        }
        let recovered = lease::with_publication(store, |publication| {
            let registrations = accounting::registrations_recovery(store, budget)?;
            let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
            if !candidates(
                &snapshot,
                &registrations,
                requesting,
                local_only,
                keep_roots,
            )?
            .contains(&candidate)
            {
                return Ok(false);
            }
            let physical = pins::retire_project_runner(
                publication,
                store,
                snapshot,
                candidate.project,
                candidate.runner,
                &registrations,
                budget,
            )?;
            if physical != candidate.physical {
                return Err(Error::State(
                    "typed store runner reachability changed during eviction",
                ));
            }
            if !physical {
                if !candidate.allocations.is_empty() || !evictions.is_empty() {
                    return Err(Error::State(
                        "logical runner retirement retained a physical deletion plan",
                    ));
                }
                return Ok(true);
            }
            if candidate.allocations.is_empty() {
                return Err(Error::State(
                    "physical runner retirement lost its released closure",
                ));
            }
            accounting::begin_eviction(publication, store, &candidate.allocations, budget)?;
            for (eviction, registered) in evictions {
                budget.bundle()?;
                budget.deletion(registered.allocation().charge)?;
                eviction.retire(publication, store)?;
            }
            retire_allocations(publication, store, &candidate.allocations, false, budget)?;
            accounting::finish_eviction(publication, store, budget)?;
            Ok(true)
        })?;
        if recovered {
            return Ok(true);
        }
    }
    // Size targets never reach unrooted non-runner nodes this process may hold.
    if keep_roots {
        return Ok(false);
    }
    recover_unrooted(store, budget)
}

/// Repair only a rejected action's unrooted bundle; unrelated allocations remain
/// subject to ordinary physical validation during every control mutation.
pub(super) fn recover_rejected(
    store: &Path,
    kind: Kind,
    schema: u32,
    actions: &[Option<(ActionKey, crate::node::Corruption)>],
    parents: &[crate::node::read_set::Entry],
    budget: &mut recovery::Budget,
) -> Result<(), Error> {
    for (action, proof) in actions.iter().flatten() {
        let action = *action;
        let selected = lease::with_publication(store, |publication| {
            recovery::recover_temporaries(publication, store, budget)?;
            let registrations = accounting::registrations_recovery(store, budget)?;
            let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
            let parents = accounting::references_recovery(store, parents, budget)?;
            rejected_closure(&snapshot, &registrations, kind, schema, action, &parents)
        })?;
        let Some(selected) = selected else { continue };
        let allocation = selected
            .iter()
            .find(|entry| entry.allocation().class == Class::Bundle)
            .ok_or(Error::State("rejected bundle closure omitted its bundle"))?
            .allocation();
        if allocation != proof.allocation() {
            return Err(Error::CleanupRequired(
                "rejected candidate changed its authenticated allocation",
            ));
        }
        let Some(eviction) = bundle::prepare_eviction(store, allocation)? else {
            continue;
        };
        if !eviction.matches_reference(store, proof.reference()) {
            return Err(Error::CleanupRequired(
                "rejected candidate changed its authenticated bundle root",
            ));
        }
        lease::with_publication(store, |publication| {
            let registrations = accounting::registrations_recovery(store, budget)?;
            let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
            let parents = accounting::references_recovery(store, parents, budget)?;
            if rejected_closure(&snapshot, &registrations, kind, schema, action, &parents)?
                .as_deref()
                != Some(selected.as_ref())
            {
                return Ok(());
            }
            let repair = eviction.into_repair(allocation, budget)?;
            accounting::begin_repair_eviction(publication, store, &selected, &repair, budget)?;
            repair.retire(publication, store, budget)?;
            retire_allocations(publication, store, &selected, false, budget)?;
            accounting::finish_eviction(publication, store, budget)
        })?;
    }
    Ok(())
}

fn rejected_closure(
    snapshot: &pins::lock::Snapshot,
    registrations: &[Registered],
    kind: Kind,
    schema: u32,
    action: ActionKey,
    parents: &[Reference],
) -> Result<Option<Box<[Registered]>>, Error> {
    let mut rooted = BTreeSet::new();
    rooted.extend(parents.iter().copied());
    rooted.extend(snapshot.protected().iter().copied());
    for pin in snapshot.active() {
        rooted.extend(pin.references().iter().copied());
    }
    for pin in snapshot.stale() {
        rooted.extend(pin.references().iter().copied());
    }
    let Some(action) = registrations.iter().copied().find(|entry| {
        let allocation = entry.allocation();
        allocation.class == Class::Action
            && allocation.kind == kind
            && allocation.schema == schema
            && allocation.key == Digest::from_bytes(action.as_bytes())
    }) else {
        return Ok(None);
    };
    if rooted.contains(&action.reference()) {
        return Ok(None);
    }
    let Some(bundle) = registrations
        .iter()
        .copied()
        .find(|entry| action_owns_bundle(action, *entry))
    else {
        return Ok(None);
    };
    if rooted.contains(&bundle.reference()) {
        return Ok(None);
    }
    let mut released = BTreeSet::new();
    released.insert(action.reference());
    released.insert(bundle.reference());
    if let Some(content) = registrations.iter().copied().find(|entry| {
        let allocation = entry.allocation();
        allocation.class == Class::Content
            && allocation.kind == kind
            && allocation.schema == schema
            && entry.content() == action.content()
    }) && !rooted.contains(&content.reference())
    {
        released.insert(content.reference());
    }
    deletion_plan(&released, &rooted, registrations).map(Some)
}

pub(super) fn recover_pending(store: &Path, budget: &mut recovery::Budget) -> Result<(), Error> {
    recover_interrupted(store, budget).map(|_| ())
}

fn recover_garbage(store: &Path, budget: &mut recovery::Budget) -> Result<bool, Error> {
    lease::with_publication(store, |publication| {
        let (path, charge) = match accounting::garbage_recovery(store, budget)? {
            None => return Ok(false),
            Some(super::control::Found::Lost(lost)) => {
                return forget_lost(publication, store, &lost, budget);
            }
            Some(super::control::Found::Garbage(path, charge)) => (path, charge),
        };
        budget.deletion(charge)?;
        let admitted = super::control::Admitted::seal(
            publication,
            store,
            super::control::Plan::retirement(&path),
        )?;
        let temporary = entry::stage_admitted_retirement(admitted, publication, store, &path)?;
        fs::remove_dir_all(&temporary).map_err(|source| Error::Io {
            operation: "remove typed store legacy or unregistered allocation",
            path: temporary.clone(),
            source,
        })?;
        entry::push_directory(temporary.parent().ok_or(Error::State(
            "typed store garbage has no temporary directory",
        ))?)?;
        Ok(true)
    })
}

/// Forget registered allocations whose directories are gone, such as an
/// execution someone deleted, with each one's seal unit and the pins that
/// hold them. Their next lookup misses and rebuilds them, as Cargo rebuilds
/// what was deleted from its target (#612).
fn forget_lost(
    publication: &lease::Publication<'_>,
    store: &Path,
    lost: &[Registered],
    budget: &mut recovery::Budget,
) -> Result<bool, Error> {
    forget(
        publication,
        store,
        lost,
        "typed store physical inventory lost a registered allocation",
        budget,
    )?;
    Ok(true)
}

/// Retire the entry already at an action that a fresh build publishes,
/// which the build's miss recheck found stale or damaged, with the pins
/// that hold it (#614).
pub(super) fn retire_replaced(
    publication: &lease::Publication<'_>,
    store: &Path,
    kind: Kind,
    schema: u32,
    action: ActionKey,
    budget: &mut recovery::Budget,
) -> Result<(), Error> {
    let key = Digest::from_bytes(action.as_bytes());
    let Some(registered) = accounting::registrations_recovery(store, budget)?
        .iter()
        .copied()
        .find(|registered| {
            let allocation = registered.allocation();
            allocation.class == Class::Action
                && allocation.kind == kind
                && allocation.schema == schema
                && allocation.key == key
        })
    else {
        return Ok(());
    };
    forget(
        publication,
        store,
        &[registered],
        "a running program holds a stale cache entry that a fresh build replaces",
        budget,
    )
}

/// Retire each allocation's seal unit (an action with its bundle, or a
/// content with every action that names it) and the pins that hold them.
/// Directories already gone are skipped. A running program's pin on one
/// refuses with `held`.
fn forget(
    publication: &lease::Publication<'_>,
    store: &Path,
    allocations: &[Registered],
    held: &'static str,
    budget: &mut recovery::Budget,
) -> Result<(), Error> {
    let registrations = accounting::registrations_recovery(store, budget)?;
    let mut released = BTreeSet::new();
    for lost in allocations.iter().copied() {
        released.insert(lost.reference());
        let allocation = lost.allocation();
        for action in registrations.iter().copied().filter(|action| {
            action.allocation().class == Class::Action
                && match allocation.class {
                    Class::Action => *action == lost,
                    Class::Bundle => action_owns_bundle(*action, lost),
                    Class::Content => {
                        action.allocation().kind == allocation.kind
                            && action.allocation().schema == allocation.schema
                            && action.content() == lost.content()
                    }
                }
        }) {
            released.insert(action.reference());
            if let Some(bundle) = registrations
                .iter()
                .copied()
                .find(|bundle| action_owns_bundle(action, *bundle))
            {
                released.insert(bundle.reference());
            }
        }
    }
    let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
    if !pins::forget(
        publication,
        store,
        snapshot,
        &released,
        &registrations,
        budget,
    )? {
        // A running program holds one; its pin keeps it until it ends.
        return Err(Error::CleanupRequired(held));
    }
    let mut selected = registrations
        .iter()
        .copied()
        .filter(|registered| released.contains(&registered.reference()))
        .collect::<Vec<_>>();
    selected.sort_unstable_by_key(|registered| registered.reference());
    accounting::begin_eviction(publication, store, &selected, budget)?;
    retire_allocations(publication, store, &selected, true, budget)?;
    accounting::finish_eviction(publication, store, budget)
}

fn recover_unrooted(store: &Path, budget: &mut recovery::Budget) -> Result<bool, Error> {
    let selected = lease::with_publication(store, |publication| {
        let registrations = accounting::registrations_recovery(store, budget)?;
        let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
        unrooted(store, &snapshot, &registrations)
    })?;
    let Some(selected) = selected else {
        return Ok(false);
    };
    let mut evictions = Vec::new();
    for registered in selected
        .iter()
        .filter(|registered| registered.allocation().class == Class::Bundle)
    {
        let Some(eviction) = bundle::prepare_eviction(store, registered.allocation())? else {
            return Ok(false);
        };
        evictions.push((eviction, *registered));
    }
    lease::with_publication(store, |publication| {
        let registrations = accounting::registrations_recovery(store, budget)?;
        let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
        if unrooted(store, &snapshot, &registrations)?.as_deref() != Some(selected.as_ref()) {
            return Ok(false);
        }
        accounting::begin_eviction(publication, store, &selected, budget)?;
        for (eviction, registered) in evictions {
            budget.bundle()?;
            budget.deletion(registered.allocation().charge)?;
            eviction.retire(publication, store)?;
        }
        retire_allocations(publication, store, &selected, false, budget)?;
        accounting::finish_eviction(publication, store, budget)?;
        Ok(true)
    })
}

/// How many unrooted units of each kind a project keeps, newest first, when
/// no pin holds them, between the binds that retire what a new generation
/// supersedes ([`retire_superseded`]): builds that never bind, such as one
/// that failed or a check. Every edit can publish a resolution, and every
/// generated change a runner or an extraction build, and each execution
/// holds the build outputs it relocated or the executable it built (#577).
/// A retired runner takes its generation with it (`generation`), so the
/// other kinds are kept as long as a kept runner's generation is (#1358).
/// Each kind keeps its newest alone: a resolution holds its relocated
/// check outputs and extraction tables, about 700 MB for iced, and each
/// demand round of a cold start publishes one, so keeping four held about
/// 3 GB in the project before its first bind; a runner holds its floor.
pub(super) const KEPT: [(Kind, usize); 3] = [
    (Kind::Resolution, 1),
    (Kind::Runner, 1),
    (Kind::NativeProduct, 1),
];

/// The executed kinds with none kept unrooted: what [`retire_superseded`]
/// retires once a project's Live and LastGood roles name a new generation.
const SUPERSEDED: [(Kind, usize); 3] = [
    (Kind::Resolution, 0),
    (Kind::Runner, 0),
    (Kind::NativeProduct, 0),
];

/// Record the closure of `bound` as `target`'s generation, newly bound as
/// Live and LastGood, and retire what it supersedes: each of the project's
/// executions (resolution, runner, native product) published before the
/// generation's newest unit that no root holds, with its bundle, its
/// content, and the older units only a retired runner's generation reached
/// (`generation`). What stays is what the project's Live, LastGood,
/// Prepared and InFlight roots reach, each other target's recorded
/// generation ([`targets`]), what a running program pins, and what was
/// published after the generation, which a build still under way may bind
/// next. A generation a program still runs goes at the first bind after
/// the program lets it go. Another project's units are never retired here.
pub(super) fn retire_superseded(
    store: &Path,
    project: Digest,
    target: targets::Target,
    bound: &[crate::node::read_set::Entry],
) -> Result<(), Error> {
    let bound = accounting::references(store, bound)?;
    let Some(newest) = accounting::registered(store)?
        .iter()
        .filter(|registered| bound.binary_search(&registered.reference()).is_ok())
        .map(|registered| registered.sequence())
        .max()
    else {
        return Ok(());
    };
    targets::record(store, project, target, &bound, newest)?;
    while recover_excess(
        store,
        project,
        &SUPERSEDED,
        newest,
        &mut recovery::Budget::new(),
    )? {}
    recover_unreached(
        store,
        project,
        &[],
        &SUPERSEDED,
        newest,
        &mut recovery::Budget::new(),
    )?;
    Ok(())
}

/// Retire the demand rounds a check that binds nothing superseded, once it
/// settles its final demand, whose closure is `settled`: each of the
/// project's API, classification, facade and overlay actions published
/// before the closure's newest unit that no root holds, the closure does not
/// hold, and no kept action reaches through its parents, as a bind retires
/// them ([`recover_unreached`]). The check retires no execution, so each
/// kind [`KEPT`] keeps reaches its parents still: a kept runner keeps its
/// generation. Another project's units are never retired here.
pub(super) fn retire_settled(
    store: &Path,
    project: Digest,
    settled: &[crate::node::read_set::Entry],
) -> Result<(), Error> {
    let settled = accounting::references(store, settled)?;
    let Some(newest) = accounting::registered(store)?
        .iter()
        .filter(|registered| settled.binary_search(&registered.reference()).is_ok())
        .map(|registered| registered.sequence())
        .max()
    else {
        return Ok(());
    };
    recover_unreached(
        store,
        project,
        &settled,
        &KEPT,
        newest,
        &mut recovery::Budget::new(),
    )?;
    Ok(())
}

/// Retire what a newly bound generation leaves behind once the executions
/// it supersedes are gone: each of the project's API, classification,
/// facade and overlay actions published before its newest unit, `before`,
/// that no root and no unit of `held` holds and no action `kept` keeps
/// reaches through its parents, with its content and the parts only it
/// named (`generation`). A demand round's values are such actions once a
/// later round of the same build supersedes them: the next run starts from
/// the last round's demand, so no current key names them (#2160). `held`
/// is a check's settled closure, which no root holds ([`retire_settled`]).
/// Returns whether anything was retired.
fn recover_unreached(
    store: &Path,
    project: Digest,
    held: &[Reference],
    kept: &[(Kind, usize)],
    before: u64,
    budget: &mut recovery::Budget,
) -> Result<bool, Error> {
    let unreached = |publication: &lease::Publication<'_>,
                     budget: &mut recovery::Budget|
     -> Result<Option<Box<[Registered]>>, Error> {
        let registrations = accounting::registrations_recovery(store, budget)?;
        let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
        let mut rooted = rooted(store, &snapshot);
        rooted.extend(held.iter().copied());
        // With nothing older left unrooted no envelope is read: a bind
        // after a bind finds only what the last one kept.
        if !registrations.iter().any(|registered| {
            registered.publisher() == project
                && registered.allocation().class != Class::Bundle
                && registered.sequence() < before
                && !rooted.contains(&registered.reference())
        }) {
            return Ok(None);
        }
        let mut released = generation(store, &rooted, &registrations, project, kept, before, None)?;
        released.retain(|reference| {
            registrations.iter().any(|registered| {
                registered.reference() == *reference
                    && super::parts::named_by(Class::Content, registered.allocation().kind)
            })
        });
        if released.is_empty() {
            return Ok(None);
        }
        deletion_plan(&released, &rooted, &registrations).map(Some)
    };
    let Some(selected) =
        lease::with_publication(store, |publication| unreached(publication, budget))?
    else {
        return Ok(false);
    };
    lease::with_publication(store, |publication| {
        if unreached(publication, budget)?.as_deref() != Some(selected.as_ref()) {
            return Ok(false);
        }
        accounting::begin_eviction(publication, store, &selected, budget)?;
        retire_allocations(publication, store, &selected, false, budget)?;
        accounting::finish_eviction(publication, store, budget)?;
        Ok(true)
    })
}

/// Every kind with none kept: what a collected project published goes whole.
const NONE_KEPT: [(Kind, usize); 11] = [
    (Kind::Toolchain, 0),
    (Kind::Resolution, 0),
    (Kind::Api, 0),
    (Kind::Generic, 0),
    (Kind::Profile, 0),
    (Kind::Facade, 0),
    (Kind::Checked, 0),
    (Kind::ProfileProof, 0),
    (Kind::NativeProduct, 0),
    (Kind::Overlay, 0),
    (Kind::Runner, 0),
];

/// Collect the projects no process has open in a store the requesting one
/// shares, as checks of many projects with one `CARGO_TARGET_DIR` leave
/// (#960): each one's roots are released, then each unit it published that
/// no remaining root reaches and no other action names (action, bundle,
/// content), oldest first. While another project's session is held nothing
/// is collected, so no run that might reuse a unit loses it. Returns how
/// many projects were collected.
pub(super) fn recover_idle(store: &Path, requesting: Digest) -> Result<usize, Error> {
    if !pins::others(store, requesting) && !session::others(store, requesting) {
        return Ok(0);
    }
    let projects = lease::with_publication(store, |publication| {
        let mut budget = recovery::Budget::new();
        let registrations = accounting::registrations_recovery(store, &mut budget)?;
        let snapshot = pins::snapshot(publication, store, &registrations, &mut budget)?;
        let mut projects = registrations
            .iter()
            .map(|registered| registered.publisher())
            .collect::<BTreeSet<_>>();
        projects.extend(snapshot.stale().iter().map(pins::lock::Stale::project));
        projects.extend(snapshot.active().iter().map(pins::lock::Active::project));
        projects.remove(&requesting);
        Ok(projects)
    })?;
    let mut idle = Vec::new();
    for project in projects {
        match session::Idle::take(store, project)? {
            Some(lease) => idle.push((project, lease)),
            None => return Ok(0),
        }
    }
    let mut collected = 0;
    for (project, lease) in idle {
        let released = lease::with_publication(store, |publication| {
            let mut budget = recovery::Budget::new();
            let registrations = accounting::registrations_recovery(store, &mut budget)?;
            let snapshot = pins::snapshot(publication, store, &registrations, &mut budget)?;
            pins::release_project(
                publication,
                store,
                snapshot,
                project,
                &registrations,
                &mut budget,
            )
        })?;
        if !released {
            continue;
        }
        targets::release(store, project);
        while recover_excess(
            store,
            project,
            &NONE_KEPT,
            u64::MAX,
            &mut recovery::Budget::new(),
        )? {}
        lease.retire();
        collected += 1;
    }
    Ok(collected)
}

/// Retire the requesting project's oldest unrooted unit (action, its bundle,
/// its content when nothing else names it) of the first kind it has more of
/// than `kept` allows, among those published before the sequence `before`.
pub(super) fn recover_excess(
    store: &Path,
    requesting: Digest,
    kept: &[(Kind, usize)],
    before: u64,
    budget: &mut recovery::Budget,
) -> Result<bool, Error> {
    let settled = Settled::of(store, requesting, kept, before)?;
    if cfg!(unix) && SETTLED.with_borrow(|last| last.as_ref() == Some(&settled)) {
        return Ok(false);
    }
    let selected = lease::with_publication(store, |publication| {
        let registrations = accounting::registrations_recovery(store, budget)?;
        let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
        excess(store, &snapshot, &registrations, requesting, kept, before)
    })?;
    let Some(selected) = selected else {
        SETTLED.set(Some(settled));
        return Ok(false);
    };
    let mut evictions = Vec::new();
    for registered in selected
        .iter()
        .filter(|registered| registered.allocation().class == Class::Bundle)
    {
        let Some(eviction) = bundle::prepare_eviction(store, registered.allocation())? else {
            return Ok(false);
        };
        evictions.push((eviction, *registered));
    }
    lease::with_publication(store, |publication| {
        let registrations = accounting::registrations_recovery(store, budget)?;
        let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
        if excess(store, &snapshot, &registrations, requesting, kept, before)?.as_deref()
            != Some(selected.as_ref())
        {
            return Ok(false);
        }
        accounting::begin_eviction(publication, store, &selected, budget)?;
        for (eviction, registered) in evictions {
            budget.bundle()?;
            budget.deletion(registered.allocation().charge)?;
            eviction.retire(publication, store)?;
        }
        retire_allocations(publication, store, &selected, false, budget)?;
        accounting::finish_eviction(publication, store, budget)?;
        Ok(true)
    })
}

/// What a project's kept kinds were when this thread last found none of
/// them in excess: each kind's bound, its count of the project's actions
/// with its newest seal, the sequence the units considered precede, the
/// project's pin ledger, its target records and the pin roots recorded.
/// Only an action of a kept kind published or retired, or a pin or target
/// record bound, released or retired, can put one in excess, so a reservation that finds the same reads no pin
/// (#1843). Off Unix nothing is the same, and every reservation looks.
#[derive(PartialEq)]
struct Settled {
    store: PathBuf,
    project: Digest,
    kinds: Vec<(Kind, usize, usize, u64)>,
    before: u64,
    pins: Option<crate::file_digest::Identity>,
    targets: Option<(i64, i64)>,
    roots: [Option<(i64, i64)>; 4],
}

thread_local! {
    static SETTLED: std::cell::RefCell<Option<Settled>> = const { std::cell::RefCell::new(None) };
}

impl Settled {
    fn of(
        store: &Path,
        project: Digest,
        kept: &[(Kind, usize)],
        before: u64,
    ) -> Result<Self, Error> {
        let registrations = accounting::registered(store)?;
        let kinds = kept
            .iter()
            .map(|(kind, keep)| {
                registrations
                    .iter()
                    .filter(|registered| {
                        registered.allocation().class == Class::Action
                            && registered.allocation().kind == *kind
                            && registered.publisher() == project
                    })
                    .fold(
                        (*kind, *keep, 0, 0),
                        |(kind, keep, count, newest), registered| {
                            (kind, keep, count + 1, newest.max(registered.sequence()))
                        },
                    )
            })
            .collect();
        Ok(Self {
            store: store.to_path_buf(),
            project,
            kinds,
            before,
            pins: pins::ledger_identity(store, project),
            targets: changed(&targets::project_directory(store, project)),
            roots: ["live", "last-good", "prepared", "in-flight"]
                .map(|role| changed(&store.join("pins").join(role))),
        })
    }
}

/// When a directory's entries last changed: a pin root recorded or retired
/// under it changes it.
fn changed(directory: &Path) -> Option<(i64, i64)> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        fs::symlink_metadata(directory)
            .ok()
            .map(|metadata| (metadata.ctime(), metadata.ctime_nsec()))
    }
    #[cfg(not(unix))]
    {
        let _ = directory;
        None
    }
}

fn excess(
    store: &Path,
    snapshot: &pins::lock::Snapshot,
    registrations: &[Registered],
    requesting: Digest,
    kept: &[(Kind, usize)],
    before: u64,
) -> Result<Option<Box<[Registered]>>, Error> {
    let rooted = rooted(store, snapshot);
    for (kind, keep) in kept.iter().copied() {
        if let Some(selected) = kind_excess(
            store,
            &rooted,
            registrations,
            requesting,
            kept,
            (kind, keep),
            before,
        )? {
            return Ok(Some(selected));
        }
    }
    Ok(None)
}

/// Everything a pin holds: a running program's, and each project's roots no
/// process holds now (its Live, LastGood, Prepared and InFlight runners and
/// each target's recorded generation).
fn rooted(store: &Path, snapshot: &pins::lock::Snapshot) -> BTreeSet<Reference> {
    let mut rooted = BTreeSet::new();
    rooted.extend(targets::rooted(store));
    rooted.extend(snapshot.protected().iter().copied());
    for root in snapshot.active() {
        rooted.extend(root.references().iter().copied());
    }
    for root in snapshot.stale() {
        rooted.extend(root.references().iter().copied());
    }
    rooted
}

fn kind_excess(
    store: &Path,
    rooted: &BTreeSet<Reference>,
    registrations: &[Registered],
    requesting: Digest,
    kept: &[(Kind, usize)],
    (kind, keep): (Kind, usize),
    before: u64,
) -> Result<Option<Box<[Registered]>>, Error> {
    let mut actions = registrations
        .iter()
        .copied()
        .filter(|registered| {
            registered.allocation().class == Class::Action
                && registered.allocation().kind == kind
                && registered.publisher() == requesting
                && registered.sequence() < before
                && !rooted.contains(&registered.reference())
        })
        .collect::<Vec<_>>();
    if actions.len() <= keep {
        return Ok(None);
    }
    actions.sort_unstable_by_key(|registered| (registered.sequence(), registered.allocation().key));
    for action in &actions[..actions.len() - keep] {
        let owned_bundle = registrations
            .iter()
            .copied()
            .find(|candidate| action_owns_bundle(*action, *candidate));
        if owned_bundle.is_some_and(|bundle| rooted.contains(&bundle.reference())) {
            continue;
        }
        let mut released = BTreeSet::new();
        released.insert(action.reference());
        if let Some(bundle) = owned_bundle {
            released.insert(bundle.reference());
        }
        let shared = |content: &Registered| {
            registrations.iter().any(|other| {
                other.reference() != action.reference()
                    && other.allocation().class == Class::Action
                    && other.allocation().kind == content.allocation().kind
                    && other.allocation().schema == content.allocation().schema
                    && other.content() == content.content()
            })
        };
        let content = registrations.iter().copied().find(|candidate| {
            candidate.allocation().class == Class::Content
                && candidate.allocation().kind == action.allocation().kind
                && candidate.allocation().schema == action.allocation().schema
                && candidate.content() == action.content()
        });
        if let Some(content) =
            content.filter(|content| !rooted.contains(&content.reference()) && !shared(content))
        {
            released.insert(content.reference());
        }
        if kind == Kind::Runner {
            released.extend(generation(
                store,
                rooted,
                registrations,
                requesting,
                kept,
                action.sequence(),
                Some(*action),
            )?);
        }
        return deletion_plan(&released, rooted, registrations).map(Some);
    }
    Ok(None)
}

/// What a retired runner's generation leaves behind: each of the project's
/// actions published before it that nothing kept reaches through its
/// parents, with its content, and each of the project's older contents no
/// action names. Kept are the pinned, the units of each kind `kept` keeps,
/// whatever was published after the runner and every other project's
/// actions. A content another action still names stays (`deletion_plan`).
/// So a project keeps the generations of its kept runners, and an undo
/// inside them hits every unit (#1358). A sibling of a kept runner that is
/// not one of its parents, such as its overlay, was published after the
/// retired runner, so it stays too. An envelope that does not read keeps
/// the whole generation. Older is published before `before`: the retired
/// runner's sequence, or a bound generation's newest unit when no runner is
/// `retired` ([`recover_unreached`]).
fn generation(
    store: &Path,
    rooted: &BTreeSet<Reference>,
    registrations: &[Registered],
    requesting: Digest,
    kept: &[(Kind, usize)],
    before: u64,
    retired: Option<Registered>,
) -> Result<BTreeSet<Reference>, Error> {
    let retired = |action: &Registered| retired == Some(*action);
    let actions = registrations
        .iter()
        .copied()
        .filter(|registered| registered.allocation().class == Class::Action)
        .map(|registered| {
            let allocation = registered.allocation();
            (
                (allocation.kind, allocation.schema, allocation.key),
                registered,
            )
        })
        .collect::<BTreeMap<_, _>>();
    let older = |registered: &Registered| {
        registered.publisher() == requesting
            && registered.sequence() < before
            && !rooted.contains(&registered.reference())
    };
    let mut reached = BTreeSet::new();
    let mut pending = actions
        .values()
        .copied()
        .filter(|action| {
            !retired(action)
                && (!older(action)
                    || kept
                        .iter()
                        .any(|(kind, keep)| *kind == action.allocation().kind && *keep > 0))
        })
        .collect::<Vec<_>>();
    while let Some(action) = pending.pop() {
        if !reached.insert(action.reference()) {
            continue;
        }
        let allocation = action.allocation();
        let path = store
            .join(super::action_relative(
                allocation.kind,
                ActionKey::from_bytes(allocation.key.as_bytes()),
            ))
            .join("envelope");
        let Ok(envelope) = entry::read_whole(&path).and_then(|bytes| Envelope::decode(&bytes))
        else {
            return Ok(BTreeSet::new());
        };
        pending.extend(
            envelope
                .parent_actions()
                .filter_map(|(kind, schema, parent)| {
                    actions
                        .get(&(kind, schema, Digest::from_bytes(parent.as_bytes())))
                        .copied()
                }),
        );
    }
    let mut released = BTreeSet::new();
    for action in actions.values().copied().filter(|action| {
        !retired(action)
            && older(action)
            && !reached.contains(&action.reference())
            && !registrations
                .iter()
                .any(|bundle| action_owns_bundle(*action, *bundle))
    }) {
        released.insert(action.reference());
        released.extend(
            registrations
                .iter()
                .filter(|content| {
                    content.allocation().class == Class::Content
                        && content.allocation().kind == action.allocation().kind
                        && content.allocation().schema == action.allocation().schema
                        && content.content() == action.content()
                        && !rooted.contains(&content.reference())
                })
                .map(|content| content.reference()),
        );
    }
    released.extend(
        registrations
            .iter()
            .filter(|content| {
                content.allocation().class == Class::Content
                    && older(content)
                    && !actions.values().any(|action| {
                        action.allocation().kind == content.allocation().kind
                            && action.allocation().schema == content.allocation().schema
                            && action.content() == content.content()
                    })
            })
            .map(|content| content.reference()),
    );
    Ok(released)
}

/// The schema each executed kind's current value has. Every bundle is one of
/// these values' executions, and each schema folds in the format versions
/// its key carries, so a bundle of these kinds with another schema is one no
/// current lookup reaches (#577). A runner another generator wrote has the
/// current schema and goes by the bind, idle and size rules (D1179).
fn current_execution(kind: Kind) -> Option<u32> {
    #[cfg(feature = "rustc-driver")]
    use crate::node::Value as _;
    match kind {
        Kind::Runner => Some(crate::runner::EXECUTION_SCHEMA),
        #[cfg(feature = "rustc-driver")]
        Kind::NativeProduct => Some(crate::cargo::resolution::BuildProduct::SCHEMA),
        #[cfg(feature = "rustc-driver")]
        Kind::Resolution => Some(crate::cargo::resolution::owner::EXECUTION_SCHEMA),
        _ => None,
    }
}

/// The schemas each plain kind's current values have. These kinds have no
/// bundle, and each schema folds in the format versions its action key
/// carries, so an action of these kinds with another schema is one no
/// current lookup reaches. An overlay another generator wrote has the
/// current schema and goes by the settle, bind, idle and size rules
/// (D1179). A kind that holds several value types has each one's (#630,
/// #631).
fn current_plain(kind: Kind) -> Option<&'static [u32]> {
    use crate::node::Value as _;
    match kind {
        // The API's cache lives behind the driver; a build without it reads
        // no API entries, so none is current for it.
        #[cfg(feature = "rustc-driver")]
        Kind::Api => Some(&[crate::api::cached::Product::SCHEMA]),
        Kind::Generic => Some(&[crate::classify::cached::Product::SCHEMA]),
        Kind::Facade => Some(&[crate::surface::facade::cached::Product::SCHEMA]),
        Kind::Overlay => Some(&[crate::runner::overlay::SCHEMA]),
        Kind::Profile => Some(&[crate::profile::cached::Product::SCHEMA]),
        Kind::ProfileProof => Some(&[
            crate::profile::demand::cached::Product::SCHEMA,
            crate::profile::demand::cached::GeneratedProduct::SCHEMA,
            // The fixtures' parents and products.
            #[cfg(any(test, feature = "test-fixtures"))]
            u32::MAX,
        ]),
        Kind::Checked => Some(&[
            crate::checked::Product::SCHEMA,
            crate::composition::RESOLVED_SCHEMA,
        ]),
        _ => None,
    }
}

/// An execution's bundle, or a plain entry's action, that an older rawr
/// wrote.
fn unreadable(allocation: Allocation) -> bool {
    match allocation.class {
        Class::Bundle => {
            current_execution(allocation.kind).is_some_and(|schema| schema != allocation.schema)
        }
        Class::Action => current_plain(allocation.kind)
            .is_some_and(|schemas| !schemas.contains(&allocation.schema)),
        Class::Content => false,
    }
}

/// Retire one entry an older rawr wrote, with its action, bundle and content,
/// and forget the pins that name it, since nothing can look it up or run it
/// again. A running program keeps what it holds until it ends (#577, #630).
pub(super) fn recover_unreadable(
    store: &Path,
    budget: &mut recovery::Budget,
) -> Result<bool, Error> {
    // Without an unreadable entry, as almost always, there is nothing to
    // lease: one look at the ledger this thread keeps (#1843).
    if !accounting::registered(store)?
        .iter()
        .any(|registered| unreadable(registered.allocation()))
    {
        return Ok(false);
    }
    let units = lease::with_publication(store, |publication| {
        let registrations = accounting::registrations_recovery(store, budget)?;
        if !registrations
            .iter()
            .any(|registered| unreadable(registered.allocation()))
        {
            return Ok(Vec::new());
        }
        let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
        unreadable_units(&snapshot, &registrations)
    })?;
    for unit in units {
        let mut evictions = Vec::new();
        let mut held = false;
        for registered in unit
            .iter()
            .filter(|registered| registered.allocation().class == Class::Bundle)
        {
            // A process that reads the bundle holds its lease.
            let Some(eviction) = bundle::prepare_eviction(store, registered.allocation())? else {
                held = true;
                break;
            };
            evictions.push((eviction, *registered));
        }
        if held {
            continue;
        }
        let retired = lease::with_publication(store, |publication| {
            let registrations = accounting::registrations_recovery(store, budget)?;
            let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
            if !unreadable_units(&snapshot, &registrations)?.contains(&unit) {
                return Ok(false);
            }
            let released = unit
                .iter()
                .map(|registered| registered.reference())
                .collect::<BTreeSet<_>>();
            if !pins::forget(
                publication,
                store,
                snapshot,
                &released,
                &registrations,
                budget,
            )? {
                return Ok(false);
            }
            accounting::begin_eviction(publication, store, &unit, budget)?;
            for (eviction, registered) in evictions {
                budget.bundle()?;
                budget.deletion(registered.allocation().charge)?;
                eviction.retire(publication, store)?;
            }
            retire_allocations(publication, store, &unit, false, budget)?;
            accounting::finish_eviction(publication, store, budget)?;
            Ok(true)
        })?;
        if retired {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Each unreadable entry's unit, oldest first, that no running program
/// holds. Stale pins don't keep one, since what they name can't run again.
/// Its content goes with it unless another action still names it.
fn unreadable_units(
    snapshot: &pins::lock::Snapshot,
    registrations: &[Registered],
) -> Result<Vec<Box<[Registered]>>, Error> {
    let protected = snapshot
        .protected()
        .iter()
        .copied()
        .collect::<BTreeSet<_>>();
    let mut unreadable = registrations
        .iter()
        .copied()
        .filter(|registered| self::unreadable(registered.allocation()))
        .collect::<Vec<_>>();
    unreadable.sort_unstable_by_key(|registered| {
        (
            registered.sequence(),
            registered.publisher(),
            registered.allocation().class == Class::Bundle,
            registered.allocation().key,
        )
    });
    let mut units = Vec::new();
    for registered in unreadable {
        let (action, bundle) = if registered.allocation().class == Class::Bundle {
            let Some(action) = registrations
                .iter()
                .copied()
                .find(|action| action_owns_bundle(*action, registered))
            else {
                continue;
            };
            (action, Some(registered))
        } else {
            (registered, None)
        };
        if protected.contains(&action.reference())
            || bundle.is_some_and(|bundle| protected.contains(&bundle.reference()))
        {
            continue;
        }
        let mut released = BTreeSet::from([action.reference()]);
        released.extend(bundle.map(|bundle| bundle.reference()));
        let names = |candidate: &Registered, content: &Registered| {
            candidate.allocation().class == Class::Action
                && candidate.allocation().kind == content.allocation().kind
                && candidate.allocation().schema == content.allocation().schema
                && candidate.content() == content.content()
        };
        if let Some(content) = registrations.iter().copied().find(|content| {
            content.allocation().class == Class::Content
                && names(&action, content)
                && !registrations
                    .iter()
                    .any(|other| other.reference() != action.reference() && names(other, content))
        }) {
            released.insert(content.reference());
        }
        units.push(deletion_plan(&released, &protected, registrations)?);
    }
    Ok(units)
}

fn unrooted(
    store: &Path,
    snapshot: &pins::lock::Snapshot,
    registrations: &[Registered],
) -> Result<Option<Box<[Registered]>>, Error> {
    let rooted = rooted(store, snapshot);

    let mut actions = registrations
        .iter()
        .copied()
        .filter(|registered| {
            registered.allocation().class == Class::Action
                && !rooted.contains(&registered.reference())
        })
        .collect::<Vec<_>>();
    actions.sort_unstable_by_key(|registered| {
        (
            registered.sequence(),
            registered.publisher(),
            registered.allocation().kind,
            registered.allocation().key,
        )
    });
    for action in actions {
        let owned_bundle = registrations
            .iter()
            .copied()
            .find(|candidate| action_owns_bundle(action, *candidate));
        if owned_bundle.is_some_and(|bundle| rooted.contains(&bundle.reference())) {
            continue;
        }
        let mut released = BTreeSet::new();
        released.insert(action.reference());
        if let Some(bundle) = owned_bundle {
            released.insert(bundle.reference());
        }
        let content = registrations.iter().copied().find(|candidate| {
            candidate.allocation().class == Class::Content
                && candidate.allocation().kind == action.allocation().kind
                && candidate.allocation().schema == action.allocation().schema
                && candidate.content() == action.content()
        });
        if let Some(content) = content.filter(|content| !rooted.contains(&content.reference())) {
            released.insert(content.reference());
        }
        return deletion_plan(&released, &rooted, registrations).map(Some);
    }

    let mut contents = registrations
        .iter()
        .copied()
        .filter(|registered| {
            registered.allocation().class == Class::Content
                && !rooted.contains(&registered.reference())
                && !registrations.iter().any(|action| {
                    action.allocation().class == Class::Action
                        && action.allocation().kind == registered.allocation().kind
                        && action.allocation().schema == registered.allocation().schema
                        && action.content() == registered.content()
                })
        })
        .collect::<Vec<_>>();
    contents.sort_unstable_by_key(|registered| {
        (
            registered.sequence(),
            registered.publisher(),
            registered.allocation().kind,
            registered.allocation().key,
        )
    });
    Ok(contents
        .into_iter()
        .next()
        .map(|content| vec![content].into_boxed_slice()))
}

fn recover_interrupted(store: &Path, budget: &mut recovery::Budget) -> Result<bool, Error> {
    let (recovered_temporary, interrupted) = lease::with_publication(store, |publication| {
        let recovered = recovery::recover_temporaries(publication, store, budget)?;
        Ok((recovered, interrupted(store, budget)?))
    })?;
    let Some(interrupted) = interrupted else {
        return Ok(recovered_temporary);
    };
    let mut evictions = Vec::new();
    for registered in interrupted
        .allocations
        .iter()
        .filter(|registered| registered.allocation().class == Class::Bundle)
    {
        if let Some(eviction) = bundle::prepare_recovery_eviction(store, registered.allocation())? {
            evictions.push((eviction, *registered));
        }
    }
    lease::with_publication(store, |publication| {
        if self::interrupted(store, budget)? != Some(interrupted.clone()) {
            return Err(Error::CleanupRequired(
                "an interrupted typed store eviction changed during recovery",
            ));
        }
        for (eviction, registered) in evictions {
            eviction
                .into_repair(registered.allocation(), budget)?
                .retire(publication, store, budget)?;
        }
        retire_allocations(publication, store, &interrupted.allocations, true, budget)?;
        accounting::finish_eviction(publication, store, budget)?;
        Ok(true)
    })
}

fn interrupted(store: &Path, budget: &mut recovery::Budget) -> Result<Option<Interrupted>, Error> {
    let pending = accounting::pending_eviction_recovery(store, budget)?;
    if pending.is_empty() {
        return Ok(None);
    }
    Ok(Some(Interrupted {
        allocations: pending,
    }))
}

#[cfg(test)]
pub(super) fn interrupt_oldest(store: &Path, requesting: Digest) -> Result<(), Error> {
    let mut budget = recovery::Budget::new();
    if recover_interrupted(store, &mut budget)? {
        return Err(Error::State(
            "the eviction interruption fixture found earlier recovery work",
        ));
    }
    let candidate = lease::with_publication(store, |publication| {
        current_candidates(publication, store, requesting, false, false, &mut budget)
    })?
    .into_iter()
    .find(|candidate| candidate.physical)
    .ok_or(Error::State(
        "the eviction interruption fixture found no physical runner root",
    ))?;
    let mut bundles = Vec::new();
    for registered in candidate
        .allocations
        .iter()
        .filter(|registered| registered.allocation().class == Class::Bundle)
    {
        bundles.push(
            bundle::prepare_eviction(store, registered.allocation())?.ok_or(Error::State(
                "the eviction interruption fixture bundle is pinned",
            ))?,
        );
    }
    lease::with_publication(store, |publication| {
        let registrations = accounting::registrations_recovery(store, &mut budget)?;
        let snapshot = pins::snapshot(publication, store, &registrations, &mut budget)?;
        if !candidates(&snapshot, &registrations, requesting, false, false)?.contains(&candidate) {
            return Err(Error::State(
                "the eviction interruption fixture selection changed",
            ));
        }
        if !pins::retire_project_runner(
            publication,
            store,
            snapshot,
            candidate.project,
            candidate.runner,
            &registrations,
            &mut budget,
        )? {
            return Err(Error::State(
                "the eviction interruption fixture changed runner reachability",
            ));
        }
        accounting::begin_eviction(publication, store, &candidate.allocations, &mut budget)
    })
}

#[cfg(test)]
pub(super) fn interrupt_after_staging_action(
    store: &Path,
    requesting: Digest,
) -> Result<PathBuf, Error> {
    interrupt_oldest(store, requesting)?;
    let mut budget = recovery::Budget::new();
    lease::with_publication(store, |publication| {
        let interrupted = interrupted(store, &mut budget)?.ok_or(Error::State(
            "the staged interruption fixture lost its eviction journal",
        ))?;
        let action = interrupted
            .allocations
            .iter()
            .find(|registered| registered.allocation().class == Class::Action)
            .ok_or(Error::State(
                "the staged interruption fixture found no action allocation",
            ))?
            .allocation();
        let target = store
            .join("actions")
            .join(action.kind.directory())
            .join(crate::node::STORAGE_DIRECTORY)
            .join(action.key.directory());
        entry::stage_retirement(publication, store, &target)
    })
}

#[cfg(test)]
pub(super) fn interrupt_after_thawing_bundle_root(
    store: &Path,
    requesting: Digest,
) -> Result<PathBuf, Error> {
    interrupt_oldest(store, requesting)?;
    let mut budget = recovery::Budget::new();
    let interrupted = interrupted(store, &mut budget)?.ok_or(Error::State(
        "the bundle-root interruption fixture lost its eviction journal",
    ))?;
    let registered = interrupted
        .allocations
        .iter()
        .find(|registered| registered.allocation().class == Class::Bundle)
        .ok_or(Error::State(
            "the bundle-root interruption fixture found no bundle allocation",
        ))?;
    let eviction = bundle::prepare_recovery_eviction(store, registered.allocation())?.ok_or(
        Error::State("the bundle-root interruption fixture bundle is pinned"),
    )?;
    lease::with_publication(store, |publication| {
        eviction.interrupt_after_root_thaw(publication, store)
    })
}

fn current_candidates(
    publication: &lease::Publication<'_>,
    store: &Path,
    requesting: Digest,
    local_only: bool,
    keep_roots: bool,
    budget: &mut recovery::Budget,
) -> Result<Vec<Candidate>, Error> {
    let registrations = accounting::registrations_recovery(store, budget)?;
    let snapshot = pins::snapshot(publication, store, &registrations, budget)?;
    candidates(
        &snapshot,
        &registrations,
        requesting,
        local_only,
        keep_roots,
    )
}

fn candidates(
    snapshot: &pins::lock::Snapshot,
    registrations: &[Registered],
    requesting: Digest,
    local_only: bool,
    keep_roots: bool,
) -> Result<Vec<Candidate>, Error> {
    let mut bundles = BTreeMap::new();
    let mut contents = BTreeMap::new();
    for registered in registrations.iter().copied().filter(|registered| {
        let allocation = registered.allocation();
        allocation.class == Class::Bundle && allocation.kind == Kind::Runner
    }) {
        if bundles
            .insert((registered.sequence(), registered.publisher()), registered)
            .is_some()
        {
            return Err(Error::CleanupRequired(
                "a registered runner root duplicated its whole-bundle unit",
            ));
        }
    }
    for registered in registrations.iter().copied() {
        let allocation = registered.allocation();
        let key = (allocation.kind, allocation.schema, registered.content());
        match allocation.class {
            Class::Action => {}
            Class::Content => {
                if contents.insert(key, registered).is_some() {
                    return Err(Error::CleanupRequired(
                        "a registered content allocation resolved ambiguously",
                    ));
                }
            }
            Class::Bundle => {}
        }
    }
    let mut stale_projects = BTreeMap::<Reference, Vec<Digest>>::new();
    for stale in snapshot.stale() {
        for reference in stale.references() {
            stale_projects
                .entry(*reference)
                .or_default()
                .push(stale.project());
        }
    }
    for projects in stale_projects.values_mut() {
        projects.sort_unstable();
        projects.dedup();
    }
    let mut active = BTreeSet::new();
    for root in snapshot.active() {
        for reference in root.references() {
            if reference.is_runner_root() {
                active.insert((root.project(), *reference));
            }
        }
    }
    // Size targets keep each project's Live and LastGood runners even while no
    // process holds them; only `rawr cache clean` releases those too.
    for stale in snapshot.stale().iter().filter(|stale| {
        keep_roots && matches!(stale.role(), pins::Role::Live | pins::Role::LastGood)
    }) {
        for reference in stale.references() {
            if reference.is_runner_root() {
                active.insert((stale.project(), *reference));
            }
        }
    }
    let mut candidates = Vec::new();
    for action in registrations.iter().copied().filter(|registered| {
        let allocation = registered.allocation();
        allocation.class == Class::Action && allocation.kind == Kind::Runner
    }) {
        let runner = action.reference();
        let bundle = *bundles
            .get(&(action.sequence(), action.publisher()))
            .ok_or(Error::CleanupRequired(
                "a registered runner root changed its whole-bundle unit",
            ))?;
        if bundle.content() != action.content()
            || bundle.allocation().key != action.content()
            || bundle.allocation().schema != action.allocation().schema
        {
            return Err(Error::CleanupRequired(
                "a registered runner root changed its bundle content",
            ));
        }
        let content_key = (
            action.allocation().kind,
            action.allocation().schema,
            action.content(),
        );
        let content = *contents.get(&content_key).ok_or(Error::CleanupRequired(
            "a registered runner root lost its content allocation",
        ))?;
        let mut projects = stale_projects.get(&runner).cloned().unwrap_or_default();
        if projects.is_empty() {
            projects.push(action.publisher());
        }
        for project in projects {
            if local_only && project != requesting {
                continue;
            }
            if active.contains(&(project, runner)) {
                continue;
            }
            let mut released = BTreeSet::new();
            let mut remaining = BTreeSet::new();
            remaining.extend(snapshot.protected().iter().copied());
            for stale in snapshot.stale() {
                if stale.project() == project && stale.references().binary_search(&runner).is_ok() {
                    released.extend(stale.references().iter().copied());
                } else {
                    remaining.extend(stale.references().iter().copied());
                }
            }
            // Size targets delete only the whole runner unit: closure members
            // may still back values this process holds without a pin.
            if released.is_empty() || keep_roots {
                released = BTreeSet::from([runner, bundle.reference(), content.reference()]);
            }
            let physical = !remaining.contains(&runner);
            if !local_only && project != requesting && !physical {
                continue;
            }
            let allocations = if physical {
                deletion_plan(&released, &remaining, registrations)?
            } else {
                Box::new([])
            };
            if physical && (!allocations.contains(&action) || !allocations.contains(&bundle)) {
                return Err(Error::CleanupRequired(
                    "a released runner root lost its whole immutable unit",
                ));
            }
            candidates.push(Candidate {
                project,
                runner,
                action,
                physical,
                allocations,
            });
        }
    }
    candidates.sort_unstable_by_key(|candidate| {
        (
            candidate.project != requesting,
            candidate.action.sequence(),
            candidate.project,
            candidate.action.allocation().key,
        )
    });
    candidates.dedup_by_key(|candidate| (candidate.project, candidate.runner));
    Ok(candidates)
}

fn deletion_plan(
    released: &BTreeSet<Reference>,
    remaining: &BTreeSet<Reference>,
    registrations: &[Registered],
) -> Result<Box<[Registered]>, Error> {
    let by_reference = registrations
        .iter()
        .copied()
        .map(|registered| (registered.reference(), registered))
        .collect::<BTreeMap<_, _>>();
    let eligible = released
        .difference(remaining)
        .copied()
        .collect::<BTreeSet<_>>();
    let mut actions = BTreeSet::new();
    let mut selected = Vec::new();
    selected
        .try_reserve_exact(eligible.len())
        .map_err(|_| Error::Allocation)?;
    for reference in &eligible {
        let registered = *by_reference.get(reference).ok_or(Error::CleanupRequired(
            "a released closure allocation left the installation registry",
        ))?;
        if registered.allocation().class == Class::Action {
            actions.insert(*reference);
            selected.push(registered);
        }
    }
    for reference in &actions {
        let action = by_reference[reference];
        if let Some(bundle) = registrations
            .iter()
            .copied()
            .find(|bundle| action_owns_bundle(action, *bundle))
        {
            if !eligible.contains(&bundle.reference()) {
                return Err(Error::CleanupRequired(
                    "a released closure split an action from its immutable bundle",
                ));
            }
            selected.push(bundle);
        }
    }
    for reference in &eligible {
        let registered = by_reference[reference];
        match registered.allocation().class {
            Class::Action => {}
            Class::Bundle => {
                if !selected.contains(&registered) {
                    return Err(Error::CleanupRequired(
                        "a released closure split an immutable bundle from its action",
                    ));
                }
            }
            Class::Content => {
                let retained_action = registrations.iter().any(|action| {
                    action.allocation().class == Class::Action
                        && action.allocation().kind == registered.allocation().kind
                        && action.allocation().schema == registered.allocation().schema
                        && action.content() == registered.content()
                        && !actions.contains(&action.reference())
                });
                if !retained_action {
                    selected.push(registered);
                }
            }
        }
    }
    selected.sort_unstable_by_key(|registered| registered.reference());
    selected.dedup();
    if selected.is_empty() || selected.len() > released.len() {
        return Err(Error::CleanupRequired(
            "a released closure produced an invalid physical deletion plan",
        ));
    }
    Ok(selected.into_boxed_slice())
}

fn action_owns_bundle(action: Registered, bundle: Registered) -> bool {
    action.allocation().class == Class::Action
        && bundle.allocation().class == Class::Bundle
        && action.allocation().kind == bundle.allocation().kind
        && action.allocation().schema == bundle.allocation().schema
        && action.sequence() == bundle.sequence()
        && action.publisher() == bundle.publisher()
        && action.content() == bundle.content()
        && bundle.allocation().key == action.content()
}

fn retire_allocations(
    publication: &lease::Publication<'_>,
    store: &Path,
    allocations: &[Registered],
    allow_missing: bool,
    budget: &mut recovery::Budget,
) -> Result<(), Error> {
    for registered in allocations
        .iter()
        .filter(|registered| registered.allocation().class == Class::Action)
    {
        retire_action(
            publication,
            store,
            registered.allocation(),
            allow_missing,
            budget,
        )?;
    }
    for registered in allocations
        .iter()
        .filter(|registered| registered.allocation().class == Class::Content)
    {
        retire_content(
            publication,
            store,
            registered.allocation(),
            allow_missing,
            budget,
        )?;
    }
    // A part goes with the last manifest that named it.
    if allocations.iter().any(|registered| {
        let allocation = registered.allocation();
        super::parts::named_by(allocation.class, allocation.kind)
    }) {
        super::parts::collect(publication, store)?;
    }
    Ok(())
}

fn retire_action(
    publication: &lease::Publication<'_>,
    store: &Path,
    allocation: Allocation,
    allow_missing: bool,
    budget: &mut recovery::Budget,
) -> Result<(), Error> {
    if allocation.class != Class::Action {
        return Err(Error::State("typed store eviction requires one action"));
    }
    let relative = PathBuf::from("actions")
        .join(allocation.kind.directory())
        .join(crate::node::STORAGE_DIRECTORY)
        .join(allocation.key.directory());
    let Some(directory) = entry::existing_directory(store, &relative)? else {
        return if allow_missing {
            index::retire_action(
                publication,
                store,
                allocation.kind,
                ActionKey::from_bytes(allocation.key.as_bytes()),
            )
        } else {
            Err(Error::CleanupRequired(
                "a registered action is missing during eviction",
            ))
        };
    };
    let mut names = allocation_names(&directory, "read typed store action during eviction")?;
    names.sort_unstable();
    if names != ["allocation", "envelope"] {
        return Err(Error::CleanupRequired(
            "a typed store action changed shape during eviction",
        ));
    }
    let envelope_path = directory.join("envelope");
    let bytes = entry::read_whole(&envelope_path)?;
    let envelope = Envelope::decode(&bytes)?;
    if envelope.kind != allocation.kind
        || envelope.output_schema != allocation.schema
        || Digest::from_bytes(envelope.action.as_bytes()) != allocation.key
    {
        return Err(Error::CleanupRequired(
            "a typed store action envelope changed identity during eviction",
        ));
    }
    let record = accounting::Record::read(&directory)?;
    if record.allocation() != allocation {
        return Err(Error::CleanupRequired(
            "a typed store action allocation changed during eviction",
        ));
    }
    let metadata = fs::metadata(&envelope_path).map_err(|source| Error::Io {
        operation: "inspect typed store action during eviction",
        path: envelope_path,
        source,
    })?;
    record.validate(
        Class::Action,
        allocation.kind,
        allocation.schema,
        allocation.key,
        &bytes,
        &metadata,
    )?;
    budget.deletion(allocation.charge)?;
    let temporary = entry::stage_retirement(publication, store, &directory)?;
    fs::remove_dir_all(&temporary).map_err(|source| Error::Io {
        operation: "remove whole typed store action during eviction",
        path: temporary.clone(),
        source,
    })?;
    entry::push_directory(temporary.parent().ok_or(Error::State(
        "typed store action has no temporary directory",
    ))?)?;
    index::retire_action(
        publication,
        store,
        allocation.kind,
        ActionKey::from_bytes(allocation.key.as_bytes()),
    )
}

fn retire_content(
    publication: &lease::Publication<'_>,
    store: &Path,
    allocation: Allocation,
    allow_missing: bool,
    budget: &mut recovery::Budget,
) -> Result<(), Error> {
    if allocation.class != Class::Content {
        return Err(Error::State(
            "typed store eviction requires one content allocation",
        ));
    }
    let relative = PathBuf::from("content")
        .join(allocation.kind.directory())
        .join(format!("{:08x}", allocation.schema))
        .join(allocation.key.directory());
    let Some(directory) = entry::existing_directory(store, &relative)? else {
        return if allow_missing {
            Ok(())
        } else {
            Err(Error::CleanupRequired(
                "a registered content allocation is missing during eviction",
            ))
        };
    };
    let mut names = allocation_names(&directory, "read typed store content during eviction")?;
    names.sort_unstable();
    if names != ["allocation", "payload"] {
        return Err(Error::CleanupRequired(
            "a typed store content allocation changed shape during eviction",
        ));
    }
    let payload = directory.join("payload");
    let metadata = fs::symlink_metadata(&payload).map_err(|source| Error::Io {
        operation: "inspect typed store content during eviction",
        path: payload.clone(),
        source,
    })?;
    if metadata.file_type().is_symlink() || !metadata.is_file() || hard_linked(&metadata) {
        return Err(Error::Shape(payload));
    }
    let record = accounting::Record::read(&directory)?;
    if record.allocation() != allocation {
        return Err(Error::CleanupRequired(
            "a typed store content allocation changed identity during eviction",
        ));
    }
    budget.deletion(allocation.charge)?;
    let temporary = entry::stage_retirement(publication, store, &directory)?;
    fs::remove_dir_all(&temporary).map_err(|source| Error::Io {
        operation: "remove whole typed store content during eviction",
        path: temporary.clone(),
        source,
    })?;
    entry::push_directory(temporary.parent().ok_or(Error::State(
        "typed store content has no temporary directory",
    ))?)
}

fn allocation_names(
    directory: &Path,
    operation: &'static str,
) -> Result<Vec<std::ffi::OsString>, Error> {
    let entries = fs::read_dir(directory).map_err(|source| Error::Io {
        operation,
        path: directory.to_path_buf(),
        source,
    })?;
    let mut names = Vec::new();
    names.try_reserve_exact(2).map_err(|_| Error::Allocation)?;
    for entry in entries {
        if names.len() == 2 {
            return Err(Error::CleanupRequired(
                "typed store eviction allocation exceeded its bounded member shape",
            ));
        }
        names.push(
            entry
                .map_err(|source| Error::Io {
                    operation,
                    path: directory.to_path_buf(),
                    source,
                })?
                .file_name(),
        );
    }
    Ok(names)
}

#[cfg(unix)]
fn hard_linked(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt as _;

    metadata.nlink() != 1
}

#[cfg(not(unix))]
fn hard_linked(_metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests;
