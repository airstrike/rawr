//! Complete resolution bundles admitted through current semantic replay.

use crate::node;

/// Historical bundle association and its completed exact input evidence. Decoding
/// these bytes grants no freshness; the owner validator must replay the bundle.
pub(crate) struct Product {
    bundle: [u8; 156],
    complete: [u8; 32],
}

const BYTES: usize = 188;

/// The owner product's store schema: its codec with the versions its
/// execution key carries through the attested toolchain (#577).
pub(crate) const EXECUTION_SCHEMA: u32 =
    node::reader_schema(7, &crate::cargo::toolchain::Schemas::execution_versions());

impl node::Value for Product {
    const KIND: node::Kind = node::Kind::Resolution;
    const SCHEMA: u32 = EXECUTION_SCHEMA;

    fn encode(&self) -> Result<Box<[u8]>, node::Error> {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(BYTES)
            .map_err(|_| node::Error::Allocation)?;
        bytes.extend_from_slice(&self.wire());
        Ok(bytes.into_boxed_slice())
    }

    fn decode(bytes: &[u8]) -> Result<Self, node::Error> {
        let bytes: &[u8; BYTES] = bytes
            .try_into()
            .map_err(|_| node::Error::Codec("resolution owner extent differs"))?;
        Ok(Self {
            bundle: bytes[..156]
                .try_into()
                .map_err(|_| node::Error::Codec("resolution owner bundle truncated"))?,
            complete: bytes[156..]
                .try_into()
                .map_err(|_| node::Error::Codec("resolution owner identity truncated"))?,
        })
    }
}

use std::path::Path;
use std::sync::Arc;

use super::watched::Recorded;
use super::{bundle, cold, layout, replay};
use crate::cargo::{self, Limits, Request};
use crate::extract::plan::Unreplayed;
use crate::input::{self, stored};
use crate::{metrics, store};

mod carried;
mod memo;
mod memos;
mod recorded;

pub use memos::Memos;
pub(in crate::cargo) use memos::Replays;

/// The exact admitted node and the successful replay that admitted its bytes.
pub(crate) struct Ready {
    node: node::Validated<Product>,
    replay: replay::Replay,
    evaluation: std::sync::Arc<Evaluation>,
    /// The shared tables its cold extraction left.
    settled: Vec<crate::bindings::Settled>,
    /// The registry and git packages of that extraction's resolution whose
    /// closure reaches a path package (`shared::local_closures`).
    local_closures: Box<[Box<str>]>,
}

impl Ready {
    /// The shared tables this evaluation's cold extraction left to publish.
    pub(crate) fn settlement(&mut self) -> crate::bindings::Settlement {
        crate::bindings::Settlement {
            entries: std::mem::take(&mut self.settled),
            local_closures: self.local_closures.clone(),
            bindings: Some(crate::bindings::directory(
                self.evaluation.cached.context.cargo_home(),
            )),
            rawr: Some(self.evaluation.cached.context.rawr().to_path_buf()),
            nightly: Some(crate::deps::nightly_directory(
                &rawr_location::env::home_in(self.evaluation.cached.context.cargo_home()),
                self.evaluation.cached.context.rawr(),
            )),
            flags: self.evaluation.compile_flags(),
        }
    }

    #[cfg(test)]
    pub(crate) fn node(&self) -> &node::Validated<Product> {
        &self.node
    }

    /// The record interpretation the replay that admitted this owner used.
    #[cfg(test)]
    pub(in crate::cargo) fn decoded(&self) -> &replay::Decoded {
        &self.replay.decoded
    }

    /// What a derive's expansion needs of this resolution's build (#593).
    pub(crate) const fn expansion(&self) -> &crate::extract::plan::Expansion {
        self.replay.capture.expansion()
    }
    pub(crate) fn publish(self, limits: &Limits) -> crate::Result<crate::api::fresh::Fresh> {
        let Self {
            node,
            replay,
            evaluation,
            ..
        } = self;
        let commitment = evaluation
            .bundle_commitment(node.value(), evaluation.cached.context.graph_budget())
            .map_err(|source| crate::Error::Node {
                operation: "resolution owner retention commitment",
                source: Box::new(source),
            })?;
        let retention = node::read_set::Retention::from_validated(&node, Some(commitment))
            .map_err(|source| crate::Error::Node {
                operation: "resolution owner retention closure",
                source: Box::new(source),
            })?;
        crate::extract::from_owner_parts(
            &evaluation.cached.context,
            evaluation.identity.as_bytes(),
            &node,
            &retention,
            &replay.decoded.metadata,
            &replay.decoded.graph,
            &replay.decoded.selected,
            evaluation.cached.attestation.value().proof(),
            &evaluation.request.target,
            &evaluation.request.profile,
            replay.completion.proof(),
            replay.capture,
            replay.input,
            &evaluation.request.policy,
            limits,
            evaluation.reading.as_ref(),
        )
    }

    pub(crate) fn retain_api(
        self,
        limits: &Limits,
    ) -> crate::Result<crate::api::retained::Continuation> {
        let Self {
            node,
            replay,
            evaluation,
            ..
        } = self;
        let commitment = evaluation
            .bundle_commitment(node.value(), evaluation.cached.context.graph_budget())
            .map_err(|source| crate::Error::Node {
                operation: "resolution owner retention commitment",
                source: Box::new(source),
            })?;
        let retention = node::read_set::Retention::from_validated(&node, Some(commitment))
            .map_err(|source| crate::Error::Node {
                operation: "resolution owner retention closure",
                source: Box::new(source),
            })?;
        // The graph rebuild owns its observations so a resolved warm launch
        // can skip it entirely (see `api::retained::Lazy`).
        let decoded = Arc::clone(&replay.decoded);
        let rebuild = Rebuild::of(&evaluation);
        let universe = replay.completion.proof();
        let capture = replay.capture;
        let owned_limits = *limits;
        // What the API is a function of, named before the capture moves and
        // read only when the API is not current.
        let sidecars = capture.sidecars();
        let memo_decoded = Arc::clone(&replay.decoded);
        let store_context = evaluation.cached.context.identity();
        crate::extract::retain_from_owner_parts(
            &evaluation.cached.context,
            evaluation.identity.as_bytes(),
            node,
            &retention,
            replay.input,
            &evaluation.request.policy,
            |policy| {
                let sidecars = sidecars.semantic()?;
                let mut allocation = crate::extract::Allocation::new(limits);
                let context = crate::extract::context(
                    &memo_decoded.metadata,
                    &memo_decoded.graph,
                    &memo_decoded.selected,
                    evaluation.cached.attestation.value().proof(),
                    &evaluation.request.target,
                    &evaluation.request.profile,
                    Some(universe),
                    &mut allocation,
                )
                .ok()?;
                crate::api::memo::key(
                    &context,
                    &sidecars,
                    evaluation.semantic.as_bytes(),
                    policy,
                    &store_context,
                    limits,
                )
            },
            move |stored| {
                crate::extract::materialize_owner(
                    stored,
                    &decoded.metadata,
                    &decoded.graph,
                    &decoded.selected,
                    &rebuild.toolchain,
                    &rebuild.target,
                    &rebuild.profile,
                    universe,
                    capture,
                    &rebuild.policy,
                    &owned_limits,
                    rebuild.reading.as_ref(),
                )
            },
        )
    }

    #[cfg(test)]
    pub(in crate::cargo) fn publish_input(
        self,
        graph: &node::GraphBudget,
    ) -> crate::Result<input::proof::Proof> {
        self.replay.input.publish(&self.node, graph)
    }
}

impl Product {
    pub(crate) fn bundle_commitment(
        &self,
        budget: &mut stored::Budget<'_>,
    ) -> stored::Result<store::bundle::BundleCommitment> {
        bundle::Stored::decode(&self.bundle, budget).map(|stored| stored.bundle_commitment())
    }

    /// Exact owner/input association, including path-bound replayed evidence.
    pub(crate) fn completed_identity(&self) -> &[u8; 32] {
        &self.complete
    }

    // The schema-versioned owner wire binds fixed placement, sealed evidence,
    // and exact completion. Native semantic identity is a separate concern.
    fn completed(&self) -> Result<Box<[u8]>, node::Error> {
        <Self as node::Value>::encode(self)
    }

    fn wire(&self) -> [u8; BYTES] {
        let mut bytes = [0; BYTES];
        bytes[..156].copy_from_slice(&self.bundle);
        bytes[156..].copy_from_slice(&self.complete);
        bytes
    }
}

// Pure owner-replay interpretations the owner staged last, for every graph
// evaluation it runs (#1759). The first replay charges its authenticated
// parse; later replays, in this graph or a later one, still run every current
// check and reuse a value only when that observation's sealed commitment
// names the same exact bytes. Never a Context, GraphBudget, or Replay.
#[derive(Default)]
pub(super) struct Stage {
    lock: Option<(Limits, cargo::universe::Candidate)>,
    receipt: Option<StagedReceipt>,
    /// The records of the last few bundles replayed, least recent first: a
    /// save back to an earlier save's sources, or the launch's, replays
    /// that bundle again and parses none of it (#1794).
    records: Vec<StagedRecord>,
}

/// How many bundles' records the stage keeps: the launch's, and the last
/// two saves' a save may go back to.
const STAGED_RECORDS: usize = 3;

impl Stage {
    /// The record staged for `key` at `root`, `target` and `profile`, now
    /// the most recent.
    fn record(
        &mut self,
        key: &RecordKey,
        root: &Path,
        target: &str,
        profile: &str,
    ) -> Option<Arc<replay::Decoded>> {
        let at = self
            .records
            .iter()
            .position(|staged| staged.names(key, root, target, profile))?;
        let staged = self.records.remove(at);
        let decoded = Arc::clone(&staged.decoded);
        self.records.push(staged);
        Some(decoded)
    }

    /// Stage `record` as the most recent, past the least recent beyond
    /// [`STAGED_RECORDS`].
    fn keep_record(&mut self, record: StagedRecord) {
        if self.records.len() == STAGED_RECORDS {
            self.records.remove(0);
        }
        self.records.push(record);
    }
}

struct StagedReceipt {
    limits: Limits,
    universe: [u8; 32],
    commitment: (u64, [u8; 32]),
    receipt: cargo::universe::Receipt,
}

/// Everything the decoded record interpretation was a pure function of, besides
/// the bundle root, target and profile compared alongside it.
#[derive(PartialEq)]
struct RecordKey {
    limits: Limits,
    universe: [u8; 32],
    request: cargo::Digest,
    lock: (u64, [u8; 32]),
    receipt: (u64, [u8; 32]),
    record: (u64, [u8; 32]),
    context: cargo::universe::ContextProof,
}

struct StagedRecord {
    key: RecordKey,
    root: Box<Path>,
    target: Box<str>,
    profile: Box<str>,
    decoded: Arc<replay::Decoded>,
}

impl StagedRecord {
    fn names(&self, key: &RecordKey, root: &Path, target: &str, profile: &str) -> bool {
        self.key == *key
            && *self.root == *root
            && *self.target == *target
            && *self.profile == *profile
    }
}

#[cfg(test)]
thread_local! {
    /// Staged lock/receipt reuses observed on this test thread.
    pub(crate) static STAGE_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Owner replays validated on this test thread.
    pub(crate) static REPLAYS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn stage_hit() {
    #[cfg(test)]
    STAGE_HITS.with(|hits| hits.set(hits.get() + 1));
}

// Counter ownership only. Never put a Context, GraphBudget, or Replay here:
// graph-owned cells must not retain their owning graph.
struct Accounts {
    input: input::Allocation,
    cargo: cargo::unit::Allocation,
    refused: bool,
}

struct Captured {
    enabled: bool,
    replay: Option<([u8; BYTES], replay::Replay)>,
    /// The last successful replay of this evaluation: while every path
    /// it read keeps its stamp, a later consumer reuses its result.
    current: Option<Current>,
    /// The record interpretation of the bundle this evaluation's build
    /// sealed, for the replay that admits it (#1836).
    built: Option<Built>,
}

struct Current {
    wire: [u8; BYTES],
    watched: super::watched::Watched,
}

#[cfg(test)]
pub(in crate::cargo) type ScriptFactory =
    fn(&Request, &cargo::CachedToolchain, &layout::Layout) -> crate::process::test_launch::Script;

struct Evaluation {
    request: Request,
    cached: cargo::CachedToolchain,
    limits: Limits,
    store: store::Store,
    identity: cargo::Digest,
    /// The request as the API's semantics name it, the same for every Rawr
    /// build (`cargo::semantic_request_identity`).
    semantic: cargo::Digest,
    accounts: node::account::Key<Accounts>,
    captured: std::sync::Mutex<Captured>,
    /// The request's authority as shared bindings check it, captured once
    /// for every replay of this evaluation.
    current: Option<input::bindings::Current>,
    /// What the owner's replays staged, compared and recorded.
    replays: std::sync::Arc<std::sync::Mutex<Replays>>,
    /// What the owner's API reads kept, lent to this evaluation's
    /// canonicalizations.
    reading: Option<crate::extract::Reading>,
    #[cfg(test)]
    script: Option<ScriptFactory>,
}

/// What an evaluation's execution left beside its result.
#[derive(Default)]
struct Left {
    /// The shared tables a cold extraction left.
    settled: Vec<crate::bindings::Settled>,
    /// The registry and git packages of that extraction's resolution whose
    /// closure reaches a path package (`shared::local_closures`).
    local_closures: Box<[Box<str>]>,
    /// What shared bindings gave in place of a cold extraction.
    shared: Option<Shared>,
    /// What a cold build's check recorded when it stopped before its
    /// probe: other instances than the request kept, or uses that have the
    /// crates written again.
    recorded: Option<Stopped>,
    /// Which path gave `shared`.
    answer: Option<Answer>,
}

/// Which path answered a resolution round, as a verbose run says with the
/// tables it extracted and read (D1153.1).
#[derive(Clone, Copy)]
enum Answer {
    /// An earlier run's resolution, remembered (`memo`).
    Remembered,
    /// The staged tables of the build an earlier round of the owner
    /// completed (`carried`).
    Carried,
    /// Every selected crate's table, with no probe.
    Hit,
    /// A probe of the crates with no table, then every crate's table.
    Narrowed,
    /// A probe of every crate.
    Probed,
    /// The resolution the store kept, with no probe.
    Stored,
}

impl Answer {
    /// Say, when verbose, that this path answered with `settled`, for the
    /// project whose Rawr directory is `rawr`.
    fn say(self, settled: &[crate::bindings::Settled], rawr: &Path) {
        if !crate::progress::verbose() {
            return;
        }
        let path = match self {
            Self::Remembered => "the resolution an earlier run remembered",
            Self::Carried => "the tables an earlier round of its build staged",
            Self::Hit => "every crate's table, with no probe",
            Self::Narrowed => "a probe of the crates with no table",
            Self::Probed => "a probe of every crate",
            Self::Stored => "the resolution the store kept",
        };
        crate::progress::say(&format!(
            "rawr-import: the resolution was answered by {path}: {}",
            crate::bindings::Tally::of(settled, rawr),
        ));
    }
}

/// A sealed bundle's record as its build interpreted it: the bundle's
/// owner wire, its root and the interpretation.
struct Built {
    wire: [u8; BYTES],
    root: Box<Path>,
    decoded: Arc<replay::Decoded>,
}

/// What a deferred API graph rebuild reads of its evaluation. The rebuild
/// may run on `api::retained::Kept`'s background thread, so it takes these copies in
/// place of the evaluation, whose read sets stay on the owner thread.
struct Rebuild {
    toolchain: cargo::toolchain::Proof,
    target: Box<str>,
    profile: Box<str>,
    policy: crate::extract::Policy,
    reading: Option<crate::extract::Reading>,
}

impl Rebuild {
    fn of(evaluation: &Evaluation) -> Self {
        Self {
            toolchain: evaluation.cached.attestation.value().proof().clone(),
            target: evaluation.request.target.clone(),
            profile: evaluation.request.profile.clone(),
            policy: evaluation.request.policy.clone(),
            reading: evaluation.reading.clone(),
        }
    }
}

struct Preflight {
    request: Request,
    context: crate::context::Context,
    identity: cargo::Digest,
    semantic: cargo::Digest,
}

#[cfg(test)]
fn capture_context(
    request: &Request,
    limits: &Limits,
) -> Result<crate::context::Context, node::Error> {
    capture_context_in(request, limits, &node::GraphBudget::new())
}

/// Capture the owner route's context in the original attempt scope's graph
/// account.
fn scoped_context(
    request: &Request,
    limits: &Limits,
    scope: &crate::supervisor::snapshot::attempt::Scope,
) -> Result<crate::context::Context, node::Error> {
    capture_context_in(request, limits, scope.budget())
}

/// Test entry to the owner route's scoped context capture.
#[cfg(test)]
pub(in crate::cargo) fn scoped_context_for_test(
    request: &Request,
    limits: &Limits,
    scope: &crate::supervisor::snapshot::attempt::Scope,
) -> Result<crate::context::Context, node::Error> {
    scoped_context(request, limits, scope)
}

fn capture_context_in(
    request: &Request,
    limits: &Limits,
    graph_budget: &node::GraphBudget,
) -> Result<crate::context::Context, node::Error> {
    crate::context::Context::capture_config_in(
        &request.project_root,
        &request.config,
        &request.target,
        limits,
        graph_budget,
    )
    .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))
}

fn preflight(request: Request, context: crate::context::Context) -> Result<Preflight, node::Error> {
    let catalog = request.universe.as_ref().ok_or(node::Error::Codec(
        "resolution owner requires versioned universe",
    ))?;
    let manifest = cargo::render_manifest(&request, None)?;
    let placement = cargo::select_placement(&request, catalog, &manifest)?;
    let semantic = cargo::semantic_request_identity(&request, catalog.current())?;
    Ok(Preflight {
        request,
        context,
        identity: placement.request,
        semantic,
    })
}

pub(in crate::cargo) fn prepare_cached_in(
    request: Request,
    limits: &Limits,
    scope: &crate::supervisor::snapshot::attempt::Scope,
    sink: &dyn metrics::Sink,
    lane: &mut cargo::Lane,
    memos: &mut Memos,
) -> Result<Resolved, node::Error> {
    crate::progress::phase("reading Cargo configuration");
    let context = scoped_context(&request, limits, scope)?;
    let preflight = preflight(request, context)?;
    let attestation = cargo::toolchain::cached(&preflight.context, sink)?;
    evaluate(
        preflight,
        attestation,
        limits,
        sink,
        lane,
        memos,
        #[cfg(test)]
        None,
    )
}

/// A resolution ready for its API: a complete owner, or shared bindings
/// that every selected crate replayed (`crate::bindings`). Or the record
/// of a build that stopped before its probe, as its check recorded other
/// instances than the request kept (D869): its crates are written again
/// with them first, so nothing is probed, completed or kept for this one.
pub(crate) enum Resolved {
    Owner(Box<Ready>),
    Shared(Box<SharedReady>),
    Recorded(Box<Stopped>),
}

/// What the check of a build that stopped before its probe recorded: the
/// instances native code calls marked generics at (D869), and what native
/// code uses of the marked modules, whose new names need their bodies
/// (#1807).
pub(crate) struct Stopped {
    pub(crate) instances: rawr_import_model::record::Record,
    pub(crate) uses: Option<rawr_import_model::uses::Uses>,
    /// The rows of calls each unit's check wrote, by its package id, when
    /// the build stopped for the crates whose cells were missing
    /// (D1132.1).
    pub(crate) calls: Option<Vec<(Box<str>, String)>>,
}

/// The marker a cold attempt stops with when shared bindings answer it.
const SHARED: &str = "every selected crate replayed shared bindings";

/// The marker a cold attempt stops with when its check recorded new
/// instances.
const NEW_INSTANCES: &str = "the generated crates recorded new instances";

#[cfg(test)]
pub(in crate::cargo) fn evaluate_scripted(
    request: Request,
    cached: cargo::CachedToolchain,
    limits: &Limits,
    sink: &dyn metrics::Sink,
    lane: &mut cargo::Lane,
    memos: &mut Memos,
    script: ScriptFactory,
) -> Result<Ready, node::Error> {
    let expected_context = capture_context(&request, limits)?;
    if expected_context.identity() != cached.context.identity() {
        return Err(node::Error::Codec(
            "resolution owner context differs from sealed request",
        ));
    }
    let preflight = preflight(request, cached.context)?;
    match evaluate(
        preflight,
        cached.attestation,
        limits,
        sink,
        lane,
        memos,
        Some(script),
    )? {
        Resolved::Owner(ready) => Ok(*ready),
        Resolved::Shared(_) => Err(node::Error::State(SHARED)),
        Resolved::Recorded(_) => Err(node::Error::State(NEW_INSTANCES)),
    }
}

fn evaluate(
    preflight: Preflight,
    attestation: std::sync::Arc<node::Validated<cargo::toolchain::Attestation>>,
    limits: &Limits,
    sink: &dyn metrics::Sink,
    lane: &mut cargo::Lane,
    memos: &mut Memos,
    #[cfg(test)] script: Option<ScriptFactory>,
) -> Result<Resolved, node::Error> {
    let Preflight {
        request,
        context,
        identity,
        semantic,
    } = preflight;
    let cached = cargo::CachedToolchain {
        context,
        attestation,
    };
    crate::progress::phase("opening the cache");
    let store = cached.context.open_store()?;
    // A build that stops for the rows of crates whose cells are missing
    // is never answered by a kept product: its check writes them
    // (D1132.1). It keeps no product of its own either.
    let stopping = request.stops_for_calls();
    let mut keyed = identity.as_bytes().to_vec();
    if stopping {
        keyed.extend_from_slice(b"rawr.resolution.calls/v1");
    }
    let recipe = cached.context.discover_with_parents::<Product>(
        &keyed,
        &[node::Parent::validated(cached.attestation.as_ref())],
    )?;
    let accounts = node::account::Key::new()?;
    accounts.seed(
        store.graph_budget(),
        Accounts {
            input: input::Allocation::for_replay(limits),
            cargo: cargo::unit::Allocation::begin(limits),
            refused: false,
        },
    )?;
    // One capture of the request's authority answers every shared replay
    // of this evaluation: it runs the compiler for its identity.
    crate::progress::phase("reading the build environment");
    let current = input::bindings::Current::capture(
        lane.compilers(),
        &request.project_root,
        &request.config,
        limits,
    );
    let state = std::sync::Arc::new(Evaluation {
        request,
        cached,
        limits: *limits,
        store: store.clone(),
        identity,
        semantic,
        accounts,
        #[cfg(test)]
        script,
        captured: std::sync::Mutex::new(Captured {
            enabled: true,
            replay: None,
            current: None,
            built: None,
        }),
        current,
        replays: std::sync::Arc::clone(&memos.replays),
        reading: memos.reading(),
    });
    // A shared resolution whose request, toolchain, files and entries are
    // as they were: no Cargo and no tables (`memo`).
    let attestation = state.cached.attestation.content().digest().as_bytes();
    crate::progress::phase("checking for changes");
    if let Some(remembered) = state
        .current
        .as_ref()
        .filter(|_| !stopping)
        .and_then(|current| {
            memo::recall(
                state.cached.context.rawr(),
                state.identity.as_bytes(),
                &attestation,
                current,
                &mut memos.witnessed,
            )
        })
    {
        Answer::Remembered.say(&remembered.settled(), state.cached.context.rawr());
        return Ok(Resolved::Shared(Box::new(SharedReady {
            evaluation: state,
            parts: Parts::Remembered(Box::new(remembered)),
        })));
    }
    crate::progress::phase("searching the cache");
    let validator = std::sync::Arc::clone(&state);
    let mut left = Left::default();
    let node = match node::Evaluator::new(&store, sink).discover_bundled_budgeted(
        &recipe,
        move |value, graph| validator.validate(value, graph),
        |attempt| state.execute(attempt, &mut left, lane, memos),
    ) {
        Ok(node) => node,
        Err(error) => {
            if let Some(stopped) = left.recorded {
                return Ok(Resolved::Recorded(Box::new(stopped)));
            }
            return match left.shared {
                Some(parts) => {
                    if let Some(answer) = left.answer {
                        answer.say(&parts.settled, state.cached.context.rawr());
                    }
                    Ok(remembered(state, parts, &attestation))
                }
                None => Err(error),
            };
        }
    };
    let mut captured = state
        .captured
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let answer = if captured.built.is_some() {
        Answer::Probed
    } else {
        Answer::Stored
    };
    answer.say(&left.settled, state.cached.context.rawr());
    captured.enabled = false;
    let (wire, replay) = captured.replay.take().ok_or(node::Error::State(
        "admitted resolution lacks its successful replay",
    ))?;
    if wire != node.value().wire() {
        return Err(node::Error::State(
            "resolution replay belongs to a different candidate",
        ));
    }
    replay
        .input
        .require_account(store.graph_budget())
        .map_err(error)?;
    drop(captured);
    Ok(Resolved::Owner(Box::new(Ready {
        node,
        replay,
        evaluation: state,
        settled: left.settled,
        local_closures: left.local_closures,
    })))
}

/// The shared resolution `parts` gave, remembered for the next run (`memo`).
fn remembered(
    state: std::sync::Arc<Evaluation>,
    parts: Shared,
    attestation: &[u8; 32],
) -> Resolved {
    memo::remember(
        state.cached.context.rawr(),
        &memo::Resolution {
            request: state.identity.as_bytes(),
            attestation,
            identity: &parts.identity,
            native: &parts.native,
            files: &parts.files,
            settled: &parts.settled,
            local_closures: &parts.local_closures,
            generations: &parts.generations,
            materials: &parts.materials,
            document: &parts.document,
        },
    );
    Resolved::Shared(Box::new(SharedReady {
        evaluation: state,
        parts: Parts::Read(Box::new(parts)),
    }))
}

impl Evaluation {
    /// What the project's units compile with that their compiler units
    /// don't name, which keys their records (D1153.7).
    fn compile_flags(&self) -> crate::classify::flags::Flags {
        let request = &self.request;
        request.config.compile_flags(
            &request.project_root,
            self.cached.attestation.value().proof().native_paths().1,
            &request.target,
            &request.profile,
        )
    }

    fn initial_accounts(&self) -> Accounts {
        Accounts {
            input: input::Allocation::for_replay(&self.limits),
            cargo: cargo::unit::Allocation::begin(&self.limits),
            refused: false,
        }
    }

    fn bundle_commitment(
        &self,
        value: &Product,
        graph: &node::GraphBudget,
    ) -> Result<store::bundle::BundleCommitment, node::Error> {
        self.accounts.with(
            graph,
            || Ok(self.initial_accounts()),
            |accounts| {
                if accounts.refused {
                    return Err(node::Error::State("resolution owner account refused"));
                }
                let result = value
                    .bundle_commitment(&mut stored::Budget::borrow(
                        &self.limits,
                        &mut accounts.input,
                        graph,
                    ))
                    .map_err(error);
                if result.as_ref().is_err_and(refusal) {
                    accounts.refused = true;
                }
                result
            },
        )
    }

    /// Every replay checks the complete scope, the strongest any consumer asks
    /// for, so its stamps answer every later consumer of this evaluation.
    fn validate(
        &self,
        value: &Product,
        graph: &node::GraphBudget,
    ) -> Result<Box<[u8]>, node::Error> {
        let built = {
            let mut captured = self
                .captured
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if !captured.enabled
                && captured.current.as_ref().is_some_and(|current| {
                    current.wire == value.wire() && current.watched.unchanged()
                })
            {
                return value.completed();
            }
            captured.built.take_if(|built| built.wire == value.wire())
        };
        // A recorded file changed: this candidate is another save's, and
        // stays for a return to it (#1794). A refused candidate leaves the
        // capture of the one a lookup admitted before it; a replay that
        // succeeds replaces it.
        if recorded::find(&self.replays, self.cached.context.rawr(), &value.wire())
            .is_some_and(|recorded| recorded.changed())
        {
            return Err(node::Error::Superseded);
        }
        // A resolution made before the nightly's stale build-script run is
        // cleaned holds that run's outputs: it is a miss, so the cold build
        // cleans and runs the script again (D742).
        let nightly = crate::deps::nightly_directory(
            &rawr_location::env::home_in(self.cached.context.cargo_home()),
            self.cached.context.rawr(),
        );
        if crate::bindings::Stale::of(&nightly).awaits(self.cached.context.rawr()) {
            return Err(node::Error::Transform(
                "a build script's run in the nightly directory is stale".into(),
            ));
        }
        let outcome = self.accounts.with(
            graph,
            || Ok(self.initial_accounts()),
            |accounts| {
                if accounts.refused {
                    return Err(node::Error::State("resolution owner account refused"));
                }
                let result = (|| {
                    let mut budget =
                        stored::Budget::borrow(&self.limits, &mut accounts.input, graph);
                    let stored =
                        bundle::Stored::decode(&value.bundle, &mut budget).map_err(error)?;
                    let observed = stored
                        .read_published_scoped_for_replay(
                            &self.store,
                            <Product as node::Value>::KIND,
                            <Product as node::Value>::SCHEMA,
                            node::content_digest::<Product>(&value.wire()),
                            &mut budget,
                            node::read_set::Scope::Complete,
                        )
                        .map_err(error)?;
                    let replay = self.replay(observed, &mut accounts.cargo, built)?;
                    if replay.completion.proof().complete().as_bytes() != &value.complete {
                        return Err(node::Error::Codec(
                            "resolution owner completion identity differs",
                        ));
                    }
                    Ok((replay, value.completed()?))
                })();
                if result.as_ref().is_err_and(refusal) {
                    accounts.refused = true;
                }
                result
            },
        );
        #[cfg(test)]
        REPLAYS.with(|replays| replays.set(replays.get() + 1));
        let (mut replay, completed) = outcome?;
        if let Some(bundle) = replay.watched.bundle() {
            recorded::keep(
                &self.replays,
                self.cached.context.rawr(),
                &value.wire(),
                || Recorded::of(replay.decoded.entries(), bundle),
            );
        }
        let mut captured = self
            .captured
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        captured.current = Some(Current {
            wire: value.wire(),
            watched: std::mem::take(&mut replay.watched),
        });
        if captured.enabled {
            captured.replay = Some((value.wire(), replay));
        }
        Ok(completed)
    }

    /// Replay one observed bundle. Its record is interpreted as the stage
    /// kept it, else as the `built` evaluation that sealed this bundle
    /// interpreted it, else decoded.
    fn replay(
        &self,
        observed: bundle::PendingReplay<'_, '_, '_>,
        cargo_account: &mut cargo::unit::Allocation,
        built: Option<Built>,
    ) -> Result<replay::Replay, node::Error> {
        let definition = self
            .request
            .universe
            .as_ref()
            .ok_or(node::Error::Codec("resolution owner universe absent"))?
            .current();
        let paths = observed.paths();
        // Observation already hashed the current control files against these
        // sealed commitments; staged values are exact owned bytes they name.
        let lock_commitment = observed.commitment(paths.final_form().lock())?;
        let receipt_commitment = observed.commitment(paths.receipt())?;
        let record_commitment = observed.commitment(paths.record())?;
        // The stage is looked up and written while it is borrowed, and the
        // files are read once the borrow has ended.
        let staged_lock = Replays::borrow(&self.replays)
            .stage
            .lock
            .as_ref()
            .filter(|(limits, lock)| {
                *limits == self.limits && lock.names(definition, lock_commitment)
            })
            .map(|(_, lock)| lock.clone());
        let lock = match staged_lock {
            Some(lock) => {
                stage_hit();
                lock
            }
            None => {
                let lock_bytes = read(paths.final_form().lock())?;
                observed.require_bytes(paths.final_form().lock(), &lock_bytes)?;
                let lock = definition.candidate(lock_bytes.into_boxed_slice())?;
                Replays::borrow(&self.replays).stage.lock = Some((self.limits, lock.clone()));
                lock
            }
        };
        let staged_receipt = Replays::borrow(&self.replays)
            .stage
            .receipt
            .as_ref()
            .filter(|staged| {
                staged.limits == self.limits
                    && staged.universe == *definition.identity()
                    && staged.commitment == receipt_commitment
            })
            .map(|staged| staged.receipt.clone());
        let receipt = match staged_receipt {
            Some(receipt) => {
                stage_hit();
                receipt
            }
            None => {
                let receipt_bytes = read(paths.receipt())?;
                observed.require_bytes(paths.receipt(), &receipt_bytes)?;
                let receipt = cargo::universe::Receipt::parse(&receipt_bytes, definition)?;
                Replays::borrow(&self.replays).stage.receipt = Some(StagedReceipt {
                    limits: self.limits,
                    universe: *definition.identity(),
                    commitment: receipt_commitment,
                    receipt: receipt.clone(),
                });
                receipt
            }
        };
        if !receipt.matches_request(self.identity) {
            return Err(node::Error::Codec(
                "resolution bundle receipt belongs to another request",
            ));
        }
        let toolchain = self.cached.attestation.value().proof();
        let context = definition.validate_context(
            &self.request.target,
            &self.request.profile,
            toolchain.rustc_commit(),
            toolchain.cargo_commit(),
            self.request.config.projection_schema(),
            self.request.toolchain.schemas().graph(),
            self.request.toolchain.schemas().unit(),
            cold::cohort(&self.request, paths)?,
            self.request.config.universe_context(),
            self.request.config.digest(),
        )?;
        // The record interpretation is pure over the sealed bytes this
        // observation hashed and over these exact associations; a staged one is
        // reused only when every component agrees, else decoded afresh.
        let key = RecordKey {
            limits: self.limits,
            universe: *definition.identity(),
            request: self.identity,
            lock: lock_commitment,
            receipt: receipt_commitment,
            record: record_commitment,
            context,
        };
        let kept = Replays::borrow(&self.replays).stage.record(
            &key,
            paths.root(),
            &self.request.target,
            &self.request.profile,
        );
        if kept.is_some() {
            stage_hit();
        }
        let fresh = match &kept {
            Some(_) => None,
            None => Some((
                Box::<Path>::from(paths.root()),
                Box::<str>::from(&*self.request.target),
                Box::<str>::from(&*self.request.profile),
            )),
        };
        // The bundle this evaluation sealed, observed where it sealed it
        // under the same context: the observation hashed its record against
        // the commitment the build sealed from the bytes it interpreted.
        let kept = kept.or_else(|| {
            built
                .filter(|built| *built.root == *paths.root() && built.decoded.context() == context)
                .map(|built| built.decoded)
        });
        crate::progress::phase("restoring the cached resolution");
        let replaying = std::time::Instant::now();
        let replay = self
            .request
            .replay_observed_in(
                &self.cached,
                observed,
                Some(self.cached.context.cargo_home()),
                definition,
                lock,
                self.identity,
                context,
                Some(receipt),
                kept,
                &self.replays,
                &self.limits,
                &self.limits,
                cargo_account,
            )
            .map_err(error)?;
        crate::progress::timed("the resolution's bundle was replayed", replaying.elapsed());
        if let Some((root, target, profile)) = fresh {
            Replays::borrow(&self.replays)
                .stage
                .keep_record(StagedRecord {
                    key,
                    root,
                    target,
                    profile,
                    decoded: Arc::clone(&replay.decoded),
                });
        }
        Ok(replay)
    }

    fn execute(
        &self,
        attempt: store::bundle::Attempt,
        left: &mut Left,
        lane: &mut cargo::Lane,
        memos: &mut Memos,
    ) -> Result<node::Bundled<Product>, node::Error> {
        let graph = self.store.graph_budget();
        self.accounts.with(
            graph,
            || Ok(self.initial_accounts()),
            |accounts| {
                if accounts.refused {
                    return Err(node::Error::State("resolution owner account refused"));
                }
                // A demand round the store lacks, of the build an earlier
                // round of this owner completed: its tables, grown by its
                // probe run again (`carried`). A round the store holds is
                // that node, as the next run reads it, so the store is asked
                // first: a carried API in its place keys the check apart
                // from the next run's (#400).
                // A project whose runner was never built runs the runner's
                // build scripts now, so an extraction compiles with their
                // outputs (D609.4, D1148.4).
                crate::runner::ahead::start(lane, &self.cached.context);
                let attestation = self.cached.attestation.content().digest();
                let mut tables = self.request.tables().clone();
                if let Some(parts) =
                    self.carried_parts(&memos.carried, &attestation.as_bytes(), &mut tables)
                {
                    left.shared = Some(parts);
                    left.answer = Some(Answer::Carried);
                    return Err(node::Error::State(SHARED));
                }

                (|| {
                    // Taking the Cargo account transfers actual spent ownership into the
                    // cold harness. Any failed tail remains terminal in this graph.
                    accounts.refused = true;
                    let cargo_account = std::mem::replace(
                        &mut accounts.cargo,
                        cargo::unit::Allocation::begin(&self.limits),
                    );
                    let layout = layout::Layout::bind(attempt, graph)?;
                    crate::progress::harnessed();
                    #[cfg(test)]
                    let script = self
                        .script
                        .map(|factory| factory(&self.request, &self.cached, &layout));
                    // A script answers every Cargo command a cold
                    // preparation runs, so none is answered from Cargo's
                    // remembered outputs.
                    #[cfg(test)]
                    if script.is_some() {
                        memos.remembered = super::remembered::Remembered::default();
                    }
                    let run = || {
                        self.execute_in(layout, cargo_account, accounts, tables, left, lane, memos)
                            .map_err(|error| self.settle(error))
                    };
                    #[cfg(test)]
                    if let Some(script) = script {
                        return script.run_result(run).map_err(|error| {
                            node::Error::Transform(error.to_string().into_boxed_str())
                        })?;
                    }
                    run()
                })()
            },
        )
    }

    /// `error`, or the file whose edit explains it when Cargo's answer
    /// drifted from what the request read (`Request::changed`).
    fn settle(&self, error: node::Error) -> node::Error {
        if error.drifted() {
            self.request.changed(&self.limits, None, &error).into()
        } else {
            error
        }
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "one cold attempt's layout and accounts, with the owner's lane and memos"
    )]
    fn execute_in(
        &self,
        layout: layout::Layout,
        cargo_account: cargo::unit::Allocation,
        accounts: &mut Accounts,
        mut tables: crate::extract::plan::replayed::Tables,
        left: &mut Left,
        lane: &mut cargo::Lane,
        memos: &mut Memos,
    ) -> Result<node::Bundled<Product>, node::Error> {
        let graph = self.store.graph_budget();
        crate::progress::phase("preparing the workspace");
        let preparing = std::time::Instant::now();
        let mut harness = self.request.prepare_harness_in(
            &layout,
            &self.cached,
            &self.limits,
            &self.limits,
            cargo_account,
            &mut memos.remembered,
        )?;
        crate::progress::timed("the resolution's harness was prepared", preparing.elapsed());
        // Every selected crate's table in the home: no nightly build and no
        // probe. The attempt is abandoned; the API is read from the tables.
        // When the only crates that don't replay have no table, lack a unit
        // or changed inputs, as an edited member, the probe extracts those
        // alone, and the API is read from the tables then (D1153.1, #1794).
        let final_form = layout.final_form();
        let basis = carried::Basis {
            plan: &harness.extraction_plan,
            graph: &harness.initial,
            metadata: &harness.metadata,
            selected: &harness.selected,
            toolchain: &harness.toolchain,
            manifest: final_form.manifest(),
            lock: final_form.lock(),
        };
        let mut narrowed = None;
        if !self.request.stops_for_calls() {
            crate::progress::phase("loading cached bindings");
            let mut answer = Answer::Hit;
            let attestation = self.cached.attestation.content().digest().as_bytes();
            let mut replayed = self.shared_parts(&basis, &mut tables);
            // A round of this build an earlier process completed kept its
            // probe plan: it runs again for the crates whose tables lack a
            // unit, and no harness is built (#2755).
            if let Err(unreplayed) = &replayed
                && let Some(reprobe) = self.kept_reprobe(&memos.carried, &attestation)
                && self.reprobed(&reprobe, unreplayed, basis.plan)
            {
                answer = Answer::Carried;
                replayed = self.shared_parts(&basis, &mut tables);
            }
            match replayed {
                Ok(parts) => {
                    left.shared = Some(parts);
                    left.answer = Some(answer);
                    return Err(node::Error::State(SHARED));
                }
                Err(unreplayed) => match unreplayed.narrowed() {
                    Some(crates) if narrowing::open(self.cached.context.rawr()) => {
                        if crate::progress::verbose() {
                            crate::progress::say(&format!(
                                "rawr-import: {unreplayed}, so {} crates are probed alone",
                                crates.len()
                            ));
                        }
                        narrowed = Some(Box::<[Box<str>]>::from(crates));
                    }
                    // A probe of every crate, and why, for a verbose run.
                    _ => {
                        if crate::progress::verbose() {
                            crate::progress::say(&format!(
                                "rawr-import: the shared tables don't answer, so every crate is \
                                 probed: {unreplayed}"
                            ));
                        }
                    }
                },
            }
        }
        // The whole plan, which a narrowed probe's tables are read under.
        let carrying = carried::Carried::of(
            &harness,
            final_form.manifest(),
            final_form.lock(),
            &self.limits,
        );
        if let Some(missing) = &narrowed {
            harness.extraction_plan.narrow(missing);
        }
        crate::progress::phase("preparing the type-check");
        let built = self.request.build_harness_in(
            &self.cached,
            &layout,
            harness,
            &self.limits,
            &self.limits,
        )?;
        // A build whose crates' cells were missing stops after its check,
        // and the prepared set is computed from the rows it wrote before
        // anything is probed (D1132.1), as for new instances below.
        if self.request.stops_for_calls() {
            let calls = built
                .recorded_calls()
                .map_err(|error| node::Error::Transform(error.to_string().into_boxed_str()))?;
            let (instances, uses) = built
                .recorded(&self.limits)
                .unwrap_or_else(|| (self.request.kept.clone().unwrap_or_default(), None));
            left.recorded = Some(Stopped {
                instances,
                uses,
                calls: Some(calls),
            });
            return Err(node::Error::State(NEW_INSTANCES));
        }
        // A check that recorded new instances is checked again with them,
        // whose build this probe would not be (D869), and so is one whose
        // uses have the crates written with other bodies (#1807).
        if (self.request.kept.is_some() || self.request.bodies.is_some())
            && let Some((instances, uses)) = built.recorded(&self.limits)
        {
            let new_instances = self
                .request
                .kept
                .as_ref()
                .is_some_and(|kept| instances != *kept && !instances.instances().is_empty());
            let rewritten = self
                .request
                .bodies
                .as_ref()
                .zip(uses.as_ref())
                .is_some_and(|(bodies, uses)| bodies.rewritten(uses));
            if new_instances || rewritten {
                left.recorded = Some(Stopped {
                    instances,
                    uses,
                    calls: None,
                });
                return Err(node::Error::State(NEW_INSTANCES));
            }
        }
        let mut completed = self.request.complete_parts_in(
            lane,
            &self.cached,
            &layout,
            built,
            &self.limits,
            &self.limits,
        )?;
        left.settled = std::mem::take(&mut completed.settlement);
        if let Some(capture) = completed.capture.as_ref() {
            left.local_closures = capture.local_closures().into();
        }
        // The probe staged the missing crates' tables: every crate's table
        // answers now, and the attempt is abandoned as a hit's is. The
        // probe's settlement publishes the tables it made.
        if narrowed.is_some() {
            // The run starts again, and every crate of this project is
            // probed from then on (D1153.1).
            let unanswered = || {
                narrowing::failed(self.cached.context.rawr());
                node::Error::Importer(Box::new(crate::Error::Unanswered))
            };
            // The carried plan leaves its demand out; the tables are read
            // for this request's, as the probe extracted them.
            let plan = carrying
                .plan()
                .carry(&self.limits)
                .demand(&self.request.demand)
                .map_err(|_| unanswered())?;
            // A source edited while the probe ran leaves the probe's tables
            // answering an older build: the run starts again and narrows to
            // the edited crates, since the probe did not fail (#1794).
            let mut parts = self
                .shared_parts(&carrying.basis(&plan), &mut tables)
                .map_err(|unreplayed| {
                    let edited = unreplayed.edited();
                    if crate::progress::verbose() {
                        let next = if edited {
                            "the preparation starts again"
                        } else {
                            "the preparation starts again, probing every crate"
                        };
                        eprintln!(
                            "rawr-import: the narrowed probe's tables don't answer, so {next}: \
                             {unreplayed}"
                        );
                    }
                    if edited {
                        node::Error::Importer(Box::new(crate::Error::Unanswered))
                    } else {
                        unanswered()
                    }
                })?;
            // Settling keeps the first entry of each key: the tables the
            // probe extracted publish, where the hit only read them staged.
            let mut settled = std::mem::take(&mut left.settled);
            settled.append(&mut parts.settled);
            parts.settled = settled;
            left.shared = Some(parts);
            left.answer = Some(Answer::Narrowed);
            return Err(node::Error::State(SHARED));
        }
        let reprobe = completed
            .capture
            .as_mut()
            .and_then(crate::extract::plan::Capture::take_reprobe);
        // The build's own completion names the product; the one replay after
        // publication proves the bundle reaches it, so the sealed bundle is
        // not replayed here as well.
        let complete = *completed
            .universe
            .ok_or(node::Error::Codec(
                "complete resolution did not retain its universe proof",
            ))?
            .complete()
            .as_bytes();
        crate::progress::phase("saving the resolution");
        let sealing = std::time::Instant::now();
        let root = Box::<Path>::from(layout.root());
        let (sealed, decoded) = self.seal_completed(completed, layout, accounts, graph)?;
        crate::progress::timed("the resolution's bundle was sealed", sealing.elapsed());
        let (stored, pending) = sealed.into_parts();
        let product = Product {
            bundle: stored.encode(),
            complete,
        };
        self.captured
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .built = Some(Built {
            wire: product.wire(),
            root,
            decoded,
        });
        let bundled = node::Bundled::validate(product, pending, |value, _| value.completed())?;
        accounts.refused = false;
        let attestation = self.cached.attestation.content().digest();
        if let (Some(reprobe), Some(key)) = (
            reprobe,
            carried::key(&self.request, &attestation.as_bytes()),
        ) {
            reprobe.keep(&crate::bindings::staged(self.cached.context.rawr()), &key);
            memos.carried.keep(key, carrying.probed(reprobe));
        }
        Ok(bundled)
    }

    /// Seal the completed build's bundle, and interpret its record from
    /// what the build bound of the same bytes: the replay that admits the
    /// bundle parses none of its Cargo documents again (#1836).
    fn seal_completed(
        &self,
        completed: cargo::CompletedHarness,
        layout: layout::Layout,
        accounts: &mut Accounts,
        graph: &node::GraphBudget,
    ) -> Result<(bundle::Sealed, Arc<replay::Decoded>), node::Error> {
        // Consuming the cold result here releases its encoding buffers
        // before current replay builds the validated owner.
        accounts.cargo = completed.cargo_allocation;
        // The graph's reachability walks start from the account as the
        // replay finds it, as a graph that replay parsed would.
        let mut unit = completed.build_unit;
        unit.bind_reachability(&accounts.cargo, &self.limits)?;
        let pending = completed.replayed.ok_or(node::Error::Codec(
            "complete resolution did not retain its universe evidence",
        ))?;
        let retained = completed.observations.ok_or(node::Error::Codec(
            "complete resolution did not retain its observations",
        ))?;
        let (stored, original) =
            stored::Stored::capture(completed.input, &self.limits, graph).into_parts();
        accounts.input.absorb(original)?;
        let stored = stored.map_err(error)?;
        let capture = completed.capture.as_ref().ok_or(node::Error::Codec(
            "native input capture cannot enter API replay",
        ))?;
        let scope = super::content::Scope::from_observations(
            layout.root(),
            &stored,
            &retained.build,
            capture,
            &completed.toolchain,
            &self.request.target,
            graph,
        )?;
        let mut budget = stored::Budget::borrow(&self.limits, &mut accounts.input, graph);
        let bytes = match capture.namespace() {
            Some(namespace) => stored::Record::encode_with_namespace(
                retained.documents.metadata.bytes(),
                retained.documents.units.bytes(),
                &retained.build,
                &stored,
                namespace,
                &mut budget,
            ),
            None => stored::Record::encode(
                retained.documents.metadata.bytes(),
                retained.documents.units.bytes(),
                &retained.build,
                &stored,
                &mut budget,
            ),
        }
        .map_err(error)?;
        let record = stored::Record::decode(&bytes, &mut budget).map_err(error)?;
        let decoded = self
            .request
            .decode_built_in(
                layout.paths(),
                &record,
                replay::Parsed {
                    metadata: completed.metadata,
                    graph: unit,
                    selected: completed.selected,
                    internal: completed.internal,
                    pending,
                },
                &mut budget,
            )
            .map_err(error)?;
        crate::progress::sealed();
        let sealed =
            bundle::Stored::capture(layout, &record, &scope, &mut budget).map_err(error)?;
        Ok((sealed, decoded))
    }
}

/// The projects whose narrowed probe left tables that don't answer, in
/// this process (D1153.1).
mod narrowing {
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};
    use std::sync::Mutex;

    static FAILED: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

    /// Whether a probe of the project whose Rawr directory is `rawr` may
    /// be narrowed to the crates whose tables don't answer: none of its
    /// narrowed probes failed yet. One that failed starts the run again,
    /// and every later probe of the project, whatever its demand or its
    /// crates, extracts every crate. The crates a run again finds lacking
    /// are often fewer than the failed probe's, since that probe staged
    /// tables, so a record of the crates would let it narrow again, and
    /// each of its restarts would fail as the first did (#2776).
    pub(super) fn open(rawr: &Path) -> bool {
        FAILED.lock().is_ok_and(|failed| !failed.contains(rawr))
    }

    /// Record that a narrowed probe of the project at `rawr` left tables
    /// that don't answer. Tables that don't answer because a source changed
    /// while the probe ran are no failure, and are not recorded.
    pub(super) fn failed(rawr: &Path) {
        if let Ok(mut failed) = FAILED.lock() {
            failed.insert(rawr.to_path_buf());
        }
    }

    #[cfg(test)]
    mod tests {
        /// A project narrows while none of its narrowed probes failed;
        /// after one fails none of its probes is narrowed, and another
        /// project's still is.
        #[test]
        fn a_failed_narrowed_probe_closes_narrowing_for_its_project_alone() {
            let root = std::env::temp_dir().join(format!("rawr-narrowing-{}", std::process::id()));
            let (failing, other) = (root.join("failing"), root.join("other"));
            assert!(super::open(&failing));
            assert!(super::open(&failing), "a narrowed probe that answers");
            super::failed(&failing);
            assert!(!super::open(&failing));
            assert!(super::open(&other));
        }
    }
}

fn read(path: &Path) -> Result<Vec<u8>, node::Error> {
    cargo::read_whole("resolution replay control", path).map_err(Into::into)
}

fn error(error: stored::Error) -> node::Error {
    match error {
        stored::Error::Graph(error) | stored::Error::Bundle(error) => error,
        stored::Error::Input(crate::Error::Node { source, .. }) => *source,
        stored::Error::Input(error) => error.into(),
        stored::Error::Allocation(source) => crate::Error::Allocation {
            operation: "stored input replay",
            source,
        }
        .into(),
        stored::Error::Overflow => node::Error::Allocation,
        stored::Error::Observation(stored::observe::Error::Allocation) => node::Error::Allocation,
        stored::Error::Observation(stored::observe::Error::Io { operation, source }) => {
            node::Error::ObservationIo { operation, source }
        }
        stored::Error::Refused => {
            node::Error::Importer(Box::new(crate::Error::InputAccountRefused))
        }
        error => node::Error::Transform(error.to_string().into_boxed_str()),
    }
}

fn refusal(mut error: &node::Error) -> bool {
    loop {
        match error {
            node::Error::Limit { .. } | node::Error::Allocation => return true,
            node::Error::Importer(importer) => match importer.as_ref() {
                crate::Error::InputAccountRefused
                | crate::Error::Limit { .. }
                | crate::Error::Allocation { .. } => return true,
                crate::Error::Node { source, .. } => error = source,
                _ => return false,
            },
            _ => return false,
        }
    }
}

/// What shared bindings gave a run in place of its nightly build and probe:
/// the sidecar document the tables replay, what binds it, the resolution
/// it was read under, and the proof of the files that run read.
pub(crate) struct Shared {
    materials: Materials,
    identity: [u8; 32],
    settled: Vec<crate::bindings::Settled>,
    /// The resolution's registry and git packages whose closure reaches a
    /// path package (`shared::local_closures`).
    local_closures: Box<[Box<str>]>,
    generations: Vec<(String, String)>,
    proof: input::proof::Proof,
    /// The files `proof` names, and the digest of the run's native inputs,
    /// as the next run remembers them (`memo`).
    files: Vec<memo::File>,
    native: [u8; 32],
    /// The tables' replays, for the next round of the owner that keeps
    /// them.
    tables: crate::extract::plan::replayed::Tables,
    /// The document the tables replayed, staged until it is remembered.
    document: crate::extract::plan::document::Written,
}

/// What the API is built from, when a consumer rebuilds it.
/// All plain data, so a remembered resolution keeps it on disk and builds
/// the API with no Cargo, no tables and no store (`memo`).
struct Materials {
    document: crate::extract::Sidecar,
    external: Vec<crate::extract::ExternalBinding>,
    context: rawr_import_model::api::Context,
}

impl Evaluation {
    /// The shared bindings of every selected crate, when the home has them
    /// all and they replay this demand. Each table `tables` holds a replay
    /// of for this demand is not read again, and each one read is kept
    /// there. The final-form harness is kept under the project's Rawr
    /// directory, where the runner reads it.
    fn shared_parts(
        &self,
        harness: &carried::Basis<'_>,
        tables: &mut crate::extract::plan::replayed::Tables,
    ) -> Result<Shared, Unreplayed> {
        let current = self.current.as_ref().ok_or(Unreplayed::Unanswered)?;
        let staged = memo::staged(self.cached.context.rawr());
        let shared = harness.plan.shared_document(
            harness.graph,
            harness.metadata,
            current,
            tables,
            &staged,
            self.request.keeping(),
        )?;
        let harnessed = self.harnessed(harness, shared, tables);
        if harnessed.is_none() {
            let _ = std::fs::remove_file(&staged.document);
            let _ = std::fs::remove_file(&staged.handshakes);
        }
        harnessed.ok_or(Unreplayed::Unanswered)
    }

    /// The shared bindings `shared` gave, with the harness they were read
    /// under kept where the runner reads it, and `tables` for the next
    /// round.
    fn harnessed(
        &self,
        harness: &carried::Basis<'_>,
        shared: crate::extract::plan::SharedDocument,
        tables: &mut crate::extract::plan::replayed::Tables,
    ) -> Option<Shared> {
        use sha2::{Digest as _, Sha256};
        let kept = self.cached.context.rawr().join("shared");
        std::fs::create_dir_all(&kept).ok()?;
        let mut entries = Vec::new();
        let mut files = Vec::new();
        let mut native = Sha256::new();
        native.update(b"rawr.bindings.native/v1");
        native.update(shared.identity);
        // A file not there yet, as a lock cargo has not written, is watched
        // for its appearance. Each digest is remembered for the file's
        // identity, so the next run's recall of this resolution reads none
        // of these files again (#1780). A file that can't be read for
        // another reason may be there: what the resolution read can't be
        // stated, so the tables give no answer and nothing is remembered.
        let mut file = |role: input::proof::Role, path: &Path| -> Option<()> {
            let text = path.to_str()?;
            match memo::read(path).ok()? {
                Some((bytes, digest)) => {
                    native.update(digest);
                    files.push(memo::File::new(role, text, Some((bytes, digest))));
                    entries.push(input::proof::Entry::File {
                        role,
                        package_id: None,
                        path: text.into(),
                        named: None,
                        bytes,
                        digest,
                    });
                }
                None => {
                    native.update(text.as_bytes());
                    files.push(memo::File::new(role, text, None));
                    entries.push(input::proof::Entry::Missing {
                        role,
                        package_id: None,
                        path: text.into(),
                    });
                }
            }
            Some(())
        };
        for (from, name) in [
            (harness.manifest, "Cargo.toml"),
            (harness.lock, "Cargo.lock"),
        ] {
            let to = kept.join(name);
            // A copy of a sealed bundle's file keeps its read-only mode:
            // the next copy replaces it.
            let _ = std::fs::remove_file(&to);
            std::fs::copy(from, &to).ok()?;
            file(input::proof::Role::Harness, &to)?;
        }
        for authority in &self.request.inputs {
            file(input::proof::Role::Authority, authority.path())?;
        }
        let native: [u8; 32] = native.finalize().into();
        let lock = std::fs::read(harness.lock).ok()?;
        let universe = self
            .request
            .universe
            .as_ref()?
            .current()
            .semantic_identity();
        Some(Shared {
            materials: Materials {
                document: crate::extract::Sidecar::Framed {
                    document: shared.document.document().open().ok()?,
                    handshakes: shared.document.handshakes().open().ok()?,
                },
                external: shared.external,
                context: crate::extract::shared_context(
                    harness.metadata,
                    harness.graph,
                    harness.selected,
                    harness.toolchain,
                    &self.request.target,
                    &self.request.profile,
                    &self.limits,
                )
                .ok()?
                .locked(universe, &lock),
            },
            identity: shared.identity,
            settled: shared.settled,
            local_closures: harness.plan.local_closures().into(),
            generations: shared.generations,
            proof: input::proof::Proof::shared(
                entries.into_boxed_slice(),
                native,
                &shared.witnesses,
            ),
            files,
            native,
            tables: std::mem::take(tables),
            document: shared.document,
        })
    }
}

/// Shared bindings ready for the API (`Resolved::Shared`).
pub(crate) struct SharedReady {
    evaluation: std::sync::Arc<Evaluation>,
    parts: Parts,
}

/// What a shared resolution answered with: the tables this run read, or
/// what an earlier run remembered (`memo`).
enum Parts {
    Read(Box<Shared>),
    Remembered(Box<memo::Memo>),
}

/// What a crate macro's expansion runs against when shared bindings
/// answered the resolution, so no build of it was kept: its harness built
/// again in a directory of the project's own, only when an expansion needs
/// it (D609). The build reads the units the resolution's own check left in
/// the nightly's directory, so it compiles none of the dependencies again.
/// It outlives the resolution's API.
#[derive(Clone)]
pub struct Expander {
    evaluation: std::sync::Arc<Evaluation>,
}

/// Where an [`Expander`] builds, in the project's Rawr directory.
const EXPANSION_DIRECTORY: &str = "expand/resolution";
/// Beside it: the build of the resolution the directory holds
/// ([`carried::key`]).
const EXPANSION_KEY: &str = "expand/resolution.key";

impl Expander {
    /// The basis of this resolution's build: the one its directory holds
    /// while it is of the same build and its files are there, else one
    /// built now, which replaces it.
    ///
    /// # Errors
    ///
    /// The harness can't be prepared or built, or names no crate a macro
    /// may come from.
    pub fn basis(&self) -> crate::Result<rawr_import_vocabulary::expand::Basis> {
        let evaluation = &self.evaluation;
        let rawr = evaluation.cached.context.rawr();
        let (root, record) = (rawr.join(EXPANSION_DIRECTORY), rawr.join(EXPANSION_KEY));
        let attestation = evaluation.cached.attestation.content().digest();
        let key = carried::key(&evaluation.request, &attestation.as_bytes())
            .map(|key| crate::extract::engine::hex(&key))
            .ok_or_else(|| crate::Error::Request {
                reason: "a crate macro's expansion needs the resolution's Cargo view".into(),
            })?;
        if std::fs::read_to_string(&record).is_ok_and(|kept| kept == key)
            && let Some(basis) = rawr_import_vocabulary::expand::Basis::kept(&root)
        {
            return Ok(basis);
        }
        let _ = std::fs::remove_file(&record);
        let node = |operation| {
            move |source| crate::Error::Node {
                operation,
                source: Box::new(source),
            }
        };
        let budget = evaluation.store.graph_budget();
        let layout = layout::Layout::directory(root.clone(), budget)
            .map_err(node("an expansion's resolution directory"))?;
        let limits = &evaluation.limits;
        let harness = evaluation.request.prepare_harness_in(
            &layout,
            &evaluation.cached,
            limits,
            limits,
            cargo::unit::Allocation::begin(limits),
            &mut super::remembered::Remembered::default(),
        )?;
        let built = evaluation.request.build_harness_in(
            &evaluation.cached,
            &layout,
            harness,
            limits,
            limits,
        )?;
        let cargo::Built { harness, build } = built;
        let expansion = harness.extraction_plan.expansion(
            &build,
            &harness.initial,
            &harness.metadata,
            limits,
            layout.budget(),
        )?;
        let basis = crate::expand::launch::basis(&expansion);
        if basis.externs.is_empty() {
            return Err(crate::Error::Request {
                reason: "the resolution built no crate a macro may come from".into(),
            });
        }
        basis.keep(&root).map_err(|source| crate::Error::Io {
            operation: "keep an expansion's basis",
            path: root.clone(),
            source,
        })?;
        std::fs::write(&record, key).map_err(|source| crate::Error::Io {
            operation: "record an expansion's resolution",
            path: record,
            source,
        })?;
        Ok(basis)
    }
}

impl SharedReady {
    /// What a crate macro's expansion runs against, built when one needs
    /// it ([`Expander`]).
    pub(crate) fn expander(&self) -> Expander {
        Expander {
            evaluation: std::sync::Arc::clone(&self.evaluation),
        }
    }

    /// The replays of the shared tables this run read, for its owner's next
    /// round: none when an earlier run's resolution was remembered.
    pub(crate) fn take_tables(&mut self) -> Option<crate::extract::plan::replayed::Tables> {
        match &mut self.parts {
            Parts::Read(parts) => Some(std::mem::take(&mut parts.tables)),
            Parts::Remembered(_) => None,
        }
    }

    /// The shared tables this run used, whose build scripts the runner's
    /// build settles.
    pub(crate) fn settlement(&mut self) -> crate::bindings::Settlement {
        let (entries, local_closures) = match &mut self.parts {
            Parts::Read(parts) => (
                std::mem::take(&mut parts.settled),
                parts.local_closures.clone(),
            ),
            Parts::Remembered(memo) => (memo.settled(), memo.local_closures().into()),
        };
        crate::bindings::Settlement {
            entries,
            local_closures,
            bindings: Some(crate::bindings::directory(
                self.evaluation.cached.context.cargo_home(),
            )),
            rawr: Some(self.evaluation.cached.context.rawr().to_path_buf()),
            nightly: Some(crate::deps::nightly_directory(
                &rawr_location::env::home_in(self.evaluation.cached.context.cargo_home()),
                self.evaluation.cached.context.rawr(),
            )),
            flags: self.evaluation.compile_flags(),
        }
    }

    pub(crate) fn retain_api(
        self,
        limits: &Limits,
    ) -> crate::Result<crate::api::retained::Continuation> {
        use sha2::{Digest as _, Sha256};
        let Self { evaluation, parts } = self;
        let stale = || crate::Error::Request {
            reason: "a cached build of the program's dependencies could not be read".into(),
        };
        let rawr = evaluation.cached.context.rawr().to_path_buf();
        let (identity, proof, materials) = match parts {
            Parts::Read(parts) => {
                let Shared {
                    materials,
                    identity,
                    proof,
                    ..
                } = *parts;
                (identity, proof, Ok(materials))
            }
            Parts::Remembered(memo) => (
                memo.identity().ok_or_else(stale)?,
                memo.proof().ok_or_else(stale)?,
                Err(memo),
            ),
        };
        // The API is kept under everything its header names: the request,
        // the document, and the context it was read under. A shared
        // context names the Cargo metadata and unit graph it was resolved
        // from, whose harness lies in the attempt's own directory, so a run
        // that resolves again names another; the API kept for the earlier
        // one is not its own, and its header would not match (#893).
        let context = match &materials {
            Ok(materials) => &materials.context,
            Err(memo) => memo.context(),
        };
        let semantic = serde_json::to_vec(&rawr_import_model::api::semantic::Context(context))
            .map_err(|error| crate::Error::Extraction {
                code: "semantic-api-context",
                reason: error.to_string().into_boxed_str(),
            })?;
        let mut request = Sha256::new();
        request.update(b"rawr.bindings.api/v3");
        request.update(evaluation.semantic.as_bytes());
        request.update(identity);
        request.update(Sha256::digest(&semantic));
        let request: [u8; 32] = request.finalize().into();
        let owned_limits = *limits;
        let rebuild = Rebuild::of(&evaluation);
        crate::extract::retain_shared(
            &evaluation.cached.context,
            &request,
            std::sync::Arc::clone(&evaluation.cached.attestation),
            proof,
            &evaluation.request.policy,
            limits,
            move |stored| {
                // This may run inside the store's batch, under the
                // project's ownership lease, so it reads only files: a
                // remembered resolution's materials are on disk.
                let materials = match materials {
                    Ok(materials) => materials,
                    Err(memo) => (*memo).materials(&rawr).ok_or_else(stale)?,
                };
                crate::extract::materialize_shared(
                    stored,
                    materials.document,
                    materials.external,
                    &materials.context,
                    &rebuild.policy,
                    &owned_limits,
                    rebuild.reading.as_ref(),
                )
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_facts_use_the_canonical_wire_and_original_graph_account() {
        let product = Product {
            bundle: [1; 156],
            complete: [2; 32],
        };
        let facts = product.completed().unwrap();
        assert_eq!(facts.as_ref(), product.wire());
        let decoded = <Product as node::Value>::decode(&facts).unwrap();
        assert_eq!(decoded.completed().unwrap(), facts);
    }

    #[test]
    fn legacy_completion_schema_has_no_current_recipe_authority() {
        struct Legacy(Product);
        impl node::Value for Legacy {
            const KIND: node::Kind = node::Kind::Resolution;
            const SCHEMA: u32 = 6;

            fn encode(&self) -> Result<Box<[u8]>, node::Error> {
                <Product as node::Value>::encode(&self.0)
            }

            fn decode(bytes: &[u8]) -> Result<Self, node::Error> {
                <Product as node::Value>::decode(bytes).map(Self)
            }
        }

        let old = node::Discoverable::<Legacy>::capture([1; 32], &[2; 32], &[]).unwrap();
        let current = node::Discoverable::<Product>::capture([1; 32], &[2; 32], &[]).unwrap();
        assert_ne!(old.lookup(), current.lookup());
        assert_ne!(old.execution(), current.execution());
        let old = node::Direct::<Legacy>::capture([1; 32], &[2; 32], &[]).unwrap();
        let current = node::Direct::<Product>::capture([1; 32], &[2; 32], &[]).unwrap();
        let legacy = node::codec::Envelope::direct(&old, node::Digest::from_bytes([3; 32]), BYTES)
            .unwrap()
            .encode()
            .unwrap();
        let historical = node::codec::Envelope::decode(&legacy).unwrap();
        assert!(historical.matches(&old));
        assert!(!historical.matches(&current));
        assert_eq!(historical.encode().unwrap(), legacy);
    }

    #[test]
    fn replay_allocation_failures_stay_typed_and_latch_original_input_account() {
        fn allocation() -> crate::Error {
            crate::Error::Allocation {
                operation: "fixture retained replay storage",
                source: Vec::<u8>::new().try_reserve(usize::MAX).unwrap_err(),
            }
        }
        let failures: [fn() -> stored::Error; 3] = [
            || stored::Error::Observation(stored::observe::Error::Allocation),
            || stored::Error::Input(allocation()),
            || {
                stored::Error::Input(crate::Error::Node {
                    operation: "fixture nested replay",
                    source: Box::new(node::Error::Importer(Box::new(allocation()))),
                })
            },
        ];
        let limits = Limits::standard();
        for failure in failures {
            let graph = node::GraphBudget::new();
            let mut account = input::Allocation::for_replay(&limits);
            let mut budget = stored::Budget::borrow(&limits, &mut account, &graph);
            let original = budget.failure(failure());
            assert!(matches!(budget.check(), Err(stored::Error::Refused)));
            let mapped = error(original);
            assert!(refusal(&mapped));
            match mapped {
                node::Error::Allocation => {}
                node::Error::Importer(inner) => assert!(matches!(
                    inner.as_ref(),
                    crate::Error::Allocation {
                        operation: "fixture retained replay storage",
                        ..
                    }
                )),
                other => panic!("allocation lost its typed identity: {other:?}"),
            }
        }
    }

    #[test]
    fn replay_observation_io_keeps_source_while_stale_evidence_remains_a_miss() {
        for kind in [
            std::io::ErrorKind::PermissionDenied,
            std::io::ErrorKind::NotFound,
        ] {
            let mapped = error(stored::Error::Observation(stored::observe::Error::Io {
                operation: "fixture current observation",
                source: std::io::Error::from(kind),
            }));
            assert!(matches!(mapped, node::Error::ObservationIo {
                operation: "fixture current observation",
                source,
            } if source.kind() == kind));
        }
        let limits = Limits::standard();
        for stale in [
            stored::Error::Encoding("fixture stale encoding"),
            stored::Error::Observation(stored::observe::Error::Policy("fixture stale shape")),
            stored::Error::Observation(stored::observe::Error::Drift("fixture source changed")),
        ] {
            let graph = node::GraphBudget::new();
            let mut account = input::Allocation::for_replay(&limits);
            let mut budget = stored::Budget::borrow(&limits, &mut account, &graph);
            let mapped = error(budget.failure(stale));
            assert!(budget.check().is_ok());
            assert!(matches!(mapped, node::Error::Transform(_)));
            assert!(!refusal(&mapped));
        }
    }

    #[test]
    fn wrapped_control_graph_refusal_remains_terminal() {
        // The control read fails only for its own reason.
        let error = read(Path::new("/nonexistent-rawr-owner-control")).unwrap_err();
        assert!(
            !refusal(&error),
            "a missing control is not a refusal: {error:?}"
        );
        // A real control reads whole: no size refuses it (#1231).
        let root = std::env::temp_dir().join(format!(
            "rawr-owner-control-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        std::fs::create_dir(&root).unwrap();
        let root = std::fs::canonicalize(&root).unwrap();
        let control = root.join("control");
        std::fs::write(&control, b"sixteen bytes!!!").unwrap();
        assert_eq!(read(&control).unwrap(), b"sixteen bytes!!!");
        std::fs::remove_dir_all(&root).unwrap();
        // Wrapped genuine failures remain terminal regardless of the graph's
        // numeric state: a smaller graph charge still fits after each of them.
        let failures = [
            crate::Error::Node {
                operation: "fixture control",
                source: Box::new(node::Error::Allocation),
            },
            crate::Error::InputAccountRefused,
            crate::Error::Allocation {
                operation: "fixture control",
                source: Vec::<u8>::new().try_reserve(usize::MAX).unwrap_err(),
            },
        ];
        for wrapped in failures {
            let error = node::Error::Importer(Box::new(wrapped));
            assert!(refusal(&error), "{error:?}");
        }
        assert!(refusal(&node::Error::Allocation));
        assert!(!refusal(&node::Error::Codec("ordinary stale control")));
    }
}
