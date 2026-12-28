//! The generator a generation request is handed: a renderer passed in as a
//! value, whose files the pipeline hashes, binds and seals.

use super::request;
use rawr_import_model::runner::manifest::Entry;
use rawr_import_model::surface;

/// A generator's function from a request to its runner table's rows.
type Entries<B> = fn(&Tabling<'_, B>) -> Result<Box<[Entry]>, request::Error>;

/// A generator's function from a rendering request to the runner's files.
type Render<B> = fn(&Rendering<'_, B>) -> Result<Rendered, request::Error>;

/// A rendered file: its path in the runner's workspace and its bytes.
type File = (Box<str>, Vec<u8>);

/// A generator: its version, the runner table's rows it gives a request,
/// and the files it renders for one.
/// [`GenerationRequestKey::generate`](super::GenerationRequestKey::generate)
/// calls it and seals what it gives. The handle proves nothing: any crate
/// may make one, and making one confers no authority. A request's keys hold
/// its generator's version, so what one generator wrote is never found for
/// another's request.
pub struct Generator<B> {
    version: rawr_import_model::generator::Version,
    entries: Entries<B>,
    render: Render<B>,
}

// By hand: a derive would ask `B` to be `Copy`, and the handle holds no `B`.
impl<B> Clone for Generator<B> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<B> Copy for Generator<B> {}

impl<B> Generator<B> {
    /// The generator `version` whose `entries` gives a request's table rows,
    /// one per plan in the plans' order and then any others, and whose
    /// `render` writes a request's runner files.
    #[must_use]
    pub const fn new(
        version: rawr_import_model::generator::Version,
        entries: Entries<B>,
        render: Render<B>,
    ) -> Self {
        Self {
            version,
            entries,
            render,
        }
    }

    /// The version the requests this generator serves are keyed for.
    #[must_use]
    pub const fn version(&self) -> rawr_import_model::generator::Version {
        self.version
    }

    /// The runner table's rows for `tabling`.
    pub(crate) fn entries(&self, tabling: &Tabling<'_, B>) -> Result<Box<[Entry]>, request::Error> {
        (self.entries)(tabling)
    }

    /// The runner files for `rendering`.
    pub(crate) fn render(&self, rendering: &Rendering<'_, B>) -> Result<Rendered, request::Error> {
        (self.render)(rendering)
    }
}

/// What a generator gives one request's runner table rows from, borrowed:
/// the request and its facade plan, which the generation decodes once.
pub struct Tabling<'a, B> {
    request: &'a surface::Request<B>,
    facade: &'a super::facade::Facade,
}

impl<'a, B: surface::Runner> Tabling<'a, B> {
    pub(crate) const fn new(
        request: &'a surface::Request<B>,
        facade: &'a super::facade::Facade,
    ) -> Self {
        Self { request, facade }
    }

    /// The request the rows are for.
    #[must_use]
    pub const fn request(&self) -> &'a surface::Request<B> {
        self.request
    }

    /// The request's facade plan, decoded once for the generation.
    ///
    /// # Errors
    ///
    /// As [`super::facade::Facade::plan`].
    pub fn facade(&self) -> Result<Option<&'a surface::facade::Plan>, request::Error> {
        self.facade.plan(self.request)
    }
}

/// What a generator renders one request's runner from, borrowed: the
/// request and its facade plan, the runner harness's manifest and lock the
/// pipeline read and checked, the path packages a runner may name, and the
/// profile proof.
pub struct Rendering<'a, B> {
    request: &'a surface::Request<B>,
    facade: &'a super::facade::Facade,
    manifest: &'a [u8],
    lock: &'a [u8],
    path_packages: &'a [(String, String)],
    profile: &'a rawr_import_model::profile::Proof,
}

impl<'a, B: surface::Runner> Rendering<'a, B> {
    pub(crate) fn new(
        tabling: Tabling<'a, B>,
        harness: &'a crate::input::proof::Harness,
        path_packages: &'a [(String, String)],
        profile: &'a rawr_import_model::profile::Proof,
    ) -> Self {
        Self {
            request: tabling.request,
            facade: tabling.facade,
            manifest: harness.manifest(),
            lock: harness.lock(),
            path_packages,
            profile,
        }
    }

    /// The request the runner is for.
    #[must_use]
    pub const fn request(&self) -> &'a surface::Request<B> {
        self.request
    }

    /// The request's facade plan, decoded once for the generation: the
    /// one its rows read.
    ///
    /// # Errors
    ///
    /// As [`super::facade::Facade::plan`].
    pub fn facade(&self) -> Result<Option<&'a surface::facade::Plan>, request::Error> {
        self.facade.plan(self.request)
    }

    /// The runner harness's `Cargo.toml`.
    #[must_use]
    pub const fn manifest(&self) -> &'a [u8] {
        self.manifest
    }

    /// The runner harness's `Cargo.lock`.
    #[must_use]
    pub const fn lock(&self) -> &'a [u8] {
        self.lock
    }

    /// Each path package a runner's sources may name, by name and
    /// directory.
    #[must_use]
    pub const fn path_packages(&self) -> &'a [(String, String)] {
        self.path_packages
    }

    /// The profile proof the runner serves.
    #[must_use]
    pub const fn profile(&self) -> &'a rawr_import_model::profile::Proof {
        self.profile
    }
}

/// What a generator rendered for one request: the runner's files in path
/// order and its source map. Making one proves nothing: the pipeline checks
/// the paths against the runner's workspace and hashes each file itself.
pub struct Rendered {
    files: Vec<File>,
    source_map: Vec<u8>,
}

impl Rendered {
    /// The rendering of `files`, each a path and its bytes in ascending
    /// path order, with `source_map`.
    #[must_use]
    pub const fn new(files: Vec<File>, source_map: Vec<u8>) -> Self {
        Self { files, source_map }
    }

    /// The files and the source map, for the overlay product that keeps
    /// them.
    pub(crate) fn into_parts(self) -> (Vec<File>, Vec<u8>) {
        (self.files, self.source_map)
    }
}

/// A generator for the pipeline's own tests, at `version`: one table row
/// per plan, and the smallest runner workspace, its lock, manifest, build
/// script and a `main` that names whether it compiles the snapshot and its
/// facade plan's digest. It renders nothing of the generator's.
#[cfg(any(test, feature = "test-fixtures"))]
#[must_use]
pub const fn fixture_generator<B: rawr_import_model::surface::Runner>(
    version: rawr_import_model::generator::Version,
) -> Generator<B> {
    Generator::new(version, fixture_entries::<B>, fixture_render::<B>)
}

/// [`fixture_generator`]'s rows: each plan's, with no signature and no
/// arguments.
#[cfg(any(test, feature = "test-fixtures"))]
fn fixture_entries<B: rawr_import_model::surface::Runner>(
    tabling: &Tabling<'_, B>,
) -> Result<Box<[rawr_import_model::runner::manifest::Entry]>, request::Error> {
    Ok(tabling
        .request()
        .plans()
        .iter()
        .map(|plan| {
            rawr_import_model::runner::manifest::Entry::new(*plan.identity().as_bytes(), [0; 32], 0)
        })
        .collect())
}

/// [`fixture_generator`]'s workspace for `rendering`.
#[cfg(any(test, feature = "test-fixtures"))]
fn fixture_render<B: rawr_import_model::surface::Runner>(
    rendering: &Rendering<'_, B>,
) -> Result<Rendered, request::Error> {
    use crate::runner::workspace::{BUILD_PATH, LOCK_PATH, MANIFEST_PATH, SOURCE_PATH};
    use sha2::Digest as _;
    const LOCK: &[u8] = b"# This file is automatically @generated by Cargo.\n# It is not intended for manual editing.\nversion = 4\n\n[[package]]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\n";
    const MANIFEST: &[u8] = b"[package]\nname = \"rawr-generated-runner\"\nversion = \"0.0.0\"\nedition = \"2024\"\nbuild = \"build.rs\"\n\n[workspace]\n";
    const BUILD_SCRIPT: &[u8] = b"fn main() {}\n";
    let request = rendering.request();
    let compiles = request.compile_snapshot();
    let facade = request.facade_plan().map_or_else(
        || "none".to_owned(),
        |plan| {
            sha2::Sha256::digest(plan)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect()
        },
    );
    let main =
        format!("// compiles the snapshot: {compiles}; facade plan: {facade}\nfn main() {{}}\n");
    Ok(Rendered::new(
        vec![
            (LOCK_PATH.into(), LOCK.to_vec()),
            (MANIFEST_PATH.into(), MANIFEST.to_vec()),
            (BUILD_PATH.into(), BUILD_SCRIPT.to_vec()),
            (SOURCE_PATH.into(), main.into_bytes()),
        ],
        Vec::new(),
    ))
}
