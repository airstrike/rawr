//! Authenticated Unix-socket runner process ownership and staged handshake.

use std::fs::{self, File};
use std::io::{IsTerminal as _, Read as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use super::hot;
use crate::runner::{Built, Generated, Manifest};

#[cfg(unix)]
use std::os::unix::ffi::OsStrExt as _;
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
#[cfg(unix)]
use std::os::unix::process::CommandExt as _;

static SOCKET_ID: AtomicU64 = AtomicU64::new(1);
/// How often the owner looks for a runner's exit while it waits for the
/// runner to connect.
const CONNECT_POLL: Duration = Duration::from_millis(2);
const WORK_PROGRESS_LIMIT: u8 = 16;
const WORK_PROGRESS_BYTES: usize = 32 + 16 + 3;

mod resident;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
enum WorkOperation {
    Prepare = 1,
    Admit = 2,
    Compile = 3,
    Snapshot = 4,
}

impl WorkOperation {
    const fn permits(self, stage: u8) -> bool {
        match self {
            Self::Prepare => matches!(stage, 1..=6),
            Self::Admit => matches!(stage, 7 | 8),
            Self::Compile => matches!(stage, 1..=5 | 8 | 9),
            Self::Snapshot => stage == 10,
        }
    }
}

struct ProgressState {
    key: [u8; 32],
    nonce: [u8; 16],
    operation: WorkOperation,
    ordinal: u8,
    stage: u8,
}

impl ProgressState {
    const fn new(key: [u8; 32], nonce: [u8; 16], operation: WorkOperation) -> Self {
        Self {
            key,
            nonce,
            operation,
            ordinal: 0,
            stage: 0,
        }
    }

    fn observe(&mut self, payload: &[u8]) -> Result<(), Error> {
        if payload.len() != WORK_PROGRESS_BYTES
            || payload[..32] != self.key
            || payload[32..48] != self.nonce
            || payload[48] != self.operation as u8
        {
            return Err(Error::WorkProgress("identity"));
        }
        let ordinal = payload[49];
        let stage = payload[50];
        if ordinal == 0 || ordinal > WORK_PROGRESS_LIMIT {
            return Err(Error::WorkProgress("cardinality"));
        }
        if ordinal != self.ordinal.saturating_add(1) {
            return Err(Error::WorkProgress("ordinal"));
        }
        if stage <= self.stage || !self.operation.permits(stage) {
            return Err(Error::WorkProgress("stage"));
        }
        self.ordinal = ordinal;
        self.stage = stage;
        Ok(())
    }
}

/// Owner of one safe runtime-socket directory.
pub struct Owner {
    root: PathBuf,
    project: PathBuf,
    /// The project's `target/rawr`, where a runner keeps what it compiled
    /// for the next one (#1638).
    rawr: PathBuf,
    lifecycle: Lifecycle,
    program: Option<Arguments>,
    /// The build target each runner this owner starts is a generation of.
    target: crate::store::Target,
    /// Told each runner's process id as it spawns.
    spawned: Option<Box<dyn Fn(u32) + Send>>,
    /// The sources' digest of the rawr whose checks keep the records of
    /// what runs from source, which each runner's rounds keep theirs under
    /// (D1140.2).
    records_build: Option<Box<str>>,
}

/// What a program `rawr run` runs gets as `cargo run` gives it (D500.1):
/// its name as its first argument, the arguments after `--`, and stdin.
#[derive(Clone, Debug, Default)]
pub struct Arguments {
    /// The first argument, the path of the binary `cargo run` would run.
    pub name: std::ffi::OsString,
    /// The arguments after `--`.
    pub arguments: Vec<std::ffi::OsString>,
    /// What the owner adds to each runner's command before it spawns, such
    /// as the program's reload stream. It sets no hook to run in the
    /// child: one would make std fork this process instead of using
    /// `posix_spawn`.
    pub prepare: Option<fn(&mut Command)>,
    /// Where the program's output also goes as the owner copies it to its
    /// own stdout and stderr, when the program doesn't write to a terminal
    /// itself. It answers whether it took the bytes in place of the
    /// owner's own stream, which then doesn't get them.
    pub output: Option<fn(Stream, &[u8]) -> bool>,
}

/// Closed generated-runner product lifecycle fixed before process admission.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lifecycle {
    Check,
    Run,
    Preview,
    SnapshotCheck,
    SnapshotUpdate,
}

/// Candidate whose manifest and capability handshake succeeded.
pub struct Spawned {
    _private: (),
}

/// Side-effect-free snapshot preparation completed.
pub struct Prepared {
    _private: (),
}

/// A single-use generation capability was accepted.
pub struct Activated {
    _private: (),
}

/// The route swap was acknowledged by the candidate.
pub struct Admitted {
    _private: (),
}

/// Opaque process-group ownership indexed by handshake state.
pub struct Candidate<P, B> {
    inner: Option<Inner<B>>,
    _phase: P,
}

struct Inner<B> {
    child: super::ownership::Child,
    stream: UnixStream,
    key: rawr_import_model::supervisor::GenerationKey,
    epoch: rawr_import_model::supervisor::Epoch,
    // `None` only once [`Candidate::retire_keeping_manifest`] took it, as
    // that consumes the candidate.
    manifest: Option<Manifest<Built, B>>,
    // The embedded carrier cannot change when ordinary hot metadata advances.
    resident_carrier: [u8; 32],
    route: Option<rawr_import_model::profile::activation::Route>,
    sequence: rawr_import_model::profile::message::Sequence,
    stdout: Option<thread::JoinHandle<std::io::Result<Box<[u8]>>>>,
    stderr: Option<thread::JoinHandle<std::io::Result<Box<[u8]>>>>,
    reaped: bool,
    /// The status the runner exited with on its own, once this process saw
    /// it: its program ended, whether between exchanges or during one.
    exited: Option<std::process::ExitStatus>,
    lifecycle: Lifecycle,
    target: crate::store::Target,
    started: bool,
    observed: bool,
    hot_sequence: u64,
    /// The files of the build the runner's floor was built from, once a
    /// grown piece (D1149) serves the builds it compiles: each piece grows
    /// the floor, whatever piece served the last build.
    floor: Option<Box<[rawr_import_model::runner::manifest::File]>>,
}

impl Lifecycle {
    const fn code(self) -> &'static str {
        match self {
            Self::Check => "check",
            Self::Run => "run",
            Self::Preview => "preview",
            Self::SnapshotCheck => "snapshot-check",
            Self::SnapshotUpdate => "snapshot-update",
        }
    }
}

impl Owner {
    /// Create and seal an owner-only bounded socket directory while retaining
    /// `runtime_root` as the generated product context.
    #[cfg(unix)]
    pub fn new(runtime_root: &Path) -> Result<Self, Error> {
        Self::for_lifecycle(runtime_root, Lifecycle::Check)
    }

    /// Create one runner owner with a product mode sealed before spawn.
    #[cfg(unix)]
    pub fn for_lifecycle(runtime_root: &Path, lifecycle: Lifecycle) -> Result<Self, Error> {
        let runtime_root = fs::canonicalize(runtime_root).map_err(|source| Error::Io {
            operation: "canonicalize runner runtime root",
            path: runtime_root.to_path_buf(),
            source,
        })?;
        let socket_base = fs::canonicalize("/tmp").map_err(|source| Error::Io {
            operation: "canonicalize runner socket base",
            path: PathBuf::from("/tmp"),
            source,
        })?;
        let nonce = hex(&random()?);
        let root = socket_base.join(format!(".rawr-r-{}-{}", std::process::id(), &nonce[..16]));
        fs::DirBuilder::new()
            .mode(0o700)
            .create(&root)
            .map_err(|source| Error::Io {
                operation: "create exclusive runner socket directory",
                path: root.clone(),
                source,
            })?;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).map_err(|source| {
            Error::Io {
                operation: "seal runner socket directory mode",
                path: root.clone(),
                source,
            }
        })?;
        let mode = fs::symlink_metadata(&root)
            .map_err(|source| Error::Io {
                operation: "revalidate runner socket directory",
                path: root.clone(),
                source,
            })?
            .permissions()
            .mode()
            & 0o777;
        if mode != 0o700 {
            return Err(Error::SocketMode { actual: mode });
        }
        Ok(Self {
            root,
            rawr: rawr_location::rawr_directory_here(&runtime_root),
            project: runtime_root,
            lifecycle,
            program: None,
            target: crate::store::Target::UNNAMED,
            spawned: None,
            records_build: None,
        })
    }

    /// Give each runner `rawr run` starts `program`'s arguments and this
    /// process's stdin. When stdin is the terminal this process has in the
    /// foreground, the runner's process group gets it while it runs, so it
    /// can read it, and this process takes it back when the runner ends.
    /// That takes it back from the background, so the caller blocks
    /// `SIGTTOU` on the thread that owns the runner.
    #[must_use]
    pub fn with_program(mut self, program: Arguments) -> Self {
        self.program = Some(program);
        self
    }

    /// Name the build target the runners this owner starts are
    /// generations of, so each target keeps its own current generation in
    /// the store (#1407).
    #[must_use]
    pub fn with_target(mut self, target: crate::store::Target) -> Self {
        self.target = target;
        self
    }

    /// Have each runner this owner starts keep the records of what runs
    /// from source under `build`, the sources' digest of the rawr whose
    /// checks read them, where its own prebuilt rawr has a digest of its
    /// own: a check then reads what a runner's round found, and a runner's
    /// write keeps what the check found (D1140.2).
    #[must_use]
    pub fn with_records_build(mut self, build: &str) -> Self {
        self.records_build = Some(build.into());
        self
    }

    /// Tell `spawned` the process id of each runner this owner starts, as
    /// it starts: the owner's watcher wakes when that process ends.
    pub fn on_spawn(&mut self, spawned: impl Fn(u32) + Send + 'static) {
        self.spawned = Some(Box::new(spawned));
    }

    #[cfg(not(unix))]
    pub fn new(_runtime_root: &Path) -> Result<Self, Error> {
        Err(Error::Unsupported)
    }

    #[cfg(not(unix))]
    pub fn for_lifecycle(_runtime_root: &Path, _lifecycle: Lifecycle) -> Result<Self, Error> {
        Err(Error::Unsupported)
    }
}

#[cfg(unix)]
impl Drop for Owner {
    fn drop(&mut self) {
        let _ = fs::remove_dir(&self.root);
    }
}

impl<B> Manifest<Built, B> {
    /// Spawn and authenticate one new whole-process epoch.
    #[cfg(unix)]
    pub fn spawn(
        mut self,
        epoch: rawr_import_model::supervisor::Epoch,
        process: &Owner,
    ) -> Result<Candidate<Spawned, B>, Error> {
        self.revalidate_native()?;
        self.bind_target(process.target);
        let key = rawr_import_model::supervisor::GenerationKey::seal(
            self.generated.build_request_key(),
            self.request.snapshot(),
            self.request.canonical(),
            self.revision,
            epoch,
            &self.native_identity(),
        );
        let carrier = self.generated.carrier()?;
        // A build a piece grew runs the floor's executable, which holds the
        // floor's carrier, and gets the piece again before it compiles.
        let grown = self.grown().cloned();
        let compiled = grown
            .as_ref()
            .map_or_else(|| carrier.clone(), |grown| grown.floor.clone());
        let socket = socket_path(&process.root)?;
        let listener = UnixListener::bind(&socket).map_err(|source| Error::Io {
            operation: "bind runner protocol socket",
            path: socket.clone(),
            source,
        })?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).map_err(|source| {
            Error::Io {
                operation: "seal runner protocol socket mode",
                path: socket.clone(),
                source,
            }
        })?;
        let mode = fs::symlink_metadata(&socket)
            .map_err(|source| Error::Io {
                operation: "revalidate runner protocol socket",
                path: socket.clone(),
                source,
            })?
            .permissions()
            .mode()
            & 0o777;
        if mode != 0o600 {
            let _ = fs::remove_file(&socket);
            return Err(Error::ProtocolSocketMode { actual: mode });
        }
        listener.set_nonblocking(true).map_err(|source| Error::Io {
            operation: "configure runner protocol listener",
            path: socket.clone(),
            source,
        })?;
        let capability = random()?;
        let mut command = Command::new(self.artifact().executable());
        // A program `rawr run` runs sees the environment `cargo run` would
        // give it; every other lifecycle starts from none.
        if process.lifecycle != Lifecycle::Run {
            command.env_clear();
        }
        command
            .env("RAWR_PROTOCOL_SOCKET", &socket)
            .env("RAWR_PROTOCOL_CAPABILITY", hex(&capability))
            .env("RAWR_GENERATION_KEY", hex(key.as_bytes()))
            .env("RAWR_RUNNER_LIFECYCLE", process.lifecycle.code())
            .env("RAWR_PROJECT_ROOT", &process.project)
            .env("RAWR_DIRECTORY", &process.rawr)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0);
        let program = process
            .program
            .as_ref()
            .filter(|_| process.lifecycle == Lifecycle::Run);
        if let Some(program) = program {
            command
                .arg0(&program.name)
                .args(&program.arguments)
                .stdin(Stdio::inherit());
            // At a terminal, the program writes to it itself, so it sees a
            // terminal as under `cargo run` (D534.5). The protocol has its
            // own socket. A failure's stderr is then on the screen, not in
            // the error.
            if std::io::stdout().is_terminal() {
                command.stdout(Stdio::inherit());
            }
            if std::io::stderr().is_terminal() {
                command.stderr(Stdio::inherit());
            }
            if let Some(prepare) = program.prepare {
                prepare(&mut command);
            }
        }
        if let Some(build) = &process.records_build {
            command.env("RAWR_RECORDS_BUILD", &**build);
        }
        // A toolchain other than the pinned nightly has its own std table.
        if let Some(table) = crate::cargo::toolchain::std_table() {
            command.env("RAWR_STD_TABLE", table);
        }
        // The crates' indexes the owner's checks keep, which the runner's
        // own rounds read (D1140.2) under the owner's lease of the format.
        #[cfg(feature = "rustc-driver")]
        if let Some(indexes) = crate::bindings::format::crate_indexes_here() {
            command.env("RAWR_CRATE_INDEXES", indexes);
        }
        // One preview rendered alone (`rawr mcp`'s `render_preview`).
        if let (Lifecycle::SnapshotCheck | Lifecycle::SnapshotUpdate, Some(selection)) =
            (process.lifecycle, std::env::var_os("RAWR_SNAPSHOT_ONLY"))
        {
            command.env("RAWR_SNAPSHOT_ONLY", selection);
        }
        let mut child = if program.is_some() {
            super::ownership::Child::spawn_with_terminal(&mut command)
        } else {
            super::ownership::Child::spawn(&mut command)
        }
        .map_err(resource_error)?;
        let evidence_spawned_ns = crate::metrics::monotonic_ns();
        let runner_pid = child.id();
        if let Some(spawned) = &process.spawned {
            spawned(runner_pid);
        }
        crate::metrics::record_process(crate::metrics::ProcessKind::Runner);
        crate::metrics::record_milestone(crate::metrics::Milestone::RunnerSpawned);
        // What a program writes to the terminal itself has no log.
        let stdout = child.stdout();
        let stderr = child.stderr();
        if program.is_none() && (stdout.is_none() || stderr.is_none()) {
            terminate(&mut child);
            let _ = fs::remove_file(&socket);
            return Err(Error::MissingLog(if stdout.is_none() {
                "stdout"
            } else {
                "stderr"
            }));
        }
        // `rawr run` shows what the program prints as it prints it.
        let forward = process.lifecycle == Lifecycle::Run;
        let observe = program.and_then(|program| program.output);
        let forwarded = |stream| {
            forward.then_some(Forward {
                stream,
                also: observe,
            })
        };
        let (out, err) = (forwarded(Stream::Stdout), forwarded(Stream::Stderr));
        let stdout = stdout.map(|stdout| thread::spawn(move || tail(stdout, out)));
        let stderr = stderr.map(|stderr| thread::spawn(move || tail(stderr, err)));
        let stream = match accept(&listener, &mut child) {
            Ok(stream) => stream,
            Err(error) => {
                terminate(&mut child);
                let _ = fs::remove_file(&socket);
                return Err(error);
            }
        };
        fs::remove_file(&socket).map_err(|source| Error::Io {
            operation: "remove accepted runner socket",
            path: socket,
            source,
        })?;
        if let Err(source) = stream.set_nonblocking(false) {
            let failure = Error::ProtocolIo(source);
            let cleanup = child.terminate();
            if child.is_reaped() {
                let _ = stdout.map(thread::JoinHandle::join);
                let _ = stderr.map(thread::JoinHandle::join);
            }
            return match cleanup {
                Ok(()) => Err(failure),
                Err(cleanup) => Err(Error::OwnerLost {
                    reason: format!("{failure}; runner cleanup failed: {cleanup}").into_boxed_str(),
                }),
            };
        }
        let mut inner = Inner {
            child,
            stream,
            key,
            epoch,
            resident_carrier: rawr_import_model::runner::manifest::carrier_identity(&compiled),
            manifest: Some(self),
            route: None,
            sequence: rawr_import_model::profile::message::Sequence::first(),
            stdout,
            stderr,
            reaped: false,
            exited: None,
            lifecycle: process.lifecycle,
            target: process.target,
            started: false,
            observed: false,
            hot_sequence: 0,
            floor: None,
        };
        let authentication = guarded(&mut inner, |inner| {
            rawr_import_model::protocol::receive(&mut inner.stream).map_err(Error::from)
        })?;
        if !authenticates(&authentication, &capability, &compiled) {
            return Err(Error::Authentication);
        }
        if let Some(grown) = &grown {
            let fingerprint = resident::offer_piece_to(&mut inner, &grown.piece)?;
            if fingerprint != *inner.manifest().request.fingerprint().as_bytes() {
                return Err(Error::PieceRefused(
                    "the piece's surface is not the build's".into(),
                ));
            }
            inner.floor = Some(inner.manifest().files.clone());
            inner.resident_carrier =
                rawr_import_model::runner::manifest::carrier_identity(&carrier);
        }
        crate::metrics::record_runner_owned(&crate::metrics::runner::Owned {
            runner_pid,
            runner_uid: rustix::process::geteuid().as_raw(),
            build_request: *inner.manifest().generated.build_request_key().as_bytes(),
            generated_manifest: inner.manifest().generated.digest(),
            generation_key: *inner.key.as_bytes(),
            epoch: inner.epoch.get(),
            artifact: inner.manifest().native_identity(),
            executable_digest: inner.manifest().artifact().executable_digest(),
            executable_bytes: inner.manifest().artifact().executable_bytes(),
            executable_path: inner
                .manifest()
                .artifact()
                .executable()
                .as_os_str()
                .as_bytes()
                .into(),
            spawned_ns: evidence_spawned_ns,
        });
        Ok(Candidate {
            inner: Some(inner),
            _phase: Spawned { _private: () },
        })
    }

    #[cfg(not(unix))]
    pub fn spawn(
        self,
        _epoch: rawr_import_model::supervisor::Epoch,
        _process: &Owner,
    ) -> Result<Candidate<Spawned, B>, Error> {
        let _ = self;
        Err(Error::Unsupported)
    }
}

impl<B> Candidate<Spawned, B> {
    /// Send exact snapshot bytes and require an equal-key preparation receipt.
    pub fn prepare(
        mut self,
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
    ) -> Result<Candidate<Prepared, B>, Error> {
        let expected = self
            .inner
            .as_ref()
            .ok_or(Error::Consumed)?
            .manifest()
            .request
            .snapshot();
        if !snapshot.matches(expected) {
            return Err(Error::Snapshot(
                rawr_import_model::supervisor::snapshot::Error::Mismatch,
            ));
        }
        let mut inner = self.take()?;
        let key = *inner.key.as_bytes();
        let nonce = transition_nonce()?;
        let mut payload = Vec::from(inner.key.as_bytes().as_slice());
        payload.extend_from_slice(&nonce);
        payload.extend_from_slice(inner.manifest().profile.value().application_semantic());
        payload.extend_from_slice(&snapshot.into_inner());
        let mut expected = Vec::from(key);
        expected.extend_from_slice(&nonce);
        work_exchange(
            &mut inner,
            rawr_import_model::protocol::Tag::Prepare,
            payload,
            rawr_import_model::protocol::Tag::Prepared,
            &expected,
            ProgressState::new(key, nonce, WorkOperation::Prepare),
        )?;
        crate::metrics::record_milestone(crate::metrics::Milestone::Prepared);
        Ok(Candidate {
            inner: Some(inner),
            _phase: Prepared { _private: () },
        })
    }
}

impl<B> Candidate<Prepared, B> {
    /// Consume a generation-bound capability and require its exact receipt.
    pub fn activate(
        mut self,
        capability: rawr_import_model::supervisor::activation::Capability,
    ) -> Result<Candidate<Activated, B>, Error> {
        let mut inner = self.take()?;
        let (capability, receipt) = capability.consume(inner.key)?;
        let route = rawr_import_model::profile::activation::Route::new(inner.key, receipt);
        let mut payload = Vec::from(inner.key.as_bytes().as_slice());
        payload.extend_from_slice(&capability);
        payload.extend_from_slice(receipt.as_bytes());
        let mut expected = Vec::from(inner.key.as_bytes().as_slice());
        expected.extend_from_slice(receipt.as_bytes());
        exchange(
            &mut inner,
            rawr_import_model::protocol::Tag::Activate,
            payload,
            rawr_import_model::protocol::Tag::Activated,
            &expected,
        )?;
        crate::metrics::record_milestone(crate::metrics::Milestone::Activated);
        inner.route = Some(route);
        Ok(Candidate {
            inner: Some(inner),
            _phase: Activated { _private: () },
        })
    }
}

impl<B> Candidate<Activated, B> {
    /// Acknowledge the atomic routing swap for this exact generation.
    pub fn admit(mut self) -> Result<Candidate<Admitted, B>, Error> {
        let mut inner = self.take()?;
        let route = inner.route.ok_or(Error::MissingRoute)?;
        if route.key() != inner.key {
            return Err(Error::Stale);
        }
        let key = *inner.key.as_bytes();
        let nonce = transition_nonce()?;
        let mut payload = Vec::from(key);
        payload.extend_from_slice(&nonce);
        let mut expected = Vec::from(key);
        expected.extend_from_slice(&nonce);
        work_exchange(
            &mut inner,
            rawr_import_model::protocol::Tag::Admit,
            payload,
            rawr_import_model::protocol::Tag::Admitted,
            &expected,
            ProgressState::new(key, nonce, WorkOperation::Admit),
        )?;
        crate::metrics::record_milestone(crate::metrics::Milestone::Admitted);
        Ok(Candidate {
            inner: Some(inner),
            _phase: Admitted { _private: () },
        })
    }
}

impl<B> Candidate<Admitted, B> {
    pub(crate) fn restore_prepared_read_set(
        &mut self,
        read_set: crate::node::read_set::Prepared,
    ) -> Result<(), crate::node::Error> {
        self.inner
            .as_mut()
            .ok_or(crate::node::Error::State(
                "admitted runner lost its manifest before read-set retention",
            ))?
            .manifest_mut()
            .restore_prepared_read_set(read_set)
    }

    pub(crate) fn pin_live_last_good(&mut self) -> Result<(), crate::node::Error> {
        self.inner
            .as_mut()
            .ok_or(crate::node::Error::State(
                "admitted runner lost its manifest before pin promotion",
            ))?
            .manifest_mut()
            .pin_live_last_good()
    }

    /// Establish child observation before final parent validation and startup.
    /// `current` says what proves the runner's read set current once it
    /// observes: a walk of it now, or the caller's watcher (#1755).
    pub fn observe_initial(
        &mut self,
        bytes: &[u8],
        current: crate::supervisor::bootstrap::Current,
    ) -> Result<(), Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        if inner.started
            || inner.observed
            || !matches!(inner.lifecycle, Lifecycle::Run | Lifecycle::Preview)
        {
            return Err(Error::Lifecycle);
        }
        let key = *inner.key.as_bytes();
        let payload = observation_payload(&key, bytes)?;
        exchange(
            inner,
            rawr_import_model::protocol::Tag::ObserveInitial,
            payload,
            rawr_import_model::protocol::Tag::InitialObserved,
            &key,
        )?;
        inner.observed = true;
        // The child request is already captured and its observer can revoke it
        // throughout this full validation and the remaining startup/pin work:
        // this is the start's one walk of its closure (#1760). A new process
        // of a runner whose inputs the caller watched since an earlier
        // process's walk, and saw none change, needs none (#1755).
        if current == crate::supervisor::bootstrap::Current::Walked {
            inner.manifest().revalidate_complete()?;
        }
        Ok(())
    }

    /// Start the already-admitted live application or preview lifecycle.
    pub fn start(&mut self) -> Result<(), Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        if inner.started || !matches!(inner.lifecycle, Lifecycle::Run | Lifecycle::Preview) {
            return Err(Error::Lifecycle);
        }
        let key = *inner.key.as_bytes();
        // A runner spawned while the one it replaces had the terminal gets
        // it now, once that one has ended.
        inner.child.claim_terminal();
        exchange(
            inner,
            rawr_import_model::protocol::Tag::Start,
            key.to_vec(),
            rawr_import_model::protocol::Tag::Started,
            &key,
        )?;
        inner.started = true;
        crate::metrics::record_milestone(crate::metrics::Milestone::Started);
        Ok(())
    }

    /// Execute one admitted deterministic snapshot mode and return only its
    /// bounded profile-owned outcome bytes.
    pub fn snapshot(&mut self) -> Result<Box<[u8]>, Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        if inner.started
            || !matches!(
                inner.lifecycle,
                Lifecycle::SnapshotCheck | Lifecycle::SnapshotUpdate
            )
        {
            return Err(Error::Lifecycle);
        }
        let key = *inner.key.as_bytes();
        let nonce = transition_nonce()?;
        let mut payload = Vec::from(key);
        payload.extend_from_slice(&nonce);
        let response = match work_request(
            inner,
            rawr_import_model::protocol::Tag::Snapshot,
            payload,
            ProgressState::new(key, nonce, WorkOperation::Snapshot),
        ) {
            Ok(response) => response,
            Err(error) => return Err(terminal_owner_loss(inner, error)),
        };
        snapshot_outcome(response, &key, &nonce)
    }

    /// Publish one bounded rendered diagnostic to a live last-good owner.
    pub fn report(&mut self, report: &str) -> Result<(), Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        if !inner.started {
            return Err(Error::Lifecycle);
        }
        let mut payload = Vec::from(inner.key.as_bytes().as_slice());
        payload.extend_from_slice(report.as_bytes());
        let key = *inner.key.as_bytes();
        exchange(
            inner,
            rawr_import_model::protocol::Tag::Report,
            payload,
            rawr_import_model::protocol::Tag::Report,
            &key,
        )
    }

    /// Observe and reap a naturally closed live window without signalling it.
    pub fn reap_if_exited(&mut self) -> Result<bool, Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        if inner.reaped {
            // A runner an exchange saw exit ended its program then.
            return inner.exited.map_or(Ok(true), ended);
        }
        let Some(status) = inner.child.try_wait().map_err(resource_error)? else {
            return Ok(false);
        };
        inner.reaped = true;
        inner.exited = Some(status);
        join_logs(inner)?;
        ended(status)
    }

    /// Whether the runner exited on its own: its program ended, and
    /// [`Self::reap_if_exited`] says how.
    #[must_use]
    pub fn exited(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| inner.exited.is_some())
    }

    /// Invoke one exact compiled adapter with a closed move-only value payload.
    pub fn invoke(
        &mut self,
        entry: rawr_import_model::runner::manifest::Entry,
        arguments: Box<[super::value::Value]>,
    ) -> Result<super::value::Value, Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        let expected = usize::try_from(entry.arguments()).map_err(|_| {
            Error::Invocation(super::invoke::Error::Cardinality {
                expected: usize::MAX,
                actual: arguments.len(),
            })
        })?;
        if arguments.len() != expected {
            return Err(Error::Invocation(super::invoke::Error::Cardinality {
                expected,
                actual: arguments.len(),
            }));
        }
        if !inner
            .manifest()
            .generated
            .entries()
            .any(|candidate| candidate == &entry)
        {
            return Err(Error::InvokeRejected(
                super::invoke::Rejection::MissingAdapter,
            ));
        }
        let mut payload = Vec::new();
        let capacity = 100_usize
            .checked_add(arguments.len())
            .ok_or(super::invoke::Error::Limit)?;
        payload
            .try_reserve_exact(capacity)
            .map_err(|_| super::invoke::Error::Allocation)?;
        payload.extend_from_slice(inner.key.as_bytes());
        payload.extend_from_slice(entry.identity());
        payload.extend_from_slice(entry.signature());
        payload.extend_from_slice(&entry.arguments().to_le_bytes());
        for argument in arguments {
            argument.encode(&mut payload)?;
        }
        rawr_import_model::protocol::send(
            &mut inner.stream,
            &rawr_import_model::protocol::Frame::new(
                rawr_import_model::protocol::Tag::Invoke,
                payload.into_boxed_slice(),
            )?,
        )?;
        let response = rawr_import_model::protocol::receive(&mut inner.stream)?;
        if response.payload().len() < 32 || &response.payload()[..32] != inner.key.as_bytes() {
            return Err(Error::Stale);
        }
        match response.tag() {
            rawr_import_model::protocol::Tag::Invoked => {
                let mut input = &response.payload()[32..];
                let value = super::value::Value::decode(&mut input)?;
                if !input.is_empty() {
                    return Err(Error::Invocation(super::invoke::Error::Malformed));
                }
                Ok(value)
            }
            rawr_import_model::protocol::Tag::InvokeRejected if response.payload().len() == 33 => {
                let rejection = super::invoke::Rejection::decode(response.payload()[32])
                    .ok_or(Error::Invocation(super::invoke::Error::Malformed))?;
                Err(Error::InvokeRejected(rejection))
            }
            rawr_import_model::protocol::Tag::Authenticate
            | rawr_import_model::protocol::Tag::Hello
            | rawr_import_model::protocol::Tag::Prepare
            | rawr_import_model::protocol::Tag::Prepared
            | rawr_import_model::protocol::Tag::Activate
            | rawr_import_model::protocol::Tag::Activated
            | rawr_import_model::protocol::Tag::Admit
            | rawr_import_model::protocol::Tag::Admitted
            | rawr_import_model::protocol::Tag::Compile
            | rawr_import_model::protocol::Tag::HotCommit
            | rawr_import_model::protocol::Tag::HotAbort
            | rawr_import_model::protocol::Tag::HotAborted
            | rawr_import_model::protocol::Tag::HotConsumedRejected
            | rawr_import_model::protocol::Tag::HotBegin
            | rawr_import_model::protocol::Tag::HotBegan
            | rawr_import_model::protocol::Tag::HotCancel
            | rawr_import_model::protocol::Tag::HotCancelled
            | rawr_import_model::protocol::Tag::HotObserve
            | rawr_import_model::protocol::Tag::HotObserved
            | rawr_import_model::protocol::Tag::ObserveInitial
            | rawr_import_model::protocol::Tag::InitialObserved
            | rawr_import_model::protocol::Tag::PieceOffer
            | rawr_import_model::protocol::Tag::PieceQueued
            | rawr_import_model::protocol::Tag::PieceRefused
            | rawr_import_model::protocol::Tag::ResidentCompile
            | rawr_import_model::protocol::Tag::ResidentPrepared
            | rawr_import_model::protocol::Tag::ResidentMiss
            | rawr_import_model::protocol::Tag::ResidentDiagnostic
            | rawr_import_model::protocol::Tag::ResidentObsolete
            | rawr_import_model::protocol::Tag::ResidentResource
            | rawr_import_model::protocol::Tag::ResidentRefused
            | rawr_import_model::protocol::Tag::RefreshPoll
            | rawr_import_model::protocol::Tag::RefreshStatus
            | rawr_import_model::protocol::Tag::SurfaceMiss
            | rawr_import_model::protocol::Tag::Report
            | rawr_import_model::protocol::Tag::Shutdown
            | rawr_import_model::protocol::Tag::Exited
            | rawr_import_model::protocol::Tag::ProfileMessage
            | rawr_import_model::protocol::Tag::ProfileReply
            | rawr_import_model::protocol::Tag::ProfileRejected
            | rawr_import_model::protocol::Tag::Invoke
            | rawr_import_model::protocol::Tag::InvokeRejected
            | rawr_import_model::protocol::Tag::Start
            | rawr_import_model::protocol::Tag::Started
            | rawr_import_model::protocol::Tag::Snapshot
            | rawr_import_model::protocol::Tag::SnapshotOutcome
            | rawr_import_model::protocol::Tag::WorkProgress => Err(Error::Stale),
        }
    }

    /// Validate a queued profile envelope against the current exact route.
    pub fn validate_message<M>(
        &self,
        envelope: &rawr_import_model::profile::message::Envelope<M>,
    ) -> Result<(), Error> {
        let inner = self.inner.as_ref().ok_or(Error::Consumed)?;
        let route = inner.route.ok_or(Error::MissingRoute)?;
        if route != envelope.route() || route.key() != inner.key {
            return Err(Error::Stale);
        }
        Ok(())
    }

    /// Send one bounded authenticated profile message through the admitted route.
    pub fn message<M: rawr_import_model::profile::message::Message>(
        &mut self,
        message: M,
    ) -> Result<rawr_import_model::profile::message::Envelope<M>, Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        if !inner.manifest().profile.value().has_generated_projections() {
            return Err(Error::NoProfile);
        }
        let route = inner.route.ok_or(Error::MissingRoute)?;
        if route.key() != inner.key {
            return Err(Error::Stale);
        }
        let sequence = inner.sequence;
        let payload = rawr_import_model::profile::message::Envelope::new(route, sequence, message)
            .encode()?;
        rawr_import_model::protocol::send(
            &mut inner.stream,
            &rawr_import_model::protocol::Frame::new(
                rawr_import_model::protocol::Tag::ProfileMessage,
                payload,
            )?,
        )?;
        let response = rawr_import_model::protocol::receive(&mut inner.stream)?;
        if response.tag() == rawr_import_model::protocol::Tag::ProfileRejected {
            return Err(profile_rejected(response.payload()));
        }
        if response.tag() != rawr_import_model::protocol::Tag::ProfileReply {
            return Err(Error::Stale);
        }
        let envelope = rawr_import_model::profile::message::Envelope::decode(
            route,
            sequence,
            response.payload(),
        )?;
        inner.sequence = sequence.next()?;
        Ok(envelope)
    }

    /// Hot-admit one exact same-surface snapshot without acquiring Cargo or
    /// replacing the current process, its sources made by `generator`. A
    /// miss returns every cold-build input.
    pub fn compile(
        &mut self,
        request: crate::bridge::GenerationRequestKey<B>,
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
        generator: crate::bridge::Generator<B>,
    ) -> Result<hot::Outcome<B>, Error>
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

    /// Capture child authority before any mutable preparation in the parent.
    pub fn begin_compile(&mut self) -> Result<hot::Started, Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        let sequence = inner.hot_sequence.checked_add(1).ok_or(Error::Stale)?;
        let started = hot::Started {
            previous: inner.key,
            nonce: transition_nonce()?,
            sequence,
            // A lifecycle profile's runner and the plain runner serve the
            // early request and its resident compilation (D355); a
            // projection-only profile's runner does not.
            live: inner.started
                && (inner.manifest().profile.value().owns_product_lifecycle()
                    || !inner.manifest().profile.value().has_generated_projections()),
        };
        if started.live {
            let identity = started.identity();
            if let Err(error) = exchange(
                inner,
                rawr_import_model::protocol::Tag::HotBegin,
                identity.to_vec(),
                rawr_import_model::protocol::Tag::HotBegan,
                &identity,
            ) {
                return Err(terminal_owner_loss(inner, error));
            }
        }
        inner.hot_sequence = sequence;
        Ok(started)
    }

    /// Cancel an early request whose native/source preparation did not finish.
    pub fn cancel_compile(&mut self, started: hot::Started) -> Result<(), Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        cancel_started(inner, &started)
    }

    /// Convenience entry for callers that already own complete inputs.
    pub fn prepare_compile(
        &mut self,
        request: crate::bridge::GenerationRequestKey<B>,
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
        generator: crate::bridge::Generator<B>,
    ) -> Result<hot::Preparation<B>, Error>
    where
        B: rawr_import_model::surface::Runner,
    {
        let started = self.begin_compile()?;
        self.prepare_started_compile(started, request, snapshot, None, generator)
    }

    /// Bind complete inputs to the original child request without refreshing it,
    /// its sources made by `generator` once the running build takes it.
    /// Every failure before child preparation cancels that exact early request.
    pub fn prepare_started_compile(
        &mut self,
        started: hot::Started,
        request: crate::bridge::GenerationRequestKey<B>,
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
        observation: Option<&[u8]>,
        generator: crate::bridge::Generator<B>,
    ) -> Result<hot::Preparation<B>, Error>
    where
        B: rawr_import_model::surface::Runner,
    {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        if inner.key != started.previous || inner.hot_sequence != started.sequence {
            return Err(Error::Stale);
        }
        let outcome = (|| {
            if inner.manifest().generated.build_request_key() != request.build_request_key() {
                return Ok(hot::Preparation::Miss(hot::Miss::new(request, snapshot)));
            }
            if !snapshot.matches(request.snapshot()) {
                return Err(Error::Snapshot(
                    rawr_import_model::supervisor::snapshot::Error::Mismatch,
                ));
            }
            if started.live
                && let Some(bytes) = observation
            {
                let identity = started.identity();
                let payload = observation_payload(&identity, bytes)?;
                exchange(
                    inner,
                    rawr_import_model::protocol::Tag::HotObserve,
                    payload,
                    rawr_import_model::protocol::Tag::HotObserved,
                    &identity,
                )?;
            }
            let next = rawr_import_model::supervisor::GenerationKey::seal(
                request.build_request_key(),
                request.snapshot(),
                request.canonical_bytes(),
                request.revision(),
                inner.epoch,
                &inner.manifest().native_identity(),
            );
            let next_route = inner.route.map(|route| route.advance(next));
            let nonce = started.nonce;
            let mut payload = Vec::from(next.as_bytes().as_slice());
            payload.extend_from_slice(request.surface_fingerprint().as_bytes());
            if inner.manifest().profile.value().has_generated_projections() {
                let route = next_route.ok_or(Error::MissingRoute)?;
                payload.extend_from_slice(route.receipt().as_bytes());
            } else {
                payload.extend_from_slice(&[0; 32]);
            }
            payload.extend_from_slice(&nonce);
            payload.extend_from_slice(request.application_semantic());
            let mut manifest = request.generate(generator)?;
            // A runner a piece grew runs builds no runner node records.
            let mut read_set = if inner.floor.is_some() {
                manifest.replay_grown(inner.manifest())?
            } else {
                manifest.replay_hot(inner.manifest())?
            };
            read_set.bind_target(inner.target);
            read_set.bind_snapshot(&snapshot)?;
            read_set.pin_prepared()?;
            payload.extend_from_slice(&snapshot.into_inner());
            let response = match work_request(
                inner,
                rawr_import_model::protocol::Tag::Compile,
                payload,
                ProgressState::new(*next.as_bytes(), nonce, WorkOperation::Compile),
            ) {
                Ok(response) => response,
                Err(error) => return Err(terminal_owner_loss(inner, error)),
            };
            if response.tag() == rawr_import_model::protocol::Tag::ProfileRejected {
                return Err(profile_rejected(response.payload()));
            }
            let mut expected = Vec::from(next.as_bytes().as_slice());
            expected.extend_from_slice(&nonce);
            if response.tag() != rawr_import_model::protocol::Tag::Prepared
                || response.payload() != expected
            {
                return Err(terminal_owner_loss(inner, Error::Stale));
            }
            Ok(hot::Preparation::Prepared(hot::Prepared {
                previous: inner.key,
                next,
                nonce,
                route: next_route,
                manifest,
                read_set,
            }))
        })();
        match outcome {
            Ok(hot::Preparation::Prepared(prepared)) => Ok(hot::Preparation::Prepared(prepared)),
            Ok(miss) => {
                cancel_started(inner, &started)?;
                Ok(miss)
            }
            Err(failure) if failure.is_owner_lost() => Err(failure),
            Err(failure) => match cancel_started(inner, &started) {
                Ok(()) => Err(failure),
                Err(cleanup) => Err(Error::HotCleanup {
                    failure: Box::new(failure),
                    cleanup: Box::new(cleanup),
                }),
            },
        }
    }

    /// Grow the running runner to `next`, the build a save prepared, with a
    /// piece built under `directory` and offered to it (D1149), in place of
    /// a new runner: a compile of `next`
    /// ([`Self::prepare_grown_compile`]) then compiles against the piece's
    /// surface. A build that differs from the running one in more than a
    /// piece holds, or a piece that doesn't build or load, says why, and a
    /// new runner builds as before.
    pub fn grow(
        &mut self,
        next: &Manifest<Generated, B>,
        directory: &std::path::Path,
    ) -> Result<(), Error> {
        let base = self.piece_base()?;
        let piece = base.build(next, directory)?;
        self.grow_by(next, &base, piece)
    }

    /// What a piece that grows the running runner is built from: its
    /// executable and the build its floor holds. It is read here, on the
    /// owner's thread, and a piece may build from it on another
    /// ([`PieceBase::build`]) while the owner goes on.
    pub fn piece_base(&self) -> Result<PieceBase, Error> {
        let inner = self.inner.as_ref().ok_or(Error::Consumed)?;
        Ok(PieceBase {
            executable: inner.manifest().artifact().executable().to_path_buf(),
            running: inner
                .floor
                .clone()
                .unwrap_or_else(|| inner.manifest().files.clone()),
        })
    }

    /// Grow the running runner to `next` with `piece`, built from `base`
    /// ([`PieceBase::build`]): offer it, and check that its surface is
    /// `next`'s. A runner that changed since `base` was read, as a new one
    /// a restart started, refuses it.
    pub fn grow_by(
        &mut self,
        next: &Manifest<Generated, B>,
        base: &PieceBase,
        piece: PathBuf,
    ) -> Result<(), Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        let floor_files = inner.floor.as_deref().unwrap_or(&inner.manifest().files);
        if !base.is_of(inner.manifest().artifact().executable(), floor_files) {
            return Err(Error::PieceRefused(
                "the runner changed while the piece built".into(),
            ));
        }
        // From the first piece on, the runner's manifest is a grown build's,
        // and each piece grows the floor's own.
        if inner.floor.is_none() {
            inner.floor = Some(inner.manifest().files.clone());
        }
        // The carrier the floor's executable holds, which a new process of
        // it authenticates with before it loads the piece again.
        let floor = match inner.manifest().grown() {
            Some(grown) => grown.floor.clone(),
            None => inner
                .manifest()
                .generated
                .carrier()
                .map_err(|error| Error::PieceRefused(error.to_string().into()))?,
        };
        let fingerprint = self.offer_piece(&piece)?;
        if fingerprint != *next.request.fingerprint().as_bytes() {
            return Err(Error::PieceRefused(
                "the piece's surface is not the build's".into(),
            ));
        }
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        inner.manifest_mut().grew(floor, piece);
        Ok(())
    }

    /// Compile a save against the build `manifest`, which [`Self::grow`]
    /// grew the running runner to, as [`Self::prepare_started_compile`]
    /// compiles one against the running build. A compile that fails gives
    /// the build back as the save prepared it, for a new runner to build
    /// from.
    pub fn prepare_grown_compile(
        &mut self,
        started: hot::Started,
        mut manifest: Manifest<Generated, B>,
        snapshot: rawr_import_model::supervisor::snapshot::Bytes,
        observation: Option<&[u8]>,
    ) -> Result<hot::Prepared<B>, hot::Ungrown<B>>
    where
        B: rawr_import_model::surface::Runner,
    {
        let ungrown = |error, manifest| hot::Ungrown {
            error,
            manifest: Box::new(manifest),
        };
        let Some(inner) = self.inner.as_mut() else {
            return Err(ungrown(Error::Consumed, manifest));
        };
        if inner.key != started.previous || inner.hot_sequence != started.sequence {
            return Err(ungrown(Error::Stale, manifest));
        }
        // The replay takes the running build's chain, which a new runner
        // must not inherit.
        let chain = manifest.chain.clone();
        let outcome = (|manifest: &mut Manifest<Generated, B>| {
            if !snapshot.matches(manifest.request.snapshot()) {
                return Err(Error::Snapshot(
                    rawr_import_model::supervisor::snapshot::Error::Mismatch,
                ));
            }
            if started.live
                && let Some(bytes) = observation
            {
                let identity = started.identity();
                let payload = observation_payload(&identity, bytes)?;
                exchange(
                    inner,
                    rawr_import_model::protocol::Tag::HotObserve,
                    payload,
                    rawr_import_model::protocol::Tag::HotObserved,
                    &identity,
                )?;
            }
            let next = rawr_import_model::supervisor::GenerationKey::seal(
                manifest.generated.build_request_key(),
                manifest.request.snapshot(),
                manifest.request.canonical(),
                manifest.revision,
                inner.epoch,
                &inner.manifest().native_identity(),
            );
            let next_route = inner.route.map(|route| route.advance(next));
            let nonce = started.nonce;
            let mut payload = Vec::from(next.as_bytes().as_slice());
            payload.extend_from_slice(manifest.request.fingerprint().as_bytes());
            if inner.manifest().profile.value().has_generated_projections() {
                let route = next_route.ok_or(Error::MissingRoute)?;
                payload.extend_from_slice(route.receipt().as_bytes());
            } else {
                payload.extend_from_slice(&[0; 32]);
            }
            payload.extend_from_slice(&nonce);
            payload.extend_from_slice(manifest.profile.value().application_semantic());
            let mut read_set = manifest.replay_grown(inner.manifest())?;
            read_set.bind_target(inner.target);
            read_set.bind_snapshot(&snapshot)?;
            read_set.pin_prepared()?;
            payload.extend_from_slice(&snapshot.into_inner());
            let response = match work_request(
                inner,
                rawr_import_model::protocol::Tag::Compile,
                payload,
                ProgressState::new(*next.as_bytes(), nonce, WorkOperation::Compile),
            ) {
                Ok(response) => response,
                Err(error) => return Err(terminal_owner_loss(inner, error)),
            };
            if response.tag() == rawr_import_model::protocol::Tag::ProfileRejected {
                return Err(profile_rejected(response.payload()));
            }
            let mut expected = Vec::from(next.as_bytes().as_slice());
            expected.extend_from_slice(&nonce);
            if response.tag() != rawr_import_model::protocol::Tag::Prepared
                || response.payload() != expected
            {
                return Err(terminal_owner_loss(inner, Error::Stale));
            }
            Ok((next, nonce, next_route, read_set))
        })(&mut manifest);
        let failure = match outcome {
            Ok((next, nonce, route, read_set)) => {
                return Ok(hot::Prepared {
                    previous: inner.key,
                    next,
                    nonce,
                    route,
                    manifest,
                    read_set,
                });
            }
            Err(failure) if failure.is_owner_lost() => failure,
            Err(failure) => match cancel_started(inner, &started) {
                Ok(()) => failure,
                Err(cleanup) => Error::HotCleanup {
                    failure: Box::new(failure),
                    cleanup: Box::new(cleanup),
                },
            },
        };
        manifest.chain = chain;
        Err(ungrown(failure, manifest))
    }

    /// Commit one externally admitted hot preparation into the live runner.
    pub fn commit_compile(
        &mut self,
        mut prepared: hot::Prepared<B>,
    ) -> Result<rawr_import_model::supervisor::GenerationKey, Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        if inner.key != prepared.previous {
            return Err(Error::Stale);
        }
        let mut identity = [0_u8; 48];
        identity[..32].copy_from_slice(prepared.next.as_bytes());
        identity[32..].copy_from_slice(&prepared.nonce);
        prepared.commit(|transition| {
            let result = match transition {
                // A program blocked reading the terminal draws again with
                // the generation it just got (D534.4).
                hot::Transition::Commit => {
                    hot_commit_exchange(inner, &identity).inspect(|()| inner.child.wake())
                }
                hot::Transition::Abort => exchange(
                    inner,
                    rawr_import_model::protocol::Tag::HotAbort,
                    identity.to_vec(),
                    rawr_import_model::protocol::Tag::HotAborted,
                    &identity,
                ),
            };
            result.map_err(|error| {
                if transition == hot::Transition::Commit && error.is_hot_consumed_rejection() {
                    error
                } else {
                    terminal_owner_loss(inner, error)
                }
            })
        })?;
        // A generation of a grown build compiled against its piece's
        // carrier, which the runner's resident compiles carry from now on
        // (D1149).
        if let Ok(carrier) = prepared.manifest.generated.carrier() {
            inner.resident_carrier =
                rawr_import_model::runner::manifest::carrier_identity(&carrier);
        }
        inner
            .manifest_mut()
            .accept_hot(prepared.manifest, prepared.read_set);
        inner.key = prepared.next;
        inner.route = prepared.route;
        inner.sequence = rawr_import_model::profile::message::Sequence::first();
        Ok(prepared.next)
    }

    /// Drop one externally revoked hot preparation without changing the live
    /// generation.
    pub fn abort_compile(&mut self, prepared: hot::Prepared<B>) -> Result<(), Error> {
        let inner = self.inner.as_mut().ok_or(Error::Consumed)?;
        if inner.key != prepared.previous {
            return Err(Error::Stale);
        }
        abort_hot(inner, &prepared)
    }

    /// Whether its program has the terminal.
    #[must_use]
    pub fn has_terminal(&self) -> bool {
        self.inner
            .as_ref()
            .is_some_and(|inner| inner.child.has_terminal())
    }

    /// Shut down and reap this exact admitted process group.
    pub fn shutdown(self) -> Result<(), Error> {
        self.close(None)
    }

    /// Retire a replaced owner, preserving its acknowledged refresh request
    /// even if subsequent process cleanup fails.
    pub fn retire(self, refresh: &mut bool) -> Result<(), Error> {
        self.close(Some(refresh))
    }

    /// End this runner's program and its process, and keep what it was
    /// built as, for a new process of the same executable: a restart that
    /// needs no native build (D553.6). Nothing of the old process carries
    /// over. Once this returns its process group is gone, and with it the
    /// terminal, a port or a lock it held.
    pub fn retire_keeping_manifest(mut self) -> Result<Manifest<Built, B>, Error> {
        let mut inner = self.take()?;
        inner.end()?;
        inner.manifest.take().ok_or(Error::Consumed)
    }

    fn close(mut self, refresh: Option<&mut bool>) -> Result<(), Error> {
        let mut inner = self.take()?;
        if inner.reaped {
            return Ok(());
        }
        let asked = if let Some(refresh) = refresh
            .filter(|_| inner.started && inner.manifest().profile.value().owns_product_lifecycle())
        {
            resident::retire(&mut inner, refresh)
        } else {
            let key = *inner.key.as_bytes();
            exchange(
                &mut inner,
                rawr_import_model::protocol::Tag::Shutdown,
                key.to_vec(),
                rawr_import_model::protocol::Tag::Exited,
                &key,
            )
        };
        match asked {
            Ok(()) => {}
            // Its program ended on its own, with success, before it was
            // asked to: the runner is gone as retiring it would leave it.
            Err(Error::WorkPeer {
                status: Some(0), ..
            }) => return Ok(()),
            Err(error) => return Err(error),
        }
        let status = inner.child.wait().map_err(resource_error)?;
        inner.reaped = true;
        if !status.success() {
            return Err(Error::Exit(status.code()));
        }
        join_logs(&mut inner)?;
        Ok(())
    }
}

impl<P, B> Candidate<P, B> {
    #[must_use]
    pub fn key(&self) -> rawr_import_model::supervisor::GenerationKey {
        self.inner.as_ref().map_or_else(
            || unreachable!("candidate transition always retains inner ownership"),
            |inner| inner.key,
        )
    }

    pub(crate) fn revision(&self) -> rawr_import_model::supervisor::Revision {
        self.inner.as_ref().map_or_else(
            || unreachable!("candidate transition always retains inner ownership"),
            |inner| inner.manifest().revision,
        )
    }

    fn take(&mut self) -> Result<Inner<B>, Error> {
        self.inner.take().ok_or(Error::Consumed)
    }
}

impl<P, B> Drop for Candidate<P, B> {
    fn drop(&mut self) {
        drop(self.inner.take());
    }
}

impl<B> Inner<B> {
    fn manifest(&self) -> &Manifest<Built, B> {
        self.manifest
            .as_ref()
            .unwrap_or_else(|| unreachable!("a runner keeps its manifest while it is owned"))
    }

    fn manifest_mut(&mut self) -> &mut Manifest<Built, B> {
        self.manifest
            .as_mut()
            .unwrap_or_else(|| unreachable!("a runner keeps its manifest while it is owned"))
    }

    /// End this runner's process group as a dropped runner ends: asked to
    /// shut down, and ended when it doesn't. It returns once the group is
    /// gone.
    fn end(&mut self) -> Result<(), Error> {
        if !self.reaped {
            self.retire_before_reap();
        }
        if !self.reaped {
            self.child.terminate().map_err(resource_error)?;
            self.reaped = true;
        }
        // What it printed was forwarded as it printed it.
        let _ = join_logs(self);
        Ok(())
    }

    fn retire_before_reap(&mut self) {
        if self.route.is_none() {
            return;
        }
        let payload = Vec::from(self.key.as_bytes().as_slice()).into_boxed_slice();
        let key = *self.key.as_bytes();
        if exchange(
            self,
            rawr_import_model::protocol::Tag::Shutdown,
            payload.into_vec(),
            rawr_import_model::protocol::Tag::Exited,
            &key,
        )
        .is_err()
        {
            return;
        }
        self.reaped = self.child.wait().is_ok();
    }
}

impl<B> Drop for Inner<B> {
    fn drop(&mut self) {
        if !self.reaped {
            self.retire_before_reap();
        }
        if !self.reaped {
            let _ = self.child.terminate();
            self.reaped = self.child.is_reaped();
        }
        if self.reaped {
            let _ = join_logs(self);
        }
    }
}

/// The runner's socket, once it connects, for as long as that takes; a runner
/// that exits first is [`Error::EarlyExit`].
#[cfg(unix)]
fn accept(
    listener: &UnixListener,
    child: &mut super::ownership::Child,
) -> Result<UnixStream, Error> {
    loop {
        match listener.accept() {
            Ok((stream, _)) => return Ok(stream),
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if child.try_wait().map_err(resource_error)?.is_some() {
                    return Err(Error::EarlyExit);
                }
                thread::sleep(CONNECT_POLL);
            }
            Err(source) => return Err(Error::ProtocolIo(source)),
        }
    }
}

fn authenticates(
    frame: &rawr_import_model::protocol::Frame,
    capability: &[u8; 32],
    carrier: &[u8],
) -> bool {
    frame.tag() == rawr_import_model::protocol::Tag::Authenticate
        && frame.payload().len() >= capability.len()
        && frame.payload()[..capability.len()] == *capability
        && frame.payload()[capability.len()..] == *carrier
}

fn socket_path(root: &Path) -> Result<PathBuf, Error> {
    let socket = root.join(format!(
        "runner-{}-{}.sock",
        std::process::id(),
        SOCKET_ID.fetch_add(1, Ordering::Relaxed)
    ));
    if socket.as_os_str().len() > 100 {
        return Err(Error::SocketPath(socket));
    }
    Ok(socket)
}

fn exchange<B>(
    inner: &mut Inner<B>,
    send: rawr_import_model::protocol::Tag,
    payload: Vec<u8>,
    receive: rawr_import_model::protocol::Tag,
    expected: &[u8],
) -> Result<(), Error> {
    guarded(inner, |inner| {
        send_guarded(
            inner,
            &rawr_import_model::protocol::Frame::new(send, payload.into_boxed_slice())?,
        )?;
        let response = receive_reply(inner, None)?;
        if response.tag() == rawr_import_model::protocol::Tag::ProfileRejected {
            return Err(profile_rejected(response.payload()));
        }
        if response.tag() != receive || response.payload() != expected {
            return Err(Error::Stale);
        }
        Ok(())
    })
}

fn observation_payload<const N: usize>(identity: &[u8; N], bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let length = identity
        .len()
        .checked_add(bytes.len())
        .ok_or(Error::Stale)?;
    if bytes.is_empty() {
        return Err(Error::Stale);
    }
    if length > rawr_import_model::protocol::FRAME_BYTES - 5 {
        return Err(Error::Protocol(
            rawr_import_model::protocol::Error::Oversized {
                limit: rawr_import_model::protocol::FRAME_BYTES - 5 - identity.len(),
                actual: bytes.len(),
            },
        ));
    }
    let mut payload = Vec::new();
    payload
        .try_reserve_exact(length)
        .map_err(|_| Error::Protocol(rawr_import_model::protocol::Error::Allocation))?;
    payload.extend_from_slice(identity);
    payload.extend_from_slice(bytes);
    Ok(payload)
}

/// Cancellation acknowledges the exact early request or loses the owner.
fn cancel_started<B>(inner: &mut Inner<B>, started: &hot::Started) -> Result<(), Error> {
    if inner.key != started.previous || inner.hot_sequence != started.sequence {
        return Err(Error::Stale);
    }
    if !started.live {
        return Ok(());
    }
    let identity = started.identity();
    exchange(
        inner,
        rawr_import_model::protocol::Tag::HotCancel,
        identity.to_vec(),
        rawr_import_model::protocol::Tag::HotCancelled,
        &identity,
    )
    .map_err(|error| terminal_owner_loss(inner, error))
}

/// Commit has a narrower response family than generic profile work. A peer
/// that cannot prove consumed-but-not-installed must be treated as owner loss.
fn hot_commit_exchange<B>(inner: &mut Inner<B>, identity: &[u8; 48]) -> Result<(), Error> {
    guarded(inner, |inner| {
        send_guarded(
            inner,
            &rawr_import_model::protocol::Frame::new(
                rawr_import_model::protocol::Tag::HotCommit,
                Box::from(identity.as_slice()),
            )?,
        )?;
        hot_commit_outcome(receive_reply(inner, None)?, identity)
    })
}

fn hot_commit_outcome(
    response: rawr_import_model::protocol::Frame,
    identity: &[u8; 48],
) -> Result<(), Error> {
    match response.tag() {
        rawr_import_model::protocol::Tag::Admitted if response.payload() == identity => Ok(()),
        rawr_import_model::protocol::Tag::HotConsumedRejected => {
            let reason = response
                .payload()
                .strip_prefix(identity.as_slice())
                .ok_or(Error::Stale)?;
            let reason = std::str::from_utf8(reason).map_err(|_| Error::Stale)?;
            // Frame decoding already bounded the complete key/nonce/diagnostic.
            // The child sends no reason only when a newer event superseded it.
            Err(if reason.is_empty() {
                Error::HotSuperseded
            } else {
                Error::HotConsumedRejected(reason.into())
            })
        }
        _ => Err(Error::Stale),
    }
}

fn work_exchange<B>(
    inner: &mut Inner<B>,
    send: rawr_import_model::protocol::Tag,
    payload: Vec<u8>,
    receive: rawr_import_model::protocol::Tag,
    expected: &[u8],
    progress: ProgressState,
) -> Result<(), Error> {
    let response = work_request(inner, send, payload, progress)?;
    if response.tag() == rawr_import_model::protocol::Tag::ProfileRejected {
        return Err(profile_rejected(response.payload()));
    }
    if response.tag() != receive || response.payload() != expected {
        return Err(Error::Stale);
    }
    Ok(())
}

fn work_request<B>(
    inner: &mut Inner<B>,
    send: rawr_import_model::protocol::Tag,
    payload: Vec<u8>,
    mut progress: ProgressState,
) -> Result<rawr_import_model::protocol::Frame, Error> {
    guarded(inner, |inner| {
        send_guarded(
            inner,
            &rawr_import_model::protocol::Frame::new(send, payload.into_boxed_slice())?,
        )?;
        receive_reply(inner, Some(&mut progress))
    })
}

/// The runner's reply to one exchange. A live runner answers every exchange
/// from its protocol thread, beside its program, but the OS may not run it
/// for a while: an idle window that macOS naps on a busy machine. So the
/// reply takes as long as it takes, and a runner that exits closes the
/// socket instead. `progress` takes the work progress a reply to work sends
/// first; without it, a progress frame is the reply.
fn receive_reply<B>(
    inner: &mut Inner<B>,
    mut progress: Option<&mut ProgressState>,
) -> Result<rawr_import_model::protocol::Frame, Error> {
    loop {
        let frame = rawr_import_model::protocol::receive(&mut inner.stream)
            .map_err(|error| work_protocol_error(inner, error))?;
        if frame.tag() == rawr_import_model::protocol::Tag::WorkProgress
            && let Some(progress) = progress.as_deref_mut()
        {
            progress.observe(frame.payload())?;
            continue;
        }
        return Ok(frame);
    }
}

/// An exchange whose failure is the runner's exit when the runner went
/// away, and otherwise stops the runner and says why.
fn guarded<B, T>(
    inner: &mut Inner<B>,
    body: impl FnOnce(&mut Inner<B>) -> Result<T, Error>,
) -> Result<T, Error> {
    match body(inner) {
        // The peer's exit is already proven with its status and stderr.
        Err(error @ Error::WorkPeer { .. }) => Err(error),
        Err(Error::Protocol(error)) => Err(match exited_peer(inner, &error) {
            Some(exited) => exited,
            None => terminal_owner_loss(inner, Error::Protocol(error)),
        }),
        Err(error @ Error::Resource(_)) => Err(terminal_owner_loss(inner, error)),
        result => result,
    }
}

fn send_guarded<B>(
    inner: &mut Inner<B>,
    frame: &rawr_import_model::protocol::Frame,
) -> Result<(), Error> {
    Ok(rawr_import_model::protocol::send(&mut inner.stream, frame)?)
}

fn resource_error(error: crate::Error) -> Error {
    Error::Resource(Box::new(error))
}

fn terminal_owner_loss<B>(inner: &mut Inner<B>, error: Error) -> Error {
    // `guarded` already stopped the runner and said why.
    if matches!(error, Error::OwnerLost { .. }) {
        return error;
    }
    let mut reason = error.to_string();
    if !inner.reaped {
        if let Err(cleanup) = inner.child.terminate() {
            reason.push_str(&format!("; runner cleanup failed: {cleanup}"));
        }
        inner.reaped = inner.child.is_reaped();
    }
    let logs = if inner.reaped {
        join_logs(inner).err().map(|error| error.to_string())
    } else {
        Some("log readers remain owned until the process group is retired".into())
    };
    Error::OwnerLost {
        reason: match logs {
            Some(logs) => format!("{reason}; log retirement failed: {logs}").into_boxed_str(),
            None => reason.into_boxed_str(),
        },
    }
}

fn work_protocol_error<B>(
    inner: &mut Inner<B>,
    error: rawr_import_model::protocol::Error,
) -> Error {
    exited_peer(inner, &error).unwrap_or(Error::Protocol(error))
}

/// Attribute a failed exchange to the runner's exit, keeping its status and
/// stderr instead of an opaque socket failure. A closed channel is a runner
/// on its way out, so its exit is awaited; a runner that sent a bad frame is
/// attributed only if it has already exited.
fn exited_peer<B>(
    inner: &mut Inner<B>,
    failure: &rawr_import_model::protocol::Error,
) -> Option<Error> {
    if inner.reaped {
        return None;
    }
    let status = if failure.is_closed() {
        inner.child.wait()
    } else {
        match inner.child.try_wait() {
            Ok(Some(status)) => Ok(status),
            Ok(None) => return None,
            Err(error) => Err(error),
        }
    };
    let status = match status {
        Ok(status) => status,
        Err(error) => return Some(resource_error(error)),
    };
    inner.reaped = true;
    inner.exited = Some(status);
    let stderr = match take_logs(inner) {
        Ok((_, stderr)) => String::from_utf8_lossy(&stderr).into_owned(),
        Err(error) => format!("cannot retain bounded child logs: {error}"),
    };
    Some(Error::WorkPeer {
        status: status.code(),
        protocol: failure.to_string().into_boxed_str(),
        stderr: stderr.into_boxed_str(),
    })
}

/// How a program that exited with `status` ended: `true` for success,
/// and otherwise its code, or the code a shell gives a signal.
fn ended(status: std::process::ExitStatus) -> Result<bool, Error> {
    if status.success() {
        return Ok(true);
    }
    #[cfg(unix)]
    let code = {
        use std::os::unix::process::ExitStatusExt as _;
        status
            .code()
            .or_else(|| status.signal().map(|signal| 128 + signal))
    };
    #[cfg(not(unix))]
    let code = status.code();
    Err(Error::Exit(code))
}

fn abort_hot<B>(inner: &mut Inner<B>, prepared: &hot::Prepared<B>) -> Result<(), Error> {
    let mut payload = Vec::from(prepared.next.as_bytes().as_slice());
    payload.extend_from_slice(&prepared.nonce);
    exchange(
        inner,
        rawr_import_model::protocol::Tag::HotAbort,
        payload.clone(),
        rawr_import_model::protocol::Tag::HotAborted,
        &payload,
    )
    .map_err(|error| terminal_owner_loss(inner, error))
}

fn profile_rejected(payload: &[u8]) -> Error {
    Error::ProfileRejected(
        String::from_utf8_lossy(payload)
            .into_owned()
            .into_boxed_str(),
    )
}

fn snapshot_outcome(
    response: rawr_import_model::protocol::Frame,
    key: &[u8; 32],
    nonce: &[u8; 16],
) -> Result<Box<[u8]>, Error> {
    if response.tag() == rawr_import_model::protocol::Tag::ProfileRejected {
        return Err(profile_rejected(response.payload()));
    }
    if response.tag() != rawr_import_model::protocol::Tag::SnapshotOutcome
        || response.payload().len() < key.len() + nonce.len()
        || response.payload()[..key.len()] != *key
        || response.payload()[key.len()..key.len() + nonce.len()] != *nonce
    {
        return Err(Error::Stale);
    }
    Ok(Box::from(&response.payload()[key.len() + nonce.len()..]))
}

fn random() -> Result<[u8; 32], Error> {
    let mut source = File::open("/dev/urandom").map_err(Error::ProtocolIo)?;
    let mut bytes = [0_u8; 32];
    source.read_exact(&mut bytes).map_err(Error::ProtocolIo)?;
    Ok(bytes)
}

fn transition_nonce() -> Result<[u8; 16], Error> {
    let random = random()?;
    random[..16]
        .try_into()
        .map_err(|_| Error::WorkProgress("nonce"))
}

fn hex(bytes: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut output = String::with_capacity(64);
    for byte in bytes {
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// A stream a running program writes to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stream {
    Stdout,
    Stderr,
}

/// Where a running program's output also goes as it arrives: `also`, and
/// this process's own `stream` unless `also` took it.
#[derive(Clone, Copy)]
struct Forward {
    stream: Stream,
    also: Option<fn(Stream, &[u8]) -> bool>,
}

fn tail(mut reader: impl std::io::Read, forward: Option<Forward>) -> std::io::Result<Box<[u8]>> {
    use std::io::Write as _;
    let mut retained = Vec::new();
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            return Ok(retained.into_boxed_slice());
        }
        // Best effort: a closed terminal never fails the runner.
        if let Some(forward) = forward {
            let taken = forward
                .also
                .is_some_and(|also| also(forward.stream, &buffer[..count]));
            match forward.stream {
                _ if taken => {}
                Stream::Stdout => {
                    let mut out = std::io::stdout().lock();
                    let _ = out.write_all(&buffer[..count]).and_then(|()| out.flush());
                }
                Stream::Stderr => {
                    let _ = std::io::stderr().lock().write_all(&buffer[..count]);
                }
            }
        }
        retained.extend_from_slice(&buffer[..count]);
        if retained.len() > rawr_import_model::protocol::STREAM_TAIL_BYTES {
            let remove = retained.len() - rawr_import_model::protocol::STREAM_TAIL_BYTES;
            retained.drain(..remove);
        }
    }
}

fn terminate(child: &mut super::ownership::Child) {
    let _ = child.terminate();
}

fn join_logs<B>(inner: &mut Inner<B>) -> Result<(), Error> {
    let _ = take_logs(inner)?;
    Ok(())
}

/// A child's stdout and stderr logs.
type Logs = (Box<[u8]>, Box<[u8]>);

fn take_logs<B>(inner: &mut Inner<B>) -> Result<Logs, Error> {
    fn take(
        reader: &mut Option<thread::JoinHandle<std::io::Result<Box<[u8]>>>>,
    ) -> Result<Box<[u8]>, Error> {
        match reader.take() {
            Some(reader) => reader
                .join()
                .map_err(|_| Error::LogPanic)?
                .map_err(Error::ProtocolIo),
            None => Ok(Box::default()),
        }
    }
    let stdout = take(&mut inner.stdout)?;
    let stderr = take(&mut inner.stderr)?;
    Ok((stdout, stderr))
}

/// Candidate launch, authentication, or state-transition failure.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("runner process failed: {0}")]
    Resource(#[source] Box<crate::Error>),
    #[error(transparent)]
    Node(#[from] crate::node::Error),
    #[error(transparent)]
    Generation(#[from] crate::bridge::request::Error),
    #[error("cannot reload the program: {failure}; restoring the previous runner also failed: {cleanup}")]
    PinCleanup {
        #[source]
        failure: Box<Error>,
        cleanup: crate::node::Error,
    },
    #[error("cannot reload the program: {failure}; cancelling the reload also failed: {cleanup}")]
    HotCleanup {
        #[source]
        failure: Box<Error>,
        cleanup: Box<Error>,
    },
    #[error("runner sockets are unsupported on this target")]
    Unsupported,
    #[error("runner socket path is unsafe or too long: {0}")]
    SocketPath(PathBuf),
    #[error("runner socket path has an unsupported shape: {0}")]
    SocketShape(PathBuf),
    #[error("runner socket directory mode must be 0700, observed {actual:o}")]
    SocketMode { actual: u32 },
    #[error("runner protocol socket mode must be 0600, observed {actual:o}")]
    ProtocolSocketMode { actual: u32 },
    #[error("runner I/O failed while attempting to {operation} at {path}")]
    Io {
        operation: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("runner protocol I/O failed")]
    ProtocolIo(#[source] std::io::Error),
    #[error(transparent)]
    Protocol(#[from] rawr_import_model::protocol::Error),
    #[error(transparent)]
    Resident(#[from] rawr_import_model::protocol::resident::Error),
    #[error(transparent)]
    Artifact(#[from] crate::runner::artifact::Error),
    #[error(transparent)]
    Manifest(#[from] rawr_import_model::runner::manifest::Error),
    #[error(transparent)]
    Activation(#[from] rawr_import_model::supervisor::activation::Error),
    #[error(transparent)]
    Snapshot(#[from] rawr_import_model::supervisor::snapshot::Error),
    #[error("runner exited before connecting its protocol socket")]
    EarlyExit,
    #[error("runner authentication capability or compiled manifest mismatched")]
    Authentication,
    #[error("runner response carried a stale tag, key, capability, or receipt")]
    Stale,
    #[error("runner semantic progress was invalid: {0}")]
    WorkProgress(&'static str),
    #[error("the runner was stopped after its work failed: {reason}")]
    OwnerLost { reason: Box<str> },
    #[error(
        "the runner exited with status {status:?}: {protocol}; its stderr ends with: {stderr}"
    )]
    WorkPeer {
        status: Option<i32>,
        protocol: Box<str>,
        stderr: Box<str>,
    },
    #[error("runner profile route is absent")]
    MissingRoute,
    #[error("the runner's lifecycle command does not match its process mode")]
    Lifecycle,
    #[error("the admitted runner selected no profile")]
    NoProfile,
    #[error("no admitted runner owns the profile route")]
    NoCurrent,
    #[error("the runner rejected the work: {0}")]
    ProfileRejected(Box<str>),
    /// The running runner didn't load a grown piece, for this reason
    /// (D1149).
    #[error("{0}")]
    PieceRefused(Box<str>),
    #[error("the runner took the reload without installing it: {0}")]
    HotConsumedRejected(Box<str>),
    #[error("a newer save replaced this reload")]
    HotSuperseded,
    #[error(transparent)]
    Invocation(#[from] super::invoke::Error),
    #[error("generated adapter rejected invocation: {0}")]
    InvokeRejected(super::invoke::Rejection),
    #[error(transparent)]
    Message(#[from] rawr_import_model::profile::message::Error),
    #[error("runner candidate state was already consumed")]
    Consumed,
    #[error("runner {0} log pipe is absent")]
    MissingLog(&'static str),
    #[error("runner log reader panicked")]
    LogPanic,
    #[error("runner exited with status {0:?}")]
    Exit(Option<i32>),
}

impl Error {
    pub(crate) fn is_hot_consumed_rejection(&self) -> bool {
        match self {
            Self::HotConsumedRejected(_) | Self::HotSuperseded => true,
            Self::PinCleanup { failure, .. } | Self::HotCleanup { failure, .. } => {
                failure.is_hot_consumed_rejection()
            }
            _ => false,
        }
    }
    pub(crate) fn is_owner_lost(&self) -> bool {
        match self {
            Self::OwnerLost { .. } => true,
            Self::PinCleanup { failure, .. } => failure.is_owner_lost(),
            Self::HotCleanup { failure, cleanup } => {
                failure.is_owner_lost() || cleanup.is_owner_lost()
            }
            _ => false,
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::io::Cursor;

    use super::*;

    /// What `tail` handed on, in the order it read it.
    static HANDED: std::sync::Mutex<Vec<(Stream, Vec<u8>)>> = std::sync::Mutex::new(Vec::new());

    fn hand(stream: Stream, bytes: &[u8]) -> bool {
        HANDED.lock().unwrap().push((stream, bytes.to_vec()));
        false
    }

    /// A program's output the owner copies to its own stream is handed on
    /// as it arrives, and kept as its log, for a run's session (#2288).
    #[test]
    fn forwarded_output_is_handed_on_as_it_is_copied() {
        let forward = Forward {
            stream: Stream::Stderr,
            also: Some(hand),
        };
        let log = tail(Cursor::new(b"said\n".to_vec()), Some(forward)).unwrap();
        assert_eq!(&*log, b"said\n");
        assert_eq!(
            *HANDED.lock().unwrap(),
            [(Stream::Stderr, b"said\n".to_vec())]
        );
    }

    #[test]
    fn authentication_is_exact_missing_and_per_spawn() {
        let capability = [7_u8; 32];
        let next_capability = [8_u8; 32];
        let carrier = b"exact compiled manifest";
        let mut payload = Vec::from(capability);
        payload.extend_from_slice(carrier);
        let frame = rawr_import_model::protocol::Frame::new(
            rawr_import_model::protocol::Tag::Authenticate,
            payload.into_boxed_slice(),
        )
        .expect("the authentication frame is bounded");
        assert!(authenticates(&frame, &capability, carrier));
        assert!(!authenticates(&frame, &next_capability, carrier));
        assert!(!authenticates(&frame, &capability, b"stale manifest"));

        let missing = rawr_import_model::protocol::Frame::new(
            rawr_import_model::protocol::Tag::Authenticate,
            Box::from(&capability[..31]),
        )
        .expect("the missing capability is still a bounded frame");
        assert!(!authenticates(&missing, &capability, carrier));
    }

    #[test]
    fn snapshot_outcome_preserves_profile_rejection_and_exact_key() {
        let key = [9_u8; 32];
        let nonce = [7_u8; 16];
        let rejection = rawr_import_model::protocol::Frame::new(
            rawr_import_model::protocol::Tag::ProfileRejected,
            Box::from(&b"snapshot failed"[..]),
        )
        .expect("the rejection is bounded");
        assert!(matches!(
            snapshot_outcome(rejection, &key, &nonce),
            Err(Error::ProfileRejected(reason)) if reason.as_ref() == "snapshot failed"
        ));

        let mut payload = Vec::from(key);
        payload.extend_from_slice(&nonce);
        payload.extend_from_slice(b"outcome");
        let outcome = rawr_import_model::protocol::Frame::new(
            rawr_import_model::protocol::Tag::SnapshotOutcome,
            payload.into_boxed_slice(),
        )
        .expect("the outcome is bounded");
        assert_eq!(
            snapshot_outcome(outcome, &key, &nonce)
                .expect("the key matches")
                .as_ref(),
            b"outcome"
        );

        let stale = rawr_import_model::protocol::Frame::new(
            rawr_import_model::protocol::Tag::SnapshotOutcome,
            Box::from(&[8_u8; 32][..]),
        )
        .expect("the stale outcome is bounded");
        assert!(matches!(
            snapshot_outcome(stale, &key, &nonce),
            Err(Error::Stale)
        ));
    }

    #[test]
    fn progress_is_exact_closed_and_bounded() {
        let key = [3_u8; 32];
        let nonce = [4_u8; 16];
        let mut progress = ProgressState::new(key, nonce, WorkOperation::Compile);
        let frame = |ordinal, stage| {
            let mut payload = Vec::from(key);
            payload.extend_from_slice(&nonce);
            payload.extend_from_slice(&[WorkOperation::Compile as u8, ordinal, stage]);
            payload
        };
        progress.observe(&frame(1, 1)).expect("snapshot stage");
        progress.observe(&frame(2, 4)).expect("generation stage");
        progress.observe(&frame(3, 9)).expect("installation stage");
        assert!(matches!(
            progress.observe(&frame(3, 9)),
            Err(Error::WorkProgress("ordinal"))
        ));

        let mut wrong = frame(4, 9);
        wrong[32] ^= 1;
        assert!(matches!(
            progress.observe(&wrong),
            Err(Error::WorkProgress("identity"))
        ));
        let mut excess = ProgressState::new(key, nonce, WorkOperation::Compile);
        excess.ordinal = WORK_PROGRESS_LIMIT;
        assert!(matches!(
            excess.observe(&frame(WORK_PROGRESS_LIMIT.saturating_add(1), 9)),
            Err(Error::WorkProgress("cardinality"))
        ));
    }

    #[test]
    fn socket_owner_is_private_bounded_and_independent_of_project_depth() {
        let root = temporary("socket-safety");
        let project = root.join("x".repeat(128));
        fs::create_dir_all(&project).expect("the deep socket test project exists");
        let owner = Owner::new(&project).expect("the private socket owner binds");
        let mode = fs::symlink_metadata(&owner.root)
            .expect("the socket owner is inspectable")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o700);
        assert!(!owner.root.starts_with(&project));
        assert!(socket_path(&owner.root).is_ok());
        assert!(matches!(
            socket_path(&root.join("x".repeat(128))),
            Err(Error::SocketPath(_))
        ));
        let socket_root = owner.root.clone();
        drop(owner);
        assert!(!socket_root.exists());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_runner_that_exits_before_connecting_is_reaped() {
        let root = temporary("accept");
        fs::create_dir(&root).expect("the accept test root exists");
        let socket = root.join("runner.sock");
        let listener = UnixListener::bind(&socket).expect("the test listener binds");
        listener
            .set_nonblocking(true)
            .expect("the test listener is nonblocking");
        let mut exited = Command::new("/bin/sh");
        exited.args(["-c", "exit 0"]).process_group(0);
        let mut exited = super::super::ownership::Child::spawn(&mut exited)
            .expect("the short-lived child starts");
        assert!(matches!(
            accept(&listener, &mut exited),
            Err(Error::EarlyExit)
        ));
        assert!(exited.is_reaped());
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn a_closed_channel_is_the_runner_exiting() {
        let (mut parent, runner) = UnixStream::pair().expect("the protocol pair opens");
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "exit 3"])
            .stdin(Stdio::from(std::os::fd::OwnedFd::from(runner)))
            .process_group(0);
        let mut child = super::super::ownership::Child::spawn(&mut command)
            .expect("the runner stand-in starts");
        drop(command);
        let Err(closed) = rawr_import_model::protocol::receive(&mut parent) else {
            panic!("the runner sends nothing");
        };
        assert!(closed.is_closed());
        let status = child.wait().expect("the exit is observable");
        assert_eq!(status.code(), Some(3));
        // The status stands as the program's end, as a shell gives it.
        assert!(matches!(ended(status), Err(Error::Exit(Some(3)))));
        let killed = Command::new("/bin/sh")
            .args(["-c", "kill -9 $$"])
            .status()
            .expect("the killed stand-in runs");
        assert!(matches!(ended(killed), Err(Error::Exit(Some(137)))));
    }

    #[test]
    fn stdout_and_stderr_bytes_remain_bounded_non_protocol_logs() {
        let mut bytes = vec![0x55; rawr_import_model::protocol::STREAM_TAIL_BYTES + 37];
        bytes[..9].copy_from_slice(&[0, 0, 0, 5, 0, 0, 0, 1, 12]);
        let retained = tail(Cursor::new(bytes), None).expect("the log stream drains");
        assert_eq!(
            retained.len(),
            rawr_import_model::protocol::STREAM_TAIL_BYTES
        );
        assert!(retained.iter().all(|byte| *byte == 0x55));
    }

    fn temporary(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "rawr-runner-{label}-{}-{}",
            std::process::id(),
            SOCKET_ID.fetch_add(1, Ordering::Relaxed)
        ))
    }
}

#[cfg(all(test, unix))]
mod hot_outcome_tests;

/// What a piece that grows a running runner is built from
/// ([`Runner::piece_base`]): the runner's executable, beside which its
/// build sealed the floor's digest and units, and the build its floor
/// holds. It holds no handle on the runner, so a piece builds from it on
/// any thread.
pub struct PieceBase {
    executable: PathBuf,
    running: Box<[rawr_import_model::runner::manifest::File]>,
}

/// What a piece of a generated build is built from: the build's files
/// and its carrier, taken on the manifest's thread ([`PieceBase::next`]).
pub struct PieceNext {
    files: Box<[rawr_import_model::runner::manifest::File]>,
    carrier: Box<[u8]>,
}

impl PieceBase {
    /// Build the piece that grows the runner from this base to `next`,
    /// under `directory` (D1149): its path, named by what it holds. A
    /// build that differs from this one in more than a piece holds, a
    /// floor unit a later build rewrote, or a piece rustc doesn't build
    /// says why.
    pub fn build<B>(
        &self,
        next: &Manifest<Generated, B>,
        directory: &Path,
    ) -> Result<PathBuf, Error> {
        let next = Self::next(next)?;
        self.build_next(&next, directory)
    }

    /// What a piece of `next` builds from, which a thread other than the
    /// manifest's builds it with ([`Self::build_next`]).
    pub fn next<B>(next: &Manifest<Generated, B>) -> Result<PieceNext, Error> {
        Ok(PieceNext {
            files: next.files.clone(),
            carrier: next
                .generated
                .carrier()
                .map_err(|error| Error::PieceRefused(error.to_string().into()))?,
        })
    }

    /// [`Self::build`] from what [`Self::next`] took of the manifest.
    pub fn build_next(&self, next: &PieceNext, directory: &Path) -> Result<PathBuf, Error> {
        let carrier = &next.carrier;
        // The floor's units stay in the shared build directory, where a
        // later build may have rewritten one (D1153.3).
        if let Some(unit) = self
            .executable
            .parent()
            .and_then(crate::runner::floor::changed_unit)
        {
            return Err(Error::PieceRefused(
                format!(
                    "the floor's unit {} changed since the runner was built",
                    unit.display()
                )
                .into(),
            ));
        }
        crate::runner::piece::grow(
            &self.executable,
            &self.running,
            &next.files,
            carrier,
            directory,
        )
        .map_err(|error| Error::PieceRefused(error.to_string().into()))
    }

    /// Whether this is the base of the runner whose executable is
    /// `executable` and whose floor holds `running`.
    fn is_of(
        &self,
        executable: &Path,
        running: &[rawr_import_model::runner::manifest::File],
    ) -> bool {
        self.executable == executable
            && self.running.len() == running.len()
            && self
                .running
                .iter()
                .zip(running)
                .all(|(base, file)| base.path() == file.path() && base.digest() == file.digest())
    }
}
