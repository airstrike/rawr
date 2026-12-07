//! The native form of the crate code a save ran from source (D1147.1,
//! D1148.3, D1152.7 step 9), built on a lane of its own beside the
//! owner's save loop.
//!
//! A save whose runner ran crate instances from source that its build
//! doesn't hold takes effect interpreted, with state kept. Its owner then
//! owes those instances' native form. A thread of their own prepares it,
//! as a first start would hold them natively, with its own Cargo lane and
//! its own kept state, and builds a piece of what that build adds against
//! the runner's floor (D1149). Its check reads the program items' records
//! of those instances as absent, and the records file stays as it is
//! while the build runs, so the saves the owner takes meanwhile read it
//! whole. The owner offers the piece to the runner, compiles the program
//! once more against the piece's surface and commits it, and only then
//! forgets those records: the growth is their only writer. The runner
//! admits that generation once no value of the instances it moves to
//! native code lives.
//!
//! A build serves the revision it started at. A newer save supersedes
//! it: what it owed is owed again, and a build for the program as that
//! save left it starts once the save is settled. The owner never waits
//! for a build; it takes a finished one at its next wake.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Instant;

use rawr_import::runner::{Generated, Manifest};

/// Crate instances, as the records of what runs from source name them
/// (`rawr_package::records::recorded`).
pub(super) type Seeds = BTreeSet<Box<str>>;

/// The owner's growth of its runner by native code: the instances it ran
/// from source that no growth served yet, the build in flight, and those
/// a growth served.
pub(super) struct Growth {
    /// The instances the runner's build holds natively, or a growth
    /// already tried.
    served: Seeds,
    /// The instances owed a native form that no build serves yet.
    owed: Seeds,
    building: Option<Building>,
}

/// A native build in flight: preparing on its own thread, or building
/// its piece on another once the owner sealed what it rendered.
struct Building {
    seeds: Seeds,
    superseded: Arc<AtomicBool>,
    began: Instant,
    stage: Stage,
}

enum Stage {
    /// The program's build is prepared and rendered beside the owner.
    Preparing(mpsc::Receiver<Result<Prepared, Box<str>>>),
    /// The owner sealed the build's manifest, whose piece builds beside it.
    Piecing {
        manifest: Box<Manifest<Generated, rawr_package::import::Brand>>,
        commit: Commit,
        done: mpsc::Receiver<Result<(PathBuf, PieceBase), Box<str>>>,
    },
    /// A step ended, which the owner is taking.
    Ended,
}

/// A build's step that ended.
enum Ended {
    Failed(Box<str>),
    Prepared(Box<Prepared>),
    Pieced {
        manifest: Box<Manifest<Generated, rawr_package::import::Brand>>,
        commit: Commit,
        piece: PathBuf,
        base: PieceBase,
    },
}

type PieceBase = rawr_import::process::runner::PieceBase;

/// What a build's thread prepared: the program's build request with its
/// sources rendered ahead, and what the owner commits it with.
struct Prepared {
    request: rawr_import::bridge::GenerationRequestKey<rawr_package::import::Brand>,
    rendered: rawr_import::bridge::RenderedAhead,
    base: PieceBase,
    pieces: PathBuf,
    commit: Commit,
}

/// What the owner commits a grown build with.
struct Commit {
    snapshot: rawr_import_model::supervisor::snapshot::Bytes,
    observation: Box<[u8]>,
    project: PathBuf,
    record: Option<Vec<u8>>,
    demand: Vec<rawr_import_model::crate_demand::Demanded>,
}

/// What a build needs that it takes from the owner as it starts.
pub(super) struct Start<'a> {
    pub(super) profile: &'a dyn crate::Profile,
    pub(super) target: &'a Path,
    pub(super) root: &'a Path,
    pub(super) waker: rawr_watch::Waker,
}

impl Growth {
    /// The growth of a runner whose start ran `recorded` from source: a
    /// start's own reach is served, since its build was prepared for it.
    pub(super) fn new(recorded: Seeds) -> Self {
        Self {
            served: recorded,
            owed: Seeds::new(),
            building: None,
        }
    }

    /// A save started: a build in flight serves an older revision, so it
    /// is superseded, and what it served is owed again.
    pub(super) fn saved(&mut self) {
        if let Some(building) = self.building.take() {
            building.superseded.store(true, Ordering::Relaxed);
            self.owed.extend(building.seeds);
        }
    }

    /// A save took effect with `recorded` run from source: each instance
    /// no growth served yet is owed its native form.
    pub(super) fn swapped(&mut self, recorded: Seeds) {
        let fresh = recorded
            .into_iter()
            .filter(|seed| !self.served.contains(seed))
            .collect::<Vec<_>>();
        self.owed.extend(fresh);
    }

    /// The instances a build starting now serves, taken from those owed,
    /// when none is in flight.
    fn take_owed(&mut self) -> Option<Seeds> {
        (self.building.is_none() && !self.owed.is_empty()).then(|| std::mem::take(&mut self.owed))
    }

    /// Whether a build is in flight.
    #[cfg(test)]
    const fn building(&self) -> bool {
        self.building.is_some()
    }

    /// Start a build of what is owed on its own thread, when nothing is in
    /// flight: it prepares at the lane's next revision, from the running
    /// runner's piece base, and wakes the owner when it ends.
    pub(super) fn start(&mut self, lane: &mut super::Lane, start: Start<'_>) {
        let Some(seeds) = self.take_owed() else {
            return;
        };
        let inputs = lane
            .revision()
            .map_err(|error| error.to_string())
            .and_then(|revision| {
                let base = lane.piece_base().map_err(|error| error.to_string())?;
                Ok((revision, base))
            });
        let (revision, base) = match inputs {
            Ok(inputs) => inputs,
            Err(reason) => return self.unserved(seeds, &reason),
        };
        if rawr_cli::cells::verbose() {
            rawr_import::process::say(format_args!(
                "rawr: the program runs {} crate instances from source the runner's build doesn't \
                 hold; their native form builds beside it",
                seeds.len()
            ));
        }
        let superseded = Arc::new(AtomicBool::new(false));
        let job = Job {
            profile: start.profile.detached(),
            target: start.target.to_path_buf(),
            root: start.root.to_path_buf(),
            seeds: seeds.clone(),
            revision,
            base,
            superseded: Arc::clone(&superseded),
        };
        match beside(start.waker, move || job.run()) {
            Ok(done) => {
                self.building = Some(Building {
                    seeds,
                    superseded,
                    began: Instant::now(),
                    stage: Stage::Preparing(done),
                });
            }
            Err(error) => self.unserved(seeds, &error),
        }
    }

    /// Take a build's step that ended, when one did. A prepared build is
    /// sealed here and its piece builds beside the owner; a built piece
    /// grows the runner, the program compiles against its surface and is
    /// committed, and the records of the instances it serves, which now
    /// run natively, are forgotten. `true` when the runner grew. A step
    /// still running is left to run: the owner never waits for one.
    pub(super) fn finish(
        &mut self,
        lane: &mut super::Lane,
        root: &Path,
        kept: &mut crate::Kept,
        waker: &rawr_watch::Waker,
    ) -> bool {
        let Some((mut building, ended)) = self.ended() else {
            return false;
        };
        match ended {
            Ended::Failed(reason) => self.unserved(building.seeds, &reason),
            Ended::Prepared(prepared) => match piecing(*prepared, &building.superseded, waker) {
                Ok(stage) => {
                    building.stage = stage;
                    self.building = Some(building);
                }
                Err(reason) => self.unserved(building.seeds, &reason),
            },
            Ended::Pieced {
                manifest,
                commit,
                piece,
                base,
            } => match commit.grow(lane, kept, *manifest, &base, piece) {
                Ok(()) => {
                    self.grew(root, building);
                    return true;
                }
                Err(reason) => self.unserved(building.seeds, &reason),
            },
        }
        false
    }

    /// The build in flight and the step of it that ended, when one did,
    /// taken from the growth. A step still running stays.
    fn ended(&mut self) -> Option<(Building, Ended)> {
        let mut building = self.building.take()?;
        let ended = match std::mem::replace(&mut building.stage, Stage::Ended) {
            Stage::Preparing(done) => match done.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    building.stage = Stage::Preparing(done);
                    self.building = Some(building);
                    return None;
                }
                Err(mpsc::TryRecvError::Disconnected) => Ended::Failed("its thread ended".into()),
                Ok(Err(reason)) => Ended::Failed(reason),
                Ok(Ok(prepared)) => Ended::Prepared(Box::new(prepared)),
            },
            Stage::Piecing {
                manifest,
                commit,
                done,
            } => match done.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    building.stage = Stage::Piecing {
                        manifest,
                        commit,
                        done,
                    };
                    self.building = Some(building);
                    return None;
                }
                Err(mpsc::TryRecvError::Disconnected) => Ended::Failed("its thread ended".into()),
                Ok(Err(reason)) => Ended::Failed(reason),
                Ok(Ok((piece, base))) => Ended::Pieced {
                    manifest,
                    commit,
                    piece,
                    base,
                },
            },
            Stage::Ended => Ended::Failed("its step was taken already".into()),
        };
        // A step ended: the stage it left is replaced by the caller.
        building.stage = Stage::Ended;
        Some((building, ended))
    }

    /// The runner grew by `building`'s native form: forget the records of
    /// the instances it serves, which run natively now.
    fn grew(&mut self, root: &Path, building: Building) {
        if let Err(error) = rawr_package::records::forget(root, &building.seeds) {
            rawr_import::process::say(format_args!(
                "{}: the records of what ran from source weren't updated: {error}",
                rawr_cli::color::label(rawr_cli::color::Level::Warning)
            ));
        }
        if rawr_cli::cells::verbose() {
            rawr_import::process::say(format_args!(
                "rawr: the native form of {} crate instances is offered to the program, {:.1} s \
                 after its build began",
                building.seeds.len(),
                building.began.elapsed().as_secs_f64()
            ));
        }
        self.served.extend(building.seeds);
    }

    /// `seeds` get no native form, for `reason`: they run from source, and
    /// a later save that runs them from source owes nothing for them.
    fn unserved(&mut self, seeds: Seeds, reason: &dyn std::fmt::Display) {
        self.served.extend(seeds);
        if rawr_cli::cells::verbose() {
            rawr_import::process::say(format_args!(
                "rawr: their native form isn't grown, so they run from source: {reason}"
            ));
        }
    }
}

/// Run `work` on a thread of its own, which wakes the owner through
/// `waker` when it ends: its result comes on the receiver. The thread
/// yields to a save ([`yielding`]).
fn beside<T: Send + 'static>(
    waker: rawr_watch::Waker,
    work: impl FnOnce() -> Result<T, Box<str>> + Send + 'static,
) -> std::io::Result<mpsc::Receiver<Result<T, Box<str>>>> {
    let (sender, done) = mpsc::channel();
    std::thread::Builder::new()
        .name("rawr-native-form".into())
        .spawn(move || {
            yielding::lower();
            // The owner may have superseded it, and dropped the receiver.
            let _ = sender.send(work());
            waker.wake();
        })?;
    Ok(done)
}

/// Seal a prepared build's manifest from what its thread rendered, and
/// build its piece beside the owner.
fn piecing(
    prepared: Prepared,
    superseded: &Arc<AtomicBool>,
    waker: &rawr_watch::Waker,
) -> Result<Stage, Box<str>> {
    let text = |error: &dyn std::fmt::Display| Box::<str>::from(error.to_string());
    let Prepared {
        request,
        rendered,
        base,
        pieces,
        mut commit,
    } = prepared;
    commit.record = request.kept().ok();
    let manifest = request
        .generate_rendered(rawr_import_generate::generator(), rendered)
        .map_err(|error| text(&error))?;
    let next = PieceBase::next(&manifest).map_err(|error| text(&error))?;
    let superseded = Arc::clone(superseded);
    let done = beside(waker.clone(), move || {
        if superseded.load(Ordering::Relaxed) {
            return Err("a newer save superseded it".into());
        }
        let piece = base
            .build_next(&next, &pieces)
            .map_err(|error| text(&error))?;
        Ok((piece, base))
    })
    .map_err(|error| text(&error))?;
    Ok(Stage::Piecing {
        manifest: Box::new(manifest),
        commit,
        done,
    })
}

impl Commit {
    /// Grow the runner by `piece`, built from `base`, to `manifest`, compile
    /// the program against the piece's surface and commit the generation
    /// that compile makes.
    fn grow(
        self,
        lane: &mut super::Lane,
        kept: &mut crate::Kept,
        manifest: Manifest<Generated, rawr_package::import::Brand>,
        base: &PieceBase,
        piece: PathBuf,
    ) -> Result<(), Box<str>> {
        let text = |error: &dyn std::fmt::Display| Box::<str>::from(error.to_string());
        lane.grow_by(&manifest, base, piece)
            .map_err(|error| text(&error))?;
        if rawr_cli::cells::verbose() {
            rawr_import::process::say(format_args!("rawr: a piece grew the runner"));
        }
        let started = lane
            .begin_compile()
            .map_err(|error| text(&error))?
            .ok_or("the runner takes no compile now")?;
        let prepared = lane
            .prepare_grown_compile(started, manifest, self.snapshot, &self.observation)
            .map_err(|ungrown| text(&ungrown.error))?;
        lane.revalidate_compile(prepared)
            .and_then(|prepared| lane.commit_compile(prepared))
            .map_err(|error| text(&error))?;
        // The next cold start builds them into its floor.
        if let Some(record) = &self.record {
            crate::runner_demand::store(&self.project, record, &self.demand);
            kept.run_on(record);
        }
        Ok(())
    }
}

/// A build's own inputs, which it prepares with on its own thread.
struct Job {
    profile: Box<dyn crate::Profile + Send>,
    target: PathBuf,
    root: PathBuf,
    seeds: Seeds,
    revision: rawr_import_model::supervisor::Revision,
    base: PieceBase,
    superseded: Arc<AtomicBool>,
}

impl Job {
    /// Prepare the program's build with the records of its seeds read as
    /// absent, on its own Cargo lane and kept state, and render its
    /// sources. A newer save ends it between steps.
    fn run(self) -> Result<Prepared, Box<str>> {
        let text = |error: &dyn std::fmt::Display| Box::<str>::from(error.to_string());
        let superseded = || {
            if self.superseded.load(Ordering::Relaxed) {
                Err(Box::<str>::from("a newer save superseded it"))
            } else {
                Ok(())
            }
        };
        let pieces = pieces(&self.root)?;
        let mut kept = crate::Kept::default();
        let mut cargo = rawr_import::cargo::Lane::new();
        // Each of the preparation's phases ends it once a newer save
        // supersedes it.
        let prepared = crate::superseded::within(&self.superseded, || {
            rawr_package::records::setting_aside(&self.seeds, || {
                let target = rawr_resolve::project::Target::discover(&self.target, kept.cargo())
                    .map_err(|error| text(&error))?;
                let scope = rawr_import::supervisor::snapshot::attempt::Scope::begin();
                self.profile
                    .prepare(
                        &target,
                        None,
                        self.revision,
                        &scope,
                        &mut cargo,
                        Some(&mut kept),
                    )
                    .map_err(|error| text(&error))
            })
        })?;
        superseded()?;
        let demand = prepared.demand().to_vec();
        let (request, snapshot, project, inputs) = prepared.into_parts();
        let observation = inputs.encode_observation().map_err(|error| text(&error))?;
        let rendered = request
            .render(rawr_import_generate::generator())
            .map_err(|error| text(&error))?;
        superseded()?;
        Ok(Prepared {
            request,
            rendered,
            base: self.base,
            pieces,
            commit: Commit {
                snapshot,
                observation,
                project,
                record: None,
                demand,
            },
        })
    }
}

/// Where the project at `root` keeps its pieces: under its build
/// directory's `rawr`.
fn pieces(root: &Path) -> Result<PathBuf, Box<str>> {
    rawr_location::outputs_here(root)
        .first()
        .map(|outputs| outputs.join("rawr").join("pieces"))
        .ok_or_else(|| "the project has no build directory".into())
}

/// A native build's thread runs below the owner's priority, so the save
/// the owner compiles meanwhile takes the processor first: a save
/// supersedes the build, which ends at its next phase, and the phase under
/// way yields to the save in the meantime (Phase 16 of
/// save-under-two-seconds).
mod yielding {
    /// Lower the calling thread's priority below a save's: on macOS to
    /// the utility class, on Linux by a nice of 10. Elsewhere it stays.
    pub(super) fn lower() {
        #[cfg(target_os = "macos")]
        lower_macos();
        #[cfg(target_os = "linux")]
        lower_linux();
    }

    #[cfg(target_os = "macos")]
    #[allow(unsafe_code)]
    fn lower_macos() {
        use nix::libc::{pthread_set_qos_class_self_np, qos_class_t};
        // SAFETY: the call takes two plain values and sets only the
        // calling thread's own quality-of-service class; it reads and
        // writes no memory of the program's.
        let _ = unsafe { pthread_set_qos_class_self_np(qos_class_t::QOS_CLASS_UTILITY, 0) };
    }

    #[cfg(target_os = "linux")]
    #[allow(unsafe_code)]
    fn lower_linux() {
        use nix::libc::{setpriority, PRIO_PROCESS};
        // SAFETY: the call takes three plain values; on Linux,
        // `PRIO_PROCESS` with 0 sets only the calling thread's nice value,
        // and reads and writes no memory of the program's.
        let _ = unsafe { setpriority(PRIO_PROCESS, 0, 10) };
    }

    /// The calling thread's quality-of-service class.
    #[cfg(all(test, target_os = "macos"))]
    #[allow(unsafe_code)]
    pub(super) fn class() -> nix::libc::qos_class_t {
        use nix::libc::{pthread_get_qos_class_np, pthread_self, qos_class_t};
        let mut class = qos_class_t::QOS_CLASS_UNSPECIFIED;
        let mut relative = 0;
        // SAFETY: both pointers are to locals that outlive the call, which
        // writes one value through each for the calling thread.
        let _ =
            unsafe { pthread_get_qos_class_np(pthread_self(), &raw mut class, &raw mut relative) };
        class
    }
}

#[cfg(test)]
mod tests;
