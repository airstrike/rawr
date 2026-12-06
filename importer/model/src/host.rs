//! The identity of the Rawr sources a process runs against: those its binary
//! carries, or those a runner was generated against. The host's files and
//! their store are the pipeline's.

/// The Rawr sources a binary carries, which it hands to this crate first
/// thing in its `main` ([`Embedded::install`]). A process with none, such
/// as a development checkout's tests or a build of a written host like the
/// shared runtime, reads the checkout this crate was built in and has no
/// digest of its own; a runner names the host it was generated against
/// instead ([`identify`]).
///
/// The tables come from `rawr-host-sources`, which only binaries link: its
/// build reads every Rawr package's sources, so linking it here would
/// compile this crate again on each edit to them.
#[derive(Clone, Copy)]
pub struct Embedded {
    digest: [u8; 32],
    files: &'static [(&'static str, &'static [u8])],
    driver: &'static [(&'static str, &'static [u8])],
}

impl Embedded {
    /// The host sources `files` with their `digest`, and the files of
    /// `rawr-import-driver`'s package, `driver`, as `rawr-host-sources`
    /// builds them together.
    #[must_use]
    pub const fn new(
        digest: [u8; 32],
        files: &'static [(&'static str, &'static [u8])],
        driver: &'static [(&'static str, &'static [u8])],
    ) -> Self {
        Self {
            digest,
            files,
            driver,
        }
    }

    /// Make these the sources this process runs against, before anything
    /// reads the host. Only the first call counts.
    pub fn install(self) {
        let _ = EMBEDDED.set(self);
    }

    /// The host sources' digest.
    #[must_use]
    pub const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }

    /// The host sources, each by its path under the host.
    #[must_use]
    pub const fn files(&self) -> &'static [(&'static str, &'static [u8])] {
        self.files
    }
}

impl std::fmt::Debug for Embedded {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let digest = self
            .digest
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        formatter
            .debug_struct("Embedded")
            .field("digest", &digest)
            .field("files", &self.files.len())
            .field("driver", &self.driver.len())
            .finish()
    }
}

/// The sources [`Embedded::install`] installed.
static EMBEDDED: std::sync::OnceLock<Embedded> = std::sync::OnceLock::new();

/// The sources this process carries, when its binary installed them.
#[must_use]
pub fn embedded() -> Option<&'static Embedded> {
    EMBEDDED.get()
}

/// The identity of the Rawr sources this process carries: the installed
/// sources' digest, or zero when it carries none.
#[must_use]
pub fn carried_digest() -> [u8; 32] {
    embedded().map_or([0; 32], |embedded| embedded.digest)
}

/// The files of `rawr-import-driver`'s package this process carries, or
/// `None` when it carries none and reads them from the checkout.
#[must_use]
pub fn driver_files() -> Option<&'static [(&'static str, &'static [u8])]> {
    embedded().map(|embedded| embedded.driver)
}

/// The identity of the Rawr sources this process runs against: the one a
/// runner named at its start ([`identify`]), or the sources it carries
/// ([`Embedded`]). A check keeps what it records under its own digest, and
/// the runner it generates names that digest, so the runner reads what its
/// check kept whichever host's build of the runtime it links (#1606).
#[must_use]
pub fn digest() -> [u8; 32] {
    IDENTIFIED.get().copied().unwrap_or_else(carried_digest)
}

/// Name the Rawr sources a runner was generated against, before it reads
/// anything a check of them kept. Only the first call counts.
pub fn identify(digest: [u8; 32]) {
    let _ = IDENTIFIED.set(digest);
}

/// The digest [`identify`] named.
static IDENTIFIED: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();
