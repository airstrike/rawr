//! The generator a generation request is handed: a renderer passed in as a
//! value, whose files the pipeline hashes, binds and seals.

use super::request;
use crate::runner::manifest::Entry;
use crate::surface;

/// A generator's function from a request to its runner table's rows.
type Entries<B> = fn(&surface::Request<B>) -> Result<Box<[Entry]>, request::Error>;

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
    version: crate::generator::Version,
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
        version: crate::generator::Version,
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
    pub const fn version(&self) -> crate::generator::Version {
        self.version
    }

    /// The runner table's rows for `request`.
    pub(crate) fn entries(
        &self,
        request: &surface::Request<B>,
    ) -> Result<Box<[Entry]>, request::Error> {
        (self.entries)(request)
    }

    /// The runner files for `rendering`.
    pub(crate) fn render(&self, rendering: &Rendering<'_, B>) -> Result<Rendered, request::Error> {
        (self.render)(rendering)
    }
}

/// What a generator renders one request's runner from, borrowed: the
/// request, the runner harness's manifest and lock the pipeline read and
/// checked, the path packages a runner may name, and the profile proof.
pub struct Rendering<'a, B> {
    request: &'a surface::Request<B>,
    manifest: &'a [u8],
    lock: &'a [u8],
    path_packages: &'a [(String, String)],
    profile: &'a crate::profile::Proof,
}

impl<'a, B> Rendering<'a, B> {
    pub(crate) fn new(
        request: &'a surface::Request<B>,
        harness: &'a crate::input::proof::Harness,
        path_packages: &'a [(String, String)],
        profile: &'a crate::profile::Proof,
    ) -> Self {
        Self {
            request,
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
    pub const fn profile(&self) -> &'a crate::profile::Proof {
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
