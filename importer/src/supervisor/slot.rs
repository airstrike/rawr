//! Move-only whole-process last-good admission.

use crate::process::hot;
use crate::runner::{Generated, Manifest};

/// The supervisor's current admitted runner, separate from in-process reload.
pub struct Slot<B> {
    current: Option<crate::process::Candidate<crate::process::Admitted, B>>,
    newest_miss: Option<rawr_import_model::supervisor::Revision>,
}

/// Result of trying to install a cold candidate against the latest miss gate.
pub enum Installation<B> {
    Installed(Option<crate::process::Candidate<crate::process::Admitted, B>>),
    Obsolete(crate::process::Candidate<crate::process::Admitted, B>),
}

impl<B> Slot<B> {
    /// Borrow watch obligations from the actual owned native artifact.
    pub fn native_watch(
        &self,
    ) -> Result<
        impl Iterator<Item = rawr_import_model::input::proof::Watch> + '_,
        crate::process::RunnerError,
    > {
        self.current
            .as_ref()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .native_watch()
    }

    /// The identity of the actual owned native artifact's input proof,
    /// which names its watch obligations ([`Self::native_watch`]).
    pub fn native_fingerprint(
        &self,
    ) -> Result<crate::input::fingerprint::Fingerprint, crate::process::RunnerError> {
        self.current
            .as_ref()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .native_fingerprint()
    }

    /// Why `request` needs another runner than the current one, in one
    /// line, naming no path under `outputs`, the directories builds write;
    /// `None` when the current one serves it, or none runs.
    pub fn native_change(
        &self,
        request: &crate::bridge::GenerationRequestKey<B>,
        outputs: &[std::path::PathBuf],
    ) -> Option<String> {
        self.current
            .as_ref()
            .and_then(|current| current.native_change(request, outputs).ok().flatten())
    }

    pub fn prepare_resident(
        &mut self,
        started: hot::Started,
        revision: rawr_import_model::supervisor::Revision,
        snapshot: &rawr_import_model::supervisor::snapshot::Bytes,
        freshness: super::snapshot::attempt::Freshness,
        observation: &[u8],
    ) -> Result<crate::process::resident::Outcome, crate::process::RunnerError> {
        let result = self
            .current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .prepare_resident(started, revision, snapshot, freshness, observation);
        if result
            .as_ref()
            .is_err_and(crate::process::RunnerError::is_owner_lost)
        {
            drop(self.current.take());
        }
        result
    }

    pub fn commit_resident(
        &mut self,
        prepared: crate::process::resident::Prepared,
    ) -> Result<rawr_import_model::supervisor::GenerationKey, crate::process::RunnerError> {
        let result = self
            .current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .commit_resident(prepared);
        if result
            .as_ref()
            .is_err_and(crate::process::RunnerError::is_owner_lost)
        {
            drop(self.current.take());
        }
        result
    }

    pub fn abort_resident(
        &mut self,
        prepared: crate::process::resident::Prepared,
    ) -> Result<(), crate::process::RunnerError> {
        let result = self
            .current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .abort_resident(prepared);
        if result
            .as_ref()
            .is_err_and(crate::process::RunnerError::is_owner_lost)
        {
            drop(self.current.take());
        }
        result
    }

    /// Create an empty process route before cold bootstrap.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            current: None,
            newest_miss: None,
        }
    }

    /// Move one fully admitted candidate into the live route and return the
    /// exact retired process owner without running retirement under a lock.
    pub fn install(
        &mut self,
        candidate: crate::process::Candidate<crate::process::Admitted, B>,
    ) -> Option<crate::process::Candidate<crate::process::Admitted, B>> {
        self.newest_miss = None;
        self.current.replace(candidate)
    }

    /// Install only a candidate built from the newest coalesced miss. An
    /// obsolete candidate is returned without disturbing the last-good route.
    pub fn install_latest(
        &mut self,
        candidate: crate::process::Candidate<crate::process::Admitted, B>,
    ) -> Installation<B> {
        if self
            .newest_miss
            .is_some_and(|revision| revision != candidate.revision())
        {
            return Installation::Obsolete(candidate);
        }
        self.newest_miss = None;
        Installation::Installed(self.current.replace(candidate))
    }

    /// The cold replacement for `revision`'s miss failed before it ran, as a
    /// native build that fails does (#1892): no replacement is owed for it
    /// any more, so the next save begins on the current owner, whose own
    /// compile says whether its build covers that save. A newer miss stays
    /// owed.
    pub fn forget_miss(&mut self, revision: rawr_import_model::supervisor::Revision) {
        if self.newest_miss == Some(revision) {
            self.newest_miss = None;
        }
    }

    /// Borrow the complete identity of the current route.
    #[must_use]
    pub fn key(&self) -> Option<rawr_import_model::supervisor::GenerationKey> {
        self.current.as_ref().map(crate::process::Candidate::key)
    }

    /// Admit a same-surface request inside the current runner or preserve the
    /// complete inputs for one cold replacement when no compatible runner exists.
    pub fn compile(
        &mut self,
        request: crate::bridge::GenerationRequestKey<B>,
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
        generator: crate::bridge::Generator<B>,
    ) -> Result<hot::Outcome<B>, crate::process::RunnerError>
    where
        B: rawr_import_model::surface::Runner,
    {
        match self.prepare_compile(request, snapshot, generator)? {
            hot::Preparation::Prepared(prepared) => {
                self.commit_compile(prepared).map(hot::Outcome::Hit)
            }
            hot::Preparation::Miss(miss) => Ok(hot::Outcome::Miss(miss)),
        }
    }

    /// Begin on the current live owner unless a cold replacement is already pending.
    pub fn begin_compile(&mut self) -> Result<Option<hot::Started>, crate::process::RunnerError> {
        if self.newest_miss.is_some() {
            return Ok(None);
        }
        let result = self
            .current
            .as_mut()
            .map(|current| current.begin_compile())
            .transpose();
        if result.as_ref().is_err_and(|error| error.is_owner_lost()) {
            drop(self.current.take());
        }
        result
    }

    /// Cancel the original early request, if this lane had a reusable owner.
    pub fn cancel_compile(
        &mut self,
        started: Option<hot::Started>,
    ) -> Result<(), crate::process::RunnerError> {
        let Some(started) = started else {
            return Ok(());
        };
        let result = self
            .current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .cancel_compile(started);
        if result.as_ref().is_err_and(|error| error.is_owner_lost()) {
            drop(self.current.take());
        }
        result
    }

    /// Prepare complete inputs using a newly captured request.
    pub fn prepare_compile(
        &mut self,
        request: crate::bridge::GenerationRequestKey<B>,
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
        generator: crate::bridge::Generator<B>,
    ) -> Result<hot::Preparation<B>, crate::process::RunnerError>
    where
        B: rawr_import_model::surface::Runner,
    {
        let started = self.begin_compile()?;
        self.prepare_started_compile(started, request, snapshot, None, generator)
    }

    /// Bind prepared inputs to the child request captured before parent
    /// work, its sources made by `generator`.
    pub fn prepare_started_compile(
        &mut self,
        started: Option<hot::Started>,
        request: crate::bridge::GenerationRequestKey<B>,
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
        observation: Option<&[u8]>,
        generator: crate::bridge::Generator<B>,
    ) -> Result<hot::Preparation<B>, crate::process::RunnerError>
    where
        B: rawr_import_model::surface::Runner,
    {
        let revision = request.revision();
        let outcome = match started {
            Some(started) => {
                let result = self
                    .current
                    .as_mut()
                    .ok_or(crate::process::RunnerError::NoCurrent)?
                    .prepare_started_compile(started, request, snapshot, observation, generator);
                match result {
                    Ok(outcome) => outcome,
                    Err(error) => {
                        if error.is_owner_lost() {
                            drop(self.current.take());
                        }
                        return Err(error);
                    }
                }
            }
            None => hot::Preparation::Miss(hot::Miss::new(request, snapshot)),
        };
        if matches!(outcome, hot::Preparation::Miss(_)) {
            self.newest_miss = self.newest_miss.max(Some(revision));
        }
        Ok(outcome)
    }

    /// Grow the current runner to `next` with a piece built under
    /// `directory` (D1149).
    pub fn grow(
        &mut self,
        next: &Manifest<Generated, B>,
        directory: &std::path::Path,
    ) -> Result<(), crate::process::RunnerError> {
        let result = self
            .current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .grow(next, directory);
        if result
            .as_ref()
            .is_err_and(crate::process::RunnerError::is_owner_lost)
        {
            drop(self.current.take());
        }
        // The running runner answers the miss itself now.
        if result.is_ok() {
            self.newest_miss = None;
        }
        result
    }

    /// What a piece that grows the current runner builds from
    /// ([`crate::process::runner::PieceBase`]).
    pub fn piece_base(
        &self,
    ) -> Result<crate::process::runner::PieceBase, crate::process::RunnerError> {
        self.current
            .as_ref()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .piece_base()
    }

    /// Grow the current runner to `next` with `piece`, built from `base`
    /// on any thread, as [`Self::grow`] grows it with one it builds.
    pub fn grow_by(
        &mut self,
        next: &Manifest<Generated, B>,
        base: &crate::process::runner::PieceBase,
        piece: std::path::PathBuf,
    ) -> Result<(), crate::process::RunnerError> {
        let result = self
            .current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .grow_by(next, base, piece);
        if result
            .as_ref()
            .is_err_and(crate::process::RunnerError::is_owner_lost)
        {
            drop(self.current.take());
        }
        if result.is_ok() {
            self.newest_miss = None;
        }
        result
    }

    /// Compile a save against the build [`Self::grow`] grew the current
    /// runner to. A compile that fails gives the build back.
    pub fn prepare_grown_compile(
        &mut self,
        started: hot::Started,
        manifest: Manifest<Generated, B>,
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
        observation: Option<&[u8]>,
    ) -> Result<hot::Prepared<B>, hot::Ungrown<B>>
    where
        B: rawr_import_model::surface::Runner,
    {
        let Some(current) = self.current.as_mut() else {
            return Err(hot::Ungrown {
                error: crate::process::RunnerError::NoCurrent,
                manifest: Box::new(manifest),
            });
        };
        let result = current.prepare_grown_compile(started, manifest, snapshot, observation);
        if result
            .as_ref()
            .is_err_and(|ungrown| ungrown.error.is_owner_lost())
        {
            drop(self.current.take());
        }
        result
    }

    /// Commit one externally admitted same-process preparation.
    pub fn commit_compile(
        &mut self,
        prepared: hot::Prepared<B>,
    ) -> Result<rawr_import_model::supervisor::GenerationKey, crate::process::RunnerError> {
        let result = self
            .current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .commit_compile(prepared);
        if result
            .as_ref()
            .is_err_and(crate::process::RunnerError::is_owner_lost)
        {
            drop(self.current.take());
        }
        result
    }

    /// Abort one externally revoked same-process preparation without changing
    /// the current generation.
    pub fn abort_compile(
        &mut self,
        prepared: hot::Prepared<B>,
    ) -> Result<(), crate::process::RunnerError> {
        let result = self
            .current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .abort_compile(prepared);
        if result
            .as_ref()
            .is_err_and(crate::process::RunnerError::is_owner_lost)
        {
            drop(self.current.take());
        }
        result
    }

    /// Send one bounded message through the current admitted profile route.
    pub fn message<M: rawr_import_model::profile::message::Message>(
        &mut self,
        message: M,
    ) -> Result<rawr_import_model::profile::message::Envelope<M>, crate::process::RunnerError> {
        self.current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .message(message)
    }

    /// Start the current admitted live lifecycle.
    pub fn start(&mut self) -> Result<(), crate::process::RunnerError> {
        self.current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .start()
    }

    /// Atomically replace the durable Live and LastGood store roles with the
    /// current admitted runner's exact transitive closure.
    pub fn pin_current_live_last_good(&mut self) -> Result<(), crate::node::Error> {
        self.current
            .as_mut()
            .ok_or(crate::node::Error::State(
                "runner slot has no current generation to pin",
            ))?
            .pin_live_last_good()
    }

    /// Execute the current admitted one-shot snapshot lifecycle.
    pub fn snapshot(&mut self) -> Result<Box<[u8]>, crate::process::RunnerError> {
        let result = self
            .current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .snapshot();
        if result
            .as_ref()
            .is_err_and(crate::process::RunnerError::is_owner_lost)
        {
            drop(self.current.take());
        }
        result
    }

    /// Forward one bounded rendered diagnostic to the current live owner.
    pub fn report(&mut self, report: &str) -> Result<(), crate::process::RunnerError> {
        self.current
            .as_mut()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .report(report)
    }

    /// Reap and retire the current child after its native window closes.
    pub fn reap_if_exited(&mut self) -> Result<bool, crate::process::RunnerError> {
        let exited = match self.current.as_mut() {
            Some(current) => current.reap_if_exited()?,
            None => return Ok(true),
        };
        if exited {
            drop(self.current.take());
        }
        Ok(exited)
    }

    /// Whether the current runner exited on its own, its program ended:
    /// [`Self::reap_if_exited`] says how.
    #[must_use]
    pub fn exited(&self) -> bool {
        self.current
            .as_ref()
            .is_some_and(crate::process::Candidate::exited)
    }

    /// Validate a queued message against the current exact profile route.
    pub fn validate_message<M>(
        &self,
        envelope: &rawr_import_model::profile::message::Envelope<M>,
    ) -> Result<(), crate::process::RunnerError> {
        self.current
            .as_ref()
            .ok_or(crate::process::RunnerError::NoCurrent)?
            .validate_message(envelope)
    }

    /// Remove the current process for explicit shutdown.
    pub fn take(&mut self) -> Option<crate::process::Candidate<crate::process::Admitted, B>> {
        self.current.take()
    }
}

impl<B> Default for Slot<B> {
    fn default() -> Self {
        Self::new()
    }
}
