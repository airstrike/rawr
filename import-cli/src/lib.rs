//! rawr-import: runs Rawr programs that use Rust crates from their
//! `Cargo.toml`, or native modules, in a runner the importer generates. The
//! runner links the `rawr` crate and the program's own dependencies, built in
//! the project's own build directory with the units `cargo build` builds.
//!
//! A host for a framework, such as rawr-iced, runs its programs through the
//! same owner with its own [`Profile`], which adds what that host needs to
//! the runner. The [`plain`] profile adds nothing.

#![deny(unsafe_code)]
// The owner and profiles return rawr-cli's diagnostic Report and this crate's
// public Error unboxed, as the other command crates do. Boxing them would
// change both public APIs.
#![allow(clippy::result_large_err)]

pub mod command;
mod installed;
pub mod native;
pub mod owner;
pub mod plain;
pub mod project;
mod release;
pub mod report;
pub mod request;
mod resolved_beyond;
mod runner_demand;
mod web;

use std::fmt;
use std::path::{Path, PathBuf};

/// What `rawr-import --rawr-manifest` prints: the programs `rawr` hands to
/// rawr-import (those with Rust dependencies in `Cargo.toml`, or native
/// modules) and the commands it adds.
pub const MANIFEST: &str = include_str!("../manifest.toml");

/// How a program's runner is prepared: the importer request, the checked
/// program and the runner source a host adds to it.
pub trait Profile {
    /// Resolve, extract, check and seal the runner request for `target`,
    /// from `graph` when the caller already loaded it, running Cargo on the
    /// owner's `cargo` lane. An owner that prepares again on each save
    /// passes the API graph it `kept`.
    fn prepare(
        &self,
        target: &rawr_resolve::project::Target,
        graph: Option<rawr_package::Graph>,
        revision: rawr_import_model::supervisor::Revision,
        scope: &rawr_import::supervisor::snapshot::attempt::Scope,
        cargo: &mut rawr_import::cargo::Lane,
        kept: Option<&mut crate::Kept>,
    ) -> Result<Prepared, Error>;

    /// This profile for a native build on a thread of its own (D1148.3).
    fn detached(&self) -> Box<dyn Profile + Send>;

    /// A socket under the project's build directory that the host's window
    /// listens on, which the owner removes when the run ends.
    fn socket(&self, _project: &Path) -> Option<PathBuf> {
        None
    }

    /// How this profile builds a program, which with the program's path
    /// names the build target whose current generation the store keeps
    /// apart from other targets'.
    fn build(&self) -> rawr_cli::base::Build;
}

/// What an owner that prepares again on each save keeps from one
/// preparation to the next: the API graph its saves share, the compiler
/// that checks the program, which lowers again only the sources whose
/// check reads something a save changed, the parse cells its loads read,
/// the program a save loaded before it prepared, the shadow crate's files
/// as they were last written (#1849), what each resolution leaves for the
/// next (#1825), the version the project's compiler gave, and the native
/// items of the runner the session runs on.
#[derive(Default)]
pub struct Kept {
    api: rawr_import::api::retained::Kept,
    memos: rawr_import::cargo::resolution::Memos,
    /// What the project's compiler said its version is.
    versions: crate::project::Versions,
    /// The compiler that checks the program as a build builds it, and the
    /// registry its last check installed the crates' facades in.
    check: Option<(
        rawr_cli::base::Build,
        rawr_runtime::Engine,
        rawr_package::import::Kept,
    )>,
    /// The parse cells of each directory a load read, remembered.
    cells: Vec<std::rc::Rc<rawr_package::Cells>>,
    /// The program a save loaded through the cells of this directory.
    loaded: Option<(PathBuf, rawr_package::Graph)>,
    copies: rawr_package::Copies,
    /// What Cargo answered the owner's discoveries, loads and checks.
    cargo: rawr_resolve::project::cargo::Answers,
    /// The native items of the runner the session runs on, once it built
    /// or took one: a save's check asks it whether it holds each crate
    /// generic use (D1120.2). A start has none, so what it runs depends on
    /// the program alone.
    runner: Option<std::sync::Arc<rawr_import_model::surface::Kept>>,
}

impl Kept {
    /// What an owner keeps, starting from what Cargo answered its first
    /// load.
    #[must_use]
    pub fn with_cargo(cargo: rawr_resolve::project::cargo::Answers) -> Self {
        Self {
            cargo,
            ..Self::default()
        }
    }

    /// The API graph the saves share.
    pub fn api(&mut self) -> &mut rawr_import::api::retained::Kept {
        &mut self.api
    }

    /// The shadow crate's files as they were last written.
    pub fn copies(&mut self) -> &mut rawr_package::Copies {
        &mut self.copies
    }

    /// What each resolution leaves for the next.
    pub fn memos(&mut self) -> &mut rawr_import::cargo::resolution::Memos {
        &mut self.memos
    }

    /// What Cargo answered the owner's discoveries, loads and checks.
    pub fn cargo(&mut self) -> &mut rawr_resolve::project::cargo::Answers {
        &mut self.cargo
    }

    /// What the project's compiler said its version is, for each check of
    /// the project's build.
    pub fn versions(&mut self) -> &mut crate::project::Versions {
        &mut self.versions
    }

    /// Run the session on the runner whose native items are `runner`.
    pub(crate) fn run_on(&mut self, runner: &[u8]) {
        self.runner = rawr_import_model::surface::Kept::decode(runner).map(std::sync::Arc::new);
    }

    /// The native items of the runner the session runs on, if it runs on
    /// one.
    pub(crate) fn runner(&self) -> Option<std::sync::Arc<rawr_import_model::surface::Kept>> {
        self.runner.clone()
    }

    /// The parse cells in `directory`, remembered across every load the
    /// owner makes through them.
    pub fn cells(&mut self, directory: PathBuf) -> std::rc::Rc<rawr_package::Cells> {
        if let Some(cells) = self
            .cells
            .iter()
            .find(|cells| cells.directory() == directory)
        {
            return std::rc::Rc::clone(cells);
        }
        let cells = std::rc::Rc::new(rawr_package::Cells::new(directory).remember());
        self.cells.push(std::rc::Rc::clone(&cells));
        cells
    }

    /// Keep `graph`, the program as a save loaded it through `cells`, for
    /// the preparation that follows, so that preparation loads it again
    /// only when it reads other cells.
    pub fn offer(&mut self, cells: &rawr_package::Cells, graph: rawr_package::Graph) {
        self.loaded = Some((cells.directory().to_path_buf(), graph));
    }

    /// The program the last save loaded through `cells`, once.
    ///
    /// A runner's round of the save that grew the records of what runs
    /// from source (D1140.2) leaves the program as the save loaded it
    /// behind them, so the preparation loads it again: its seed must be
    /// of the modules its check opens.
    fn take_loaded(&mut self, cells: &rawr_package::Cells) -> Option<rawr_package::Graph> {
        match self.loaded.take() {
            Some((directory, graph))
                if directory == cells.directory() && graph.crate_source_records_current() =>
            {
                Some(graph)
            }
            _ => None,
        }
    }

    /// The API graph, the compiler that checks the program as `build`
    /// builds it (the last check's, when it was of the same build) with
    /// what its last check kept and what Cargo answered, and the shadow
    /// crate's files.
    pub fn split(
        &mut self,
        build: rawr_cli::base::Build,
    ) -> (
        &mut rawr_import::api::retained::Kept,
        (
            &rawr_runtime::Engine,
            &mut rawr_package::import::Kept,
            &mut rawr_resolve::project::cargo::Answers,
        ),
        &mut rawr_package::Copies,
    ) {
        if self.check.as_ref().is_some_and(|(kept, ..)| *kept != build) {
            self.check = None;
        }
        let (_, engine, checked) = self.check.get_or_insert_with(|| {
            (
                build,
                rawr_cli::base::engine(build),
                rawr_package::import::Kept::default(),
            )
        });
        (
            &mut self.api,
            (engine, checked, &mut self.cargo),
            &mut self.copies,
        )
    }
}

/// One runner request paired with its exact source snapshot.
pub struct Prepared {
    request: rawr_import::bridge::GenerationRequestKey<rawr_package::import::Brand>,
    snapshot: rawr_import_model::supervisor::snapshot::Bytes,
    project: PathBuf,
    inputs: rawr_package::reload::source::Inputs,
    manifests: owner::resident::Manifests,
    limits: rawr_import::cargo::Limits,
    settlement: rawr_import::bindings::Settlement,
    /// The Rust paths its crates' API was resolved for.
    demand: Box<[rawr_import_model::crate_demand::Demanded]>,
    /// The program it read, which the first save after its runner runs
    /// starts from (D1152.1).
    base: Option<owner::resident::Base>,
}

impl Prepared {
    /// Bundle a sealed request with the snapshot, project root, watched
    /// inputs and limits it was prepared from. `graph` is the load it was
    /// prepared from, whose `Cargo.toml` a later save is compared against.
    #[must_use]
    pub fn new(
        request: rawr_import::bridge::GenerationRequestKey<rawr_package::import::Brand>,
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
        project: PathBuf,
        inputs: rawr_package::reload::source::Inputs,
        graph: &rawr_package::Graph,
        limits: rawr_import::cargo::Limits,
    ) -> Self {
        Self {
            request,
            snapshot,
            project,
            inputs,
            manifests: owner::resident::Manifests::from_graph(graph),
            limits,
            settlement: rawr_import::bindings::Settlement::default(),
            demand: Box::default(),
            base: None,
        }
    }

    /// This preparation, of the program `base` holds, which the first save
    /// after its runner runs starts from (D1152.1).
    #[must_use]
    pub fn with_base(mut self, base: owner::resident::Base) -> Self {
        self.base = Some(base);
        self
    }

    /// Take the program this preparation read, for the first save after its
    /// runner runs to start from.
    pub fn take_base(&mut self) -> Option<owner::resident::Base> {
        self.base.take()
    }

    /// The shared bindings this preparation used or extracted, settled once
    /// the runner builds.
    #[must_use]
    pub fn with_settlement(mut self, settlement: rawr_import::bindings::Settlement) -> Self {
        self.settlement = settlement;
        self
    }

    /// This preparation, whose native build's check recorded `uses` of the
    /// marked modules (D935.3).
    #[must_use]
    pub fn with_uses(mut self, uses: Option<rawr_import_model::uses::Uses>) -> Self {
        self.manifests = self.manifests.with_uses(uses);
        self
    }

    /// This preparation, whose crates' API was resolved for `demand`, the
    /// Rust paths its runner keeps (#1743).
    #[must_use]
    pub fn with_demand(mut self, demand: Box<[rawr_import_model::crate_demand::Demanded]>) -> Self {
        self.demand = demand;
        self
    }

    /// The Rust paths this preparation's crates' API was resolved for.
    #[must_use]
    pub fn demand(&self) -> &[rawr_import_model::crate_demand::Demanded] {
        &self.demand
    }

    /// Retire the values of the demand rounds this preparation's final
    /// demand superseded, for a check that binds nothing (#2168).
    pub fn retire_superseded_rounds(&self) -> Result<(), rawr_import::node::Error> {
        self.request.retire_superseded_rounds()
    }

    /// Take the shared bindings to settle after the runner builds.
    pub fn take_settlement(&mut self) -> rawr_import::bindings::Settlement {
        std::mem::take(&mut self.settlement)
    }

    /// The limits profile this preparation captured; later routes reuse it.
    #[must_use]
    pub const fn limits(&self) -> rawr_import::cargo::Limits {
        self.limits
    }

    /// Consume the bundle into the build request and exact source transport.
    #[must_use]
    pub fn into_parts(
        self,
    ) -> (
        rawr_import::bridge::GenerationRequestKey<rawr_package::import::Brand>,
        rawr_import_model::supervisor::snapshot::Bytes,
        PathBuf,
        rawr_package::reload::source::Inputs,
    ) {
        (self.request, self.snapshot, self.project, self.inputs)
    }
}

/// Failure while preparing a program's runner.
#[derive(Debug)]
pub enum Error {
    /// The program does not load or check; its report says why.
    Rawr(rawr_package::Error),
    /// The importer or the profile failed.
    Other(String),
    /// A cache entry the preparation read went stale before it was used.
    /// Preparing again rebuilds it ([`again_while_stale`]).
    Stale(String),
    /// Cargo failed to build rawr's copy of the program, which is the
    /// program's error when `cargo check` reports it too, and rawr's bug
    /// when it doesn't.
    Copy(rawr_import::location::copy::Failure),
}

impl Error {
    /// Any other failure, by its message.
    pub fn other(error: impl fmt::Display) -> Self {
        Self::Other(error.to_string())
    }

    /// An importer failure, which is [`Error::Stale`] when a cache entry
    /// went stale.
    pub fn cache(error: impl Stale + fmt::Display) -> Self {
        if error.is_stale() {
            Self::Stale(error.to_string())
        } else {
            Self::other(error)
        }
    }

    /// A failure to read `graph`'s Rust side: the program's own error when
    /// a marked function native code sees can't be called through rawr yet
    /// ([`rawr_package::Graph::island_refusal`]), otherwise `error`.
    pub fn rust(graph: &rawr_package::Graph, error: impl fmt::Display) -> Self {
        match graph.island_refusal() {
            Some(refusal) => Self::Rawr(refusal),
            None => Self::other(error),
        }
    }

    /// An importer failure, which is [`Error::Copy`] when Cargo failed to
    /// build rawr's copy of the program, and otherwise as [`Error::cache`].
    pub fn import(error: rawr_import::Error) -> Self {
        match rawr_import::location::copy::Failure::of(error) {
            Ok(failure) => Self::Copy(failure),
            Err(error) => Self::cache(error),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Rawr(error) => error.fmt(formatter),
            Self::Other(message) | Self::Stale(message) => formatter.write_str(message),
            Self::Copy(failure) => failure.fmt(formatter),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Rawr(error) => Some(error),
            Self::Copy(failure) => Some(failure),
            Self::Other(_) | Self::Stale(_) => None,
        }
    }
}

/// How many times one preparation starts again for entries that went stale.
const STALE_RESTARTS: usize = 2;

/// A failure that may be a cache entry gone stale while the run used it.
pub trait Stale {
    /// Whether it is.
    fn is_stale(&self) -> bool;
}

impl Stale for Error {
    fn is_stale(&self) -> bool {
        matches!(self, Self::Stale(_))
    }
}

macro_rules! stale {
    ($($error:ty),* $(,)?) => {$(
        impl Stale for $error {
            fn is_stale(&self) -> bool {
                <$error>::is_stale(self)
            }
        }
    )*};
}

stale!(
    rawr_import::Error,
    rawr_import::bindings::Error,
    rawr_import::checked::Error,
    rawr_import::node::Error,
    rawr_import_model::profile::Error,
    rawr_import::bridge::request::Error,
    rawr_import::runner::BuildError,
);

/// Run `attempt` again while it fails only because a cache entry it read
/// went stale: the next attempt's lookups miss and rebuild the entry, as
/// Cargo rebuilds what changed (#609, #613). Inputs that keep changing end
/// the restarts with their error.
pub fn again_while_stale<T, E: Stale>(mut attempt: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    let mut restarts = Restarts::default();
    loop {
        match attempt() {
            Err(error) if restarts.again(&error) => {}
            result => return result,
        }
    }
}

/// A preparation a newer save may supersede: a native build's thread runs
/// its preparation [`superseded::within`] its flag, and each of the
/// preparation's phases ([`superseded::phase`]) ends it once the flag is
/// set (D1148.3). Any other thread's preparation is never superseded
/// this way.
pub(crate) mod superseded {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    std::thread_local! {
        static FLAG: std::cell::RefCell<Option<Arc<AtomicBool>>> =
            const { std::cell::RefCell::new(None) };
    }

    /// Why a superseded preparation ended.
    pub(crate) const REASON: &str = "a newer save superseded it";

    /// Run `work` with this thread's preparations ending at their next
    /// phase once `flag` is set.
    pub(crate) fn within<R>(flag: &Arc<AtomicBool>, work: impl FnOnce() -> R) -> R {
        struct Restore(Option<Arc<AtomicBool>>);
        impl Drop for Restore {
            fn drop(&mut self) {
                FLAG.set(self.0.take());
            }
        }
        let _restore = Restore(FLAG.replace(Some(Arc::clone(flag))));
        work()
    }

    /// Whether this thread's preparation was superseded.
    pub(crate) fn is_set() -> bool {
        FLAG.with_borrow(|flag| {
            flag.as_ref()
                .is_some_and(|flag| flag.load(Ordering::Relaxed))
        })
    }

    /// Begin the preparation's phase `name`, or end the preparation when a
    /// newer save superseded it.
    pub(crate) fn phase(name: &'static str) -> Result<(), super::Error> {
        if is_set() {
            return Err(super::Error::other(REASON));
        }
        rawr_import::progress::phase(name);
        Ok(())
    }
}

#[cfg(test)]
mod superseded_tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    /// A preparation's phase ends it once its build is superseded, on the
    /// build's thread only, and the flag goes with the build (D1148.3).
    #[test]
    fn a_superseded_preparation_ends_at_its_next_phase() {
        let flag = Arc::new(AtomicBool::new(false));
        super::superseded::within(&flag, || {
            assert!(super::superseded::phase("loading the program").is_ok());
            flag.store(true, Ordering::Relaxed);
            let other = std::thread::spawn(|| super::superseded::phase("checking").is_ok());
            assert!(
                other.join().unwrap(),
                "another thread's preparation goes on"
            );
            let Err(super::Error::Other(reason)) = super::superseded::phase("checking") else {
                panic!("a superseded preparation ends");
            };
            assert_eq!(reason, super::superseded::REASON);
        });
        assert!(
            super::superseded::phase("checking").is_ok(),
            "the flag goes with the build"
        );
    }
}

/// The restarts left to one preparation for entries that went stale.
#[derive(Default)]
pub(crate) struct Restarts(usize);

impl Restarts {
    /// Whether `error` starts the preparation again, which counts.
    pub(crate) fn again(&mut self, error: &impl Stale) -> bool {
        let again = error.is_stale() && self.0 < STALE_RESTARTS;
        self.0 += usize::from(again);
        again
    }
}

#[cfg(test)]
mod stale {
    use super::{again_while_stale, Error, STALE_RESTARTS};

    /// A stale entry prepares again until it is rebuilt, a bounded number
    /// of times, and any other failure is reported at once (#613).
    #[test]
    fn stale_entries_prepare_again() {
        let stale = || Error::cache(rawr_import_model::profile::Error::Stale);
        let mut attempts = 0;
        let rebuilt = again_while_stale(|| {
            attempts += 1;
            if attempts == 1 {
                Err(stale())
            } else {
                Ok(attempts)
            }
        });
        assert_eq!(rebuilt.ok(), Some(2));

        let mut attempts = 0;
        let changing = again_while_stale(|| -> Result<(), Error> {
            attempts += 1;
            Err(stale())
        });
        assert!(matches!(changing, Err(Error::Stale(_))));
        assert_eq!(attempts, STALE_RESTARTS + 1);

        let mut attempts = 0;
        let failed = again_while_stale(|| -> Result<(), Error> {
            attempts += 1;
            Err(Error::other("the program does not compile"))
        });
        assert!(matches!(failed, Err(Error::Other(_))));
        assert_eq!(attempts, 1);
    }

    /// A file the build read that changed while it ran prepares again and
    /// takes the edit, and one that keeps changing ends the restarts with
    /// Cargo's words for it (D1043, #657).
    #[test]
    fn a_file_edited_during_the_build_prepares_again() {
        let changed = || {
            Error::import(rawr_import::Error::Input {
                code: "input-changed-during-read",
                reason: "/project/src/main.rs".into(),
            })
        };
        let mut attempts = 0;
        let edited = again_while_stale(|| {
            attempts += 1;
            if attempts == 1 {
                Err(changed())
            } else {
                Ok(attempts)
            }
        });
        assert_eq!(edited.ok(), Some(2));

        let mut attempts = 0;
        let changing = again_while_stale(|| -> Result<(), Error> {
            attempts += 1;
            Err(changed())
        });
        assert_eq!(attempts, STALE_RESTARTS + 1);
        assert_eq!(
            changing
                .expect_err("a file that keeps changing fails")
                .to_string(),
            "`/project/src/main.rs` changed during the build; run it again"
        );
    }
}

/// The Rust path a failed compilation missed that a new preparation may
/// resolve at `level`, when not yet demanded at it or above: one below a
/// wholesale crate re-export,
/// or one below a crate of `graph`'s import while anything is demanded,
/// since each crate is then extracted from its own demand alone. A request
/// that demands nothing extracts each crate whole, with no more to give.
/// The compilation's own miss comes first, then what the same pass missed
/// elsewhere (#662).
#[must_use]
pub fn new_demand<'error>(
    error: &'error rawr_package::Error,
    demand: &[rawr_import_model::crate_demand::Demanded],
    level: rawr_import_model::crate_demand::Level,
    graph: &rawr_package::Graph,
) -> Option<&'error str> {
    error
        .rust_misses()
        .into_iter()
        .find_map(|(path, through_alias, _)| demandable(path, through_alias, demand, level, graph))
}

/// `path`, missed below a wholesale crate re-export when `through_alias`,
/// when demanding it at `level` may give more than `demand` gave.
pub(crate) fn demandable<'path>(
    path: &'path str,
    through_alias: bool,
    demand: &[rawr_import_model::crate_demand::Demanded],
    level: rawr_import_model::crate_demand::Level,
    graph: &rawr_package::Graph,
) -> Option<&'path str> {
    (from_demand(path, through_alias, demand, graph)
        && !demand
            .iter()
            .any(|known| *known.path == *path && known.level >= level))
    .then_some(path)
}

/// Whether `path` lies where extraction follows demand: below a wholesale
/// crate re-export when `through_alias`, or below a crate of `graph`'s
/// import while `demand` names anything.
pub(crate) fn from_demand(
    path: &str,
    through_alias: bool,
    demand: &[rawr_import_model::crate_demand::Demanded],
    graph: &rawr_package::Graph,
) -> bool {
    through_alias
        || !demand.is_empty()
            && path
                .split("::")
                .next()
                .is_some_and(|root| graph.rust_declares(root))
}

#[cfg(test)]
mod tests {
    #[test]
    fn rawr_knows_rawr_import_as_it_describes_itself() {
        let manifest = rawr_cli::layer::Manifest::parse(super::MANIFEST).unwrap();
        let known = rawr_cli::layer::catalog()
            .into_iter()
            .find(|known| known.manifest.name == manifest.name)
            .expect("rawr's catalog lists rawr-import");
        assert_eq!(known.manifest, manifest);
        // `rawr run --web` comes here for a program no binary claims, as
        // one with no dependencies; `rawr run` of it stays with rawr.
        let words = |words: &[&str]| {
            words
                .iter()
                .map(std::ffi::OsString::from)
                .collect::<Vec<_>>()
        };
        assert!(manifest.provides(&words(&["run", "app.rs", "--web"])));
        assert!(!manifest.provides(&words(&["run", "app.rs"])));
        assert!(known
            .install
            .iter()
            .any(|line| line.contains("rawr.airstrike.fyi/install.sh")));
    }
}
