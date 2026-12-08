//! Typestate-sealed generated runner manifests.

#[cfg(not(target_arch = "wasm32"))]
pub mod artifact;
#[cfg(not(target_arch = "wasm32"))]
mod build;

#[cfg(all(feature = "rustc-driver", not(target_arch = "wasm32")))]
pub(crate) use build::ahead;
pub(crate) use build::floor;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) use build::EXECUTION_SCHEMA;

#[cfg(not(target_arch = "wasm32"))]
#[cfg(all(test, feature = "test-fixtures", feature = "rustc-driver"))]
pub(crate) use build::fixture_build;
#[cfg(not(target_arch = "wasm32"))]
mod floors;
#[cfg(not(target_arch = "wasm32"))]
pub mod mirror;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod overlay;
#[cfg(not(target_arch = "wasm32"))]
mod patches;
#[cfg(not(target_arch = "wasm32"))]
pub(crate) mod piece;
#[cfg(not(target_arch = "wasm32"))]
pub mod runtime;
#[cfg(not(target_arch = "wasm32"))]
pub mod workspace;
#[cfg(not(target_arch = "wasm32"))]
pub mod wrapper;

#[cfg(not(target_arch = "wasm32"))]
#[cfg(feature = "test-fixtures")]
#[doc(hidden)]
pub use build::share_build_directory;
#[cfg(not(target_arch = "wasm32"))]
pub use build::Error as BuildError;

use rawr_import_model::runner::manifest;

/// A manifest whose normalized source exists but has not been linked.
#[cfg(not(target_arch = "wasm32"))]
pub struct Generated {
    pub(crate) _private: (),
}

/// A manifest whose executable has been independently sealed.
#[cfg(not(target_arch = "wasm32"))]
pub struct Built {
    native: Native,
    read_set: Option<crate::node::read_set::Prepared>,
    /// What a piece grew the running runner from (D1149), once one did.
    grown: Option<Grown>,
}

/// The floor a piece grew a runner from, and the piece: a new process of
/// the floor's executable authenticates with the floor's carrier, which its
/// executable holds, and loads the piece again before it compiles, so a
/// restart of a grown runner needs no new build (D553.6, D1149).
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug)]
pub(crate) struct Grown {
    /// The carrier the floor's executable was compiled with.
    pub(crate) floor: Box<[u8]>,
    /// The last piece the runner loaded, which holds every earlier one's
    /// difference from the floor.
    pub(crate) piece: std::path::PathBuf,
}

// One value per launched runner, held for its life; boxing would only add an allocation.
#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::large_enum_variant)]
pub(crate) enum Native {
    Legacy {
        artifact: artifact::BuiltArtifactProof,
        _pin: crate::cache::pins::Pin,
    },
    Shared {
        artifact: artifact::BuiltArtifactProof,
        retained: artifact::retained::Proof,
        _pin: crate::store::bundle::Guard,
    },
}

#[cfg(not(target_arch = "wasm32"))]
impl Native {
    fn revalidate(&self) -> Result<(), artifact::Error> {
        match self {
            Self::Legacy { artifact, .. } => artifact.revalidate(),
            Self::Shared {
                artifact, retained, ..
            } => {
                retained.revalidate()?;
                artifact.revalidate_budgeted(retained.budget())
            }
        }
    }
}

/// Phase-indexed ownership of one exact runner request and its generated files.
#[cfg(not(target_arch = "wasm32"))]
pub struct Manifest<P, B> {
    pub(crate) request: rawr_import_model::surface::Request<B>,
    pub(crate) native: crate::input::proof::Proof,
    pub(crate) profile: crate::bridge::profile::Current,
    pub(crate) revision: rawr_import_model::supervisor::Revision,
    pub(crate) generated: manifest::GeneratedManifest,
    pub(crate) files: Box<[manifest::File]>,
    pub(crate) chain: Option<crate::node::Chain>,
    pub(crate) overlay: Option<overlay::Overlay>,
    pub(crate) phase: P,
}

#[cfg(not(target_arch = "wasm32"))]
impl<B> Manifest<Generated, B> {
    /// Borrow the exact pre-link manifest embedded in the runner.
    #[must_use]
    pub const fn generated_manifest(&self) -> &manifest::GeneratedManifest {
        &self.generated
    }

    /// Iterate normalized generated files in canonical path order.
    pub fn files(&self) -> impl ExactSizeIterator<Item = &manifest::File> {
        self.files.iter()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl<B> Manifest<Built, B> {
    /// What a piece grew this build's runner from, once one did.
    pub(crate) const fn grown(&self) -> Option<&Grown> {
        self.phase.grown.as_ref()
    }

    /// Keep that a piece at `piece` grew this build's runner from the floor
    /// whose executable carries `floor` (D1149).
    pub(crate) fn grew(&mut self, floor: Box<[u8]>, piece: std::path::PathBuf) {
        self.phase.grown = Some(Grown { floor, piece });
    }

    /// Bind the startup snapshot and retain its complete Prepared allocation.
    /// This is ownership only; watcher and pre-spawn current checks still apply.
    pub fn retain_startup(
        &mut self,
        snapshot: &rawr_import_model::supervisor::snapshot::Bytes,
    ) -> Result<(), crate::node::Error> {
        if !snapshot.matches(self.request.snapshot()) {
            return Err(crate::node::Error::State("runner snapshot binding changed"));
        }
        if let Some(read_set) = &mut self.phase.read_set {
            read_set.retain_startup(snapshot)?;
        }
        Ok(())
    }

    /// Bind `snapshot` as the source a new process of this same executable
    /// starts from: a restart that needs no native build (D553.6). The
    /// read set is the last process's, the closure of this same build,
    /// bound to `snapshot` and keeping every pin it holds, its Live and
    /// LastGood among them, so no pin transaction runs (#1760). The demand
    /// stays the one the runner was built for. A new process's generation
    /// key seals `snapshot` and its own epoch beside it, so no two starts
    /// share a key.
    pub fn rebind_startup(
        &mut self,
        snapshot: &rawr_import_model::supervisor::snapshot::Bytes,
    ) -> Result<(), crate::node::Error> {
        if let Some(read_set) = &mut self.phase.read_set {
            read_set.rebind_snapshot(snapshot)?;
        }
        self.request.rebind_snapshot(snapshot);
        Ok(())
    }

    pub(crate) fn bind_startup_snapshot(
        &mut self,
        snapshot: &rawr_import_model::supervisor::snapshot::Bytes,
    ) -> Result<(), crate::node::Error> {
        if !snapshot.matches(self.request.snapshot()) {
            return Err(crate::node::Error::State("runner snapshot binding changed"));
        }
        if let Some(read_set) = &mut self.phase.read_set {
            read_set.bind_startup_snapshot(snapshot)?;
        }
        Ok(())
    }

    /// Bind current Rawr source freshness before obtaining any admission pin.
    pub fn bind_snapshot(
        &mut self,
        snapshot: &rawr_import_model::supervisor::snapshot::Bytes,
    ) -> Result<(), crate::node::Error> {
        if !snapshot.matches(self.request.snapshot()) {
            return Err(crate::node::Error::State("runner snapshot binding changed"));
        }
        if let Some(read_set) = &mut self.phase.read_set {
            read_set.bind_snapshot(snapshot)?;
        }
        Ok(())
    }

    pub(crate) fn accept_hot(
        &mut self,
        current: Manifest<Generated, B>,
        read_set: crate::node::read_set::Prepared,
    ) {
        self.request = current.request;
        self.native = current.native;
        self.profile = current.profile;
        self.revision = current.revision;
        self.generated = current.generated;
        self.files = current.files;
        self.chain = current.chain;
        self.overlay = current.overlay;
        self.phase.read_set = Some(read_set);
    }

    /// The target Cargo built this runner for when it isn't the host's, as
    /// for a browser's wasm32: a runner this machine can't start.
    #[must_use]
    pub fn foreign_target(&self) -> Option<&str> {
        let chain = self.chain.as_ref().or_else(|| self.profile.chain())?;
        let target = chain.context().target();
        (target != crate::cargo::toolchain::HOST).then_some(target)
    }

    /// Borrow the independently hashed final executable proof.
    #[must_use]
    pub const fn artifact(&self) -> &artifact::BuiltArtifactProof {
        match &self.phase.native {
            Native::Legacy { artifact, .. } | Native::Shared { artifact, .. } => artifact,
        }
    }

    pub(crate) fn native_identity(&self) -> [u8; 32] {
        match &self.phase.native {
            Native::Legacy { artifact, .. } => artifact.digest(),
            Native::Shared {
                artifact, retained, ..
            } => retained.native_identity(artifact.digest()),
        }
    }

    pub(crate) fn revalidate_native(&self) -> Result<(), artifact::Error> {
        self.phase.native.revalidate()
    }

    pub(crate) fn take_prepared_read_set(&mut self) -> Option<crate::node::read_set::Prepared> {
        self.phase.read_set.take()
    }

    pub(crate) fn restore_prepared_read_set(
        &mut self,
        read_set: crate::node::read_set::Prepared,
    ) -> Result<(), crate::node::Error> {
        if self.phase.read_set.replace(read_set).is_some() {
            return Err(crate::node::Error::State(
                "built runner already retained a prepared read set",
            ));
        }
        Ok(())
    }

    /// Bind the complete runner closure under the durable Prepared role before
    /// watcher registration or process work.
    pub fn pin_prepared(&mut self) -> Result<(), crate::node::Error> {
        match self.phase.read_set.as_mut() {
            Some(read_set) => read_set.pin_prepared(),
            None => Ok(()),
        }
    }

    /// Revalidate the complete runner closure after watcher registration and
    /// before process bootstrap.
    pub fn revalidate_prepared(&self) -> Result<(), crate::node::Error> {
        match self.phase.read_set.as_ref() {
            Some(read_set) => read_set.revalidate(),
            None => Ok(()),
        }
    }

    /// Walk the complete runner closure once, at the scope admission
    /// checks, after its consumer observes its inputs (#1760).
    pub(crate) fn revalidate_complete(&self) -> Result<(), crate::node::Error> {
        match self.phase.read_set.as_ref() {
            Some(read_set) => read_set.revalidate_complete(),
            None => Ok(()),
        }
    }

    /// Bind the runner closure to the build target it is a generation of.
    pub(crate) fn bind_target(&mut self, target: crate::store::Target) {
        if let Some(read_set) = &mut self.phase.read_set {
            read_set.bind_target(target);
        }
    }

    pub(crate) fn pin_live_last_good(&mut self) -> Result<(), crate::node::Error> {
        match self.phase.read_set.as_mut() {
            Some(read_set) => read_set.pin_live_last_good(),
            None => Ok(()),
        }
    }
}

/// Build one minimal deterministic runner manifest under a supplied test DAG parent.
#[cfg(not(target_arch = "wasm32"))]
#[cfg(feature = "test-fixtures")]
#[doc(hidden)]
pub fn fixture(
    chain: crate::node::Chain,
    revision: rawr_import_model::supervisor::Revision,
) -> Manifest<Generated, ()> {
    use sha2::{Digest as _, Sha256};

    const LOCK: &[u8] = b"# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\n";
    const MANIFEST: &[u8] =
        b"[package]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\nedition = \"2024\"\n";
    const SOURCE: &[u8] = b"fn main() {}\n";

    let key = rawr_import_model::bridge::BuildRequestKey::new([0x52; 32]);
    let records: Box<[manifest::FileRecord]> = Box::from([
        manifest::FileRecord::new("Cargo.lock", LOCK.len(), Sha256::digest(LOCK).into()),
        manifest::FileRecord::new(
            "Cargo.toml",
            MANIFEST.len(),
            Sha256::digest(MANIFEST).into(),
        ),
        manifest::FileRecord::new("src/main.rs", SOURCE.len(), Sha256::digest(SOURCE).into()),
    ]);
    let files = Box::from([
        manifest::File::new("Cargo.lock", Box::from(LOCK), *records[0].digest()),
        manifest::File::new("Cargo.toml", Box::from(MANIFEST), *records[1].digest()),
        manifest::File::new("src/main.rs", Box::from(SOURCE), *records[2].digest()),
    ]);
    let generated = manifest::GeneratedManifest::new(
        key,
        records,
        Box::default(),
        Box::default(),
        Sha256::digest([]).into(),
    );
    generated
        .validate(&files)
        .expect("the minimal runner fixture manifest validates");
    let limits = crate::cargo::Limits::standard();
    Manifest {
        request: rawr_import_model::surface::Request::fixture((), &limits),
        native: crate::input::proof::Proof::fixture(),
        profile: crate::bridge::profile::Current::Evaluated(crate::node::Evaluated::fixture(
            rawr_import_model::profile::Proof::neutral(),
            chain,
        )),
        revision,
        generated,
        files,
        chain: None,
        overlay: None,
        phase: Generated { _private: () },
    }
}
