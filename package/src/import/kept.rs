//! What a check of the program keeps for the next check: the registry it
//! installed the crates' facades in, for a check against the same API
//! (#1755), and what each source's check found.

use rawr_runtime::{host, Shared};

/// What a compiler's checks of a program keep from one to the next, as an
/// owner that checks the program again on each save holds it. A check
/// against the API the last one installed shares that registry, where it
/// installed a thousand facades again, and lowers again only the sources
/// whose check reads something a save changed.
#[derive(Default)]
pub struct Kept {
    installed: Option<Installed>,
    lowerings: rawr_lower::Lowerings,
    /// What finds the directory the crates' indexes are kept in (D1120.4),
    /// which a check calls only when it reads a crate's index.
    crate_indexes: Option<fn() -> Option<std::path::PathBuf>>,
    /// The native items of the runner the program last ran on, which a
    /// check asks whether it holds each crate generic use (D1120.2). A
    /// wasm32 runner has no such record.
    #[cfg(not(target_arch = "wasm32"))]
    runner: Option<std::sync::Arc<rawr_import_model::surface::Kept>>,
    /// The files its checks keep each install in, for a check in a later
    /// process against the same API (#2735).
    saved: Option<super::saved::Saved>,
    /// The project's directory its checks keep what they lower and read
    /// in, for a check in a later process (#2736).
    lowered_in: Option<std::path::PathBuf>,
    /// Each unit's resolution its checks made, which a later round of a
    /// check and the next check reuse while what it reads is as it was
    /// (#1876, #2736).
    resolutions: crate::resolution::Resolutions,
    /// The path index its last check built of its contract, which a check
    /// against the same contract shares (#2904).
    paths: Option<super::KeptPaths>,
}

/// One registry with a contract's facades installed.
struct Installed {
    /// The compiler's own registry it was installed over.
    host: Shared<host::Registry>,
    contract: rawr_import_model::contract::fingerprint::Fingerprint,
    api: rawr_import_model::api::Fingerprint,
    registry: Shared<host::Registry>,
    /// What installing it charged the check's allocation, in items and
    /// bytes, which each check that shares it charges again.
    charged: (usize, usize),
}

impl Kept {
    /// How many sources its checks lowered so far, rather than reusing an
    /// earlier check's lowering.
    #[doc(hidden)]
    #[must_use]
    pub fn checked_sources(&self) -> usize {
        self.lowerings.checked()
    }

    /// The kept expansion sources its checks read since the last prune by
    /// them (`rawr_import_vocabulary::expand::kept::prune`): what loading the program
    /// read, and what each lowering a check made or reused read.
    #[doc(hidden)]
    pub fn named(&mut self) -> &mut rawr_import_vocabulary::expand::kept::Named {
        self.lowerings.named()
    }

    /// Find the directory the crates' indexes are kept in with `find`,
    /// when a check first reads one (D1120.4). A rawr built without the
    /// driver's store reads each index again.
    #[doc(hidden)]
    pub fn find_crate_indexes(&mut self, find: fn() -> Option<std::path::PathBuf>) {
        self.crate_indexes = Some(find);
    }

    /// Ask `runner`, the native items of the runner a live session runs
    /// the program on, whether it holds each crate generic use a check
    /// settles (D1120.2): a use it doesn't hold runs from source the next
    /// round. `None` on a start, which builds a runner from the program's
    /// own demand.
    #[doc(hidden)]
    #[cfg(not(target_arch = "wasm32"))]
    pub fn hold_runner(
        &mut self,
        runner: Option<std::sync::Arc<rawr_import_model::surface::Kept>>,
    ) {
        self.runner = runner;
    }

    /// The native items of the runner the session runs the program on.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn runner(&self) -> Option<&std::sync::Arc<rawr_import_model::surface::Kept>> {
        self.runner.as_ref()
    }

    /// The path index kept for the contract `fingerprint` names.
    pub(super) fn paths(
        &self,
        fingerprint: rawr_import_model::contract::fingerprint::Fingerprint,
    ) -> Option<&super::KeptPaths> {
        self.paths.as_ref().filter(|paths| paths.of(fingerprint))
    }

    /// Keep `paths`, the index of the contract a check just built it of,
    /// in place of any other.
    pub(super) fn keep_paths(&mut self, paths: super::KeptPaths) {
        self.paths = Some(paths);
    }

    /// What finds the directory the crates' indexes are kept in.
    pub(super) fn crate_indexes(&self) -> Option<fn() -> Option<std::path::PathBuf>> {
        self.crate_indexes
    }

    /// Keep each source's check in `directory` too, rawr's home, where a
    /// check in any process finds what an earlier one kept under the same
    /// key: a crate module's check at one configuration is made once
    /// (#2698).
    #[doc(hidden)]
    pub fn keep_checks_in(&mut self, directory: std::path::PathBuf) {
        self.lowerings
            .store_checks(rawr_lower::Disk::new(directory, super::BUILD));
    }

    /// Keep each install its checks make in `directory`, the project's,
    /// where a check in a later process against the same API loads it
    /// rather than installing the crates' facades again (#2735).
    #[doc(hidden)]
    pub fn keep_installs_in(&mut self, directory: std::path::PathBuf) {
        if self
            .saved
            .as_ref()
            .is_none_or(|saved| !saved.is_in(&directory))
        {
            self.saved = Some(super::saved::Saved::new(directory));
        }
    }

    /// Keep what its checks lower and read in `directory`, the project's:
    /// each body's lowering, each reading and the interfaces they were
    /// made in, where a check in a later process reuses each whose key and
    /// reads are as they were, so a launch after an edit reads again only
    /// what the edit changed (#2736).
    #[doc(hidden)]
    pub fn keep_lowerings_in(&mut self, directory: std::path::PathBuf) {
        if self.lowered_in.as_ref() == Some(&directory) {
            return;
        }
        let mut disk = rawr_lower::Disk::new(directory.clone(), super::BUILD);
        disk.collect_later();
        self.lowerings.store(disk);
        // And so is each unit's resolution.
        self.resolutions
            .store_in(rawr_lower::Disk::new(directory.clone(), super::BUILD));
        self.lowered_in = Some(directory);
    }

    /// The files its checks keep each install in, once it keeps them.
    pub(super) fn saved(&mut self) -> Option<&mut super::saved::Saved> {
        self.saved.as_mut()
    }

    /// What its checks keep of each unit's resolution.
    pub(super) fn resolutions(&mut self) -> &mut crate::resolution::Resolutions {
        &mut self.resolutions
    }

    /// What its checks keep of each source's check, which the next check
    /// reuses.
    pub(super) fn lowerings(&mut self) -> &mut rawr_lower::Lowerings {
        &mut self.lowerings
    }

    /// The registry the last check installed `contract`'s facades in over
    /// `host`, and what installing it charged.
    pub(super) fn registry(
        &self,
        host: &Shared<host::Registry>,
        contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
    ) -> Option<(&Shared<host::Registry>, (usize, usize))> {
        let installed = self.installed.as_ref()?;
        (Shared::ptr_eq(&installed.host, host)
            && installed.contract == contract.fingerprint()
            && installed.api == contract.raw_fingerprint())
        .then_some((&installed.registry, installed.charged))
    }

    /// Keep `registry`, `contract`'s facades installed over `host`, for the
    /// next check, in place of the one kept before.
    pub(super) fn keep(
        &mut self,
        host: Shared<host::Registry>,
        contract: &rawr_import_model::Contract<rawr_import_model::Classified>,
        registry: Shared<host::Registry>,
        charged: (usize, usize),
    ) {
        self.installed = Some(Installed {
            host,
            contract: contract.fingerprint(),
            api: contract.raw_fingerprint(),
            registry,
            charged,
        });
    }
}
