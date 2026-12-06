# Where code goes when rawr-import splits

Today's `rawr-import` (`importer/`) is one library of about 226k production
lines, 32 of whose modules form one cycle, and a driver binary built from
the same package. D1172 splits it into a stack, and D1173 adds the std
table's leaf. This map says which crate each importer module and each moved
symbol lands in, how each edge that points up a tier is cut, and in which
phase of `.agents/minimap/split-rawr-import.md`. Symbols are named by their
module path; line numbers drift. Paths are today's unless a row says
otherwise. `guides/CRATE_MAP.md` is the rawr split's map; this one follows
its form.

## Rules

- A crate names only the crates below it. Cargo enforces this once the
  crates exist.
- No importer crate names a rawr crate (D1171, D1172.2).
- An extraction that fails to compile on an edge this map doesn't list cuts
  that edge in its own commit, before the pure move.
- A module keeps its landed path inside its new crate (D1170.5), so a
  caller changes only the crate name: `rawr_import::surface::identity`
  becomes `rawr_import_vocabulary::surface::identity`.
- A module whose children land in several crates is declared in each of
  them, holding only the children that crate takes. The pipeline's `api`,
  for one, declares only `cached`, `fresh`, `memo`, `retained`, `schema`
  and `stored`. Until the crates exist, the shared parent is one file that
  declares every crate's children, as `api.rs` and `bridge.rs` do.
- An inherent impl stays with its type. A method that reads a higher crate
  becomes a free function or a method of a type in that higher crate.
- A trait is defined only for generic code. An inversion is a trait object,
  a function pointer or a generic parameter that the higher crate fills.
- No re-export at an old path (D1168.2, D1172.8). Each caller names the
  crate an item lives in.
- No `#[doc(hidden)]` item is used across crates (D1172.8, RUST_STYLE).
- "Keep Dependencies' Types Out of the Public API" does not apply between
  these crates (D1172.8).
- New modules follow `guides/RUST_STYLE.md`. Pure moves are their own
  commits.

## The crates

| Crate (dir) | Concern | Depends on (importer and rawr leaves) |
|---|---|---|
| `rawr-identity` (`identity/`) | the importer vocabulary the runtime stores (D1170.4) | none |
| `rawr-std-table` (`std-table/`) | the pinned toolchain's std table as data (D1173) | none |
| `rawr-import-vocabulary` (`importer/vocabulary/`) | what the lowering and the resolver read: the API model's data, representability, identities, instance and member shapes, expansion data, the lends policy, the limits | `rawr-identity`; dev: `rawr-std-table` |
| `rawr-import-model` (`importer/model/`) | what runners and rawr-package read: the API graph, classification, the contract, the demand and its facade plan, profiles, the runner protocol and carrier, snapshots | vocabulary, `rawr-identity`, `rawr-std-table` |
| `rawr-import` (`importer/`) | the pipeline: Cargo, inputs, extraction, the store, nodes, processes, the runner's build and runtime, and the host-side children of model modules | vocabulary, model, `rawr-identity`, `rawr-location`, `rawr-canonical`, `rawr-toml`, `rawr-toml-edit`, `rawr-directory`; dev: `rawr-std-table` |
| `rawr-import-generate` (`importer/generate/`) | the generator: a sealed request's runner source | vocabulary, model, pipeline, `rawr-identity`, `rawr-std-table`, `rawr-toml-edit` |
| `rawr-import-driver` (`importer/driver/`, binary only) | the rustc driver that reads crate metadata | no library; shares files by `#[path]` |

The graph is `rawr-identity` ← vocabulary ← model ← pipeline ← generator.
`rawr-std-table` sits under the model and the generator. The driver stands
alone.

### `rawr-identity`

Landed in the rawr split's Phase 9 (`8528ab29c`). It holds `Definition`,
`Selector`, `Field`, `Form`, `ownership::Receiver`, `object::{Pointer,
Auto}`, `signature::Scope`, `opaque::{declared, PREFIX}`, the data methods,
the selector framing `Framed` with its hex helper, and the `Allocation`
error. The importer split moves nothing into it. Every importer caller
already names `rawr_identity::`.

### `rawr-std-table`

Landed in the rawr split's Phase 9 (`dd461bbf7`). It holds `PATHS`,
`ITEMS`, `IMPLS` and `TOOLCHAIN`. The model reads `IMPLS`
(`classify::std_blanket_is_self`), the generator reads `PATHS`
(`generate::operator_traits`, after the toolchain's own `paths.tsv`), and
the vocabulary's and the pipeline's tests read `ITEMS`, `IMPLS` and
`TOOLCHAIN`. No importer file names rawr's `src/std_table/` any more.

### `rawr-import-vocabulary`

**Landed** in `1ecc81fe3` at `importer/vocabulary/` (Phase 11): `hex`,
`limits` with `limits::process`, `class`, `lends`, `universe`'s flags,
expand's data with `call`, `kept` and `request`, api's `model`,
`identity`, `ledger`, `units`, `keyed` and `usage`, classify's
`representability` and `std_binding`, and surface's `identity`,
`callable`, `instance`, `member`, `opaque`, `text`, `scalar`, `slice`,
`object` and `application`, by `git mv`; `vocabulary.rs` became its
`error` module. The pipeline keeps `expand::launch` and
`universe::delivery`. Its build script digests its own sources, and
`links = "rawr_import_vocabulary"` hands the digest to rawr-package's as
`DEP_RAWR_IMPORT_VOCABULARY_DIGEST` (Phase 13, D1172.6).

**Modules, whole.** `hex`, `limits`.

**Modules, split.**

- `api`, with `model`, `identity`, `ledger`, `units` and `keyed`.
  `ledger` and `units` read `keyed`, so it comes too. `keyed::Keyed::of`,
  which reads `extract::sidecar::read` under `rustc-driver`, goes up as a
  pipeline function (Phase 10). `api::identity`'s `retain` methods take
  api's `Retained`, so `Retained`, `RetainedCategory` and `Usage` move down
  from `api.rs` into a new leaf of the vocabulary's `api` named for the
  retained-usage count, keeping their type names (Phase 10).
- `classify`, with `representability` (all of its children) and
  `std_binding`.
- `surface`, with `identity` (with `Definition`'s digest constructors as
  free functions, done in `87de98201`), `callable`, `instance`, `member`,
  `opaque`, `text`, `scalar`, `slice`, `object` and `application`.
- `expand`, as data: `Item`, `Basis` (its fields and `artifact`,
  `identity`, `names`, `artifacts`, `kept`, `keep`, `keep_alone`),
  `directory`, `source_path`, `source_text`, `helpers`, `Kept`, `kept`,
  `keep_sources`, `source`, `kept_artifact` and their private helpers, with
  the children `call`, `kept` and `request`. `Basis::of`, `Basis::capture`,
  `expand::expand` with `run`, `drive` and `split`, and `call::expand` go
  up to the pipeline's `expand` as free functions (Phase 10).
  `request` is a driver shared file. `call::Spelled` holds
  `request::Hidden` and `keep_sources` reads `request::Expanded`, so
  `request` lands here.
- `universe`, without delivery: `set`, `enabled`, `debug`, `debugged`,
  `VARIABLE`, `DEBUGGER_VARIABLE` and their statics. Delivery (`DIRECTORY`,
  `RUNNER`, `deliver_into`, `delivers`, `deliver`, `replace`, `Error`)
  goes to the pipeline's `universe`, since `deliver` reads
  `runner::Manifest<Built, B>` (Phase 10).

**Symbols moved in.**

- `process::Limits`, the per-stream limits `limits::Limits` holds in a
  field, as `limits::process::Limits`, a child of `limits` that keeps the
  type's name (Phase 10). Its constructors (`capture`, `discovery`,
  `fixed`) and readers (`stdout`, `stderr`) become plain `pub`, since the
  pipeline's `process` calls them.
- The lends policy, as a new module `lends` (Phase 4): `slot_lends`,
  `closure_lends`, and the predicates they reach in `bridge/generate.rs`
  (`slot_lend`, `SlotLend`, `borrowed_scalar`, `is_duration`,
  `is_facade_value`, `carries_lifetime`, `is_value`, `is_copied`,
  `place::available`, and whatever those call). `slot_lends` and
  `closure_lends` are plain `pub`; `slot_lend` and `SlotLend` are plain
  `pub` too, since the generator renders by them.
- `CLASS_TRAITS`, as a new module `class` (Phase 4).
- Its own `Error` (Phase 10; see "Errors").

**Features.** None.

**Dependencies.** `rawr-identity`, `serde`, `serde_json`, `sha2`,
`thiserror`. Dev: `rawr-std-table` (`std_binding`'s tests read `ITEMS` and
`IMPLS`).

**Root file end state.** `importer/vocabulary/src/lib.rs` holds the crate
docs, `#![forbid(unsafe_code)]`, the declarations `pub mod api`, `pub mod
class`, `pub mod classify`, `mod error`, `pub mod expand`, `pub mod hex`,
`pub mod lends`, `pub mod limits`, `pub mod surface` and `pub mod
universe`, and `pub use error::Error;`. It builds for wasm32 with no
`cfg` on any module.

### `rawr-import-model`

**Landed** in `e1fb7eac6` at `importer/model/` (Phase 12): api's graph
with `account`, `context`, `decode`, `error`, `frame`, `layout`,
`opaque`, `reads`, `recorded`, `selected` and `semantic`, bridge's
`BuildRequestKey` and `Meaning`, classify's engine with
`instrumentation`, `items`, `layout`, `premise`, `resolved`, `sets`,
`slice` and `wanted`, `contract`, crate_demand's `demanded`,
`generator`, `parallel`, profile's proofs, `progress::hook`, `protocol`,
`record`, `uses`, `runner::manifest` with `coverage`, supervisor's keys,
`activation` and `snapshot`, surface's demand with `adapter`, `builder`,
`facade`, `headers`, `joined`, `kept`, `resolution` and `stand_in`, and
`test_fixture`, by `git mv`, with the host identity, `input::proof::Watch`
and `extract::PROTOCOL`. Its build script digests its own sources, and
`links = "rawr_import_model"` hands the digest to rawr-package's as
`DEP_RAWR_IMPORT_MODEL_DIGEST` (Phase 13, D1172.6). Phase 13 deleted
the items Phase 12 made plain `pub` that nothing called.

**Modules, whole.** `contract` (with `fingerprint`), `protocol` (with
`resident`), `record`, `uses`, `parallel`.

**Modules, split.**

- `api`, without what goes down to the vocabulary and up to the pipeline
  (D1181): `Graph`, which takes no phase parameter and promises only what
  its own transformations establish, with its readers, `seal`,
  `seal_with_raw`, `replay`, `take_stored` and the classification methods;
  `Raw`, made only by `Raw::encode`; `Ledgers`; `Fingerprint`; `Context`,
  with `Context::new` from `context::Parts`; `Artifact`; `Invocation`;
  `StoredGraph` with its codec (`encode`, `into_encoded`, an exact-form
  `decode`, `canonical`, `selected`, `usage`); `Shared`; the stored
  layout's `header`, `MAGIC` and `HEADER_BYTES`; `CANONICALIZER_VERSION`;
  `RetainedEvidence`; `Account`, the accounting core (the refusal latch,
  checked arithmetic, reservation and usage) its transformations charge;
  and `Error` and `Malformed`. Its children are `account`, `context`,
  `decode`, `error`, `frame`, `layout`, `opaque` (`identities`, the opaque
  types a graph's functions give, moved from `surface::opaque` in Phase
  10), `reads`, `recorded`, `selected` (the encoding half: `Places`) and
  `semantic` (`Home`, `Sections`). Up to
  the pipeline go `schema` (`SCHEMA`, which reads `node::reader_schema` and
  `extract::protocol::SCHEMA`), `stored` (the stored form's decoding: the
  selected ledger's reader, the restore order and the bounding scan, which
  the pipeline hands `Graph::replay` as a closure), `fresh` (`Fresh`, the
  bundle that publishes a graph as current), `cached`, `memo` and
  `retained`. The sidecar builders and `Context`'s resolution reader
  become the pipeline's extraction functions and `extract::context`
  (Phase 8). `Captured`, `Extracted`, `Phase`, `publish`, `raw_pair` and
  `from_stored` go (D1181.4–6); `FreshEvidence` and `Phase::Evidence` went
  with the evidence cut (Phase 7).
- `classify`, the engine: the root (`Policy`, `Outcome`,
  `ImplementationOutcome`, `ClassifiedParts`, `Error`,
  `CLASSIFIER_VERSION`, `std_blanket_is_self`, the classification methods
  on `api::Graph`, and the evidence lane's `EvidenceCapability`,
  `ClassificationEvidence` and `EvidenceError`), with `items`, `layout`,
  `premise`, `resolved`, `sets`, `slice` and `wanted`, re-exporting
  `Items`, the opaque `Anew` and `Wanted`. `wanted` stays in the model: it
  writes `Items`' fields and reads no pipeline item (D1181.9). `cached`,
  `kept`, `records` and `flags` go up, with the root's `pub use
  kept::Kept`, `pub use records::Sources` and `pub(crate) use flags::Flags`
  (Phase 8).
- `surface`, the demand: the root (`Sealed`, `Phase`, `Runner`,
  `Snapshot`, `SnapshotBuilder`, `Named`, `Fingerprint`, `Entry`,
  `Origin`, `Demand`, `Request`, `Compiler`, `Accepted`, `Error`), with
  `adapter`, `builder`, `facade` (with `bodies`, `contribution`, `headers`,
  `image` and its children, `reexport`, `sites`), `headers`, `joined`,
  `kept`, `resolution` and `stand_in`. `resolution` holds `Resolution`,
  the record a warm launch replays a demand against, minted only by
  `Demand::<Sealed, B>::resolution`; `Demand::replay_resolved` and
  `profile::contract::Parts::decode_resolved` take it (D1181.7, D1181.8).
  `runner` and `facade::cached` go up (Phase 8).
- `profile`, the proofs: the root, with `activation`, `contract`,
  `demand`, `error`, `identity`, `message`, `runtime` and `trusted`.
  `cached` and `demand::cached` go up (Phase 8).
- `supervisor`, the keys and snapshots: the root (`Revision`, `Epoch`,
  `GenerationKey`, `Owner`, `Error`; see "Choices for the root" on
  `Owner`), `activation`, and `snapshot` (`Bytes`, `Capture`, `Error`).
  `bootstrap`, `slot`, `snapshot::attempt` and `snapshot::freshness` go up
  (Phase 8).
- `runner`, declaring only `manifest` (with `coverage`). The root's
  `Manifest<P, B>` typestate, `Generated`, `Built` and `fixture` stay in
  the pipeline with the runner's build.
- `bridge`, declaring only the keys: `BuildRequestKey` and `Meaning`,
  which `runner::manifest`, `supervisor`, `surface` and `surface::kept`
  read. Each has `new` from its digest, which proves nothing, and
  `as_bytes`; the pipeline's `GenerationRequestKey` computes both.
- `generator`, holding `Version`, the generator version a request's keys
  and a runner's carrier hold (Phase 4, D1179).
- `crate_demand`, the demand's value and algebra (D1182.3): the root
  re-exports `demanded` (`Level`, `Demanded`, `join`, `covers`,
  `drop_qualifiers`, `parse`, `line`), which builds for wasm32. The
  demand file's child `remembered` goes up with the pipeline.

**Symbols moved in (Phase 8 unless marked).**

- `extract::PROTOCOL` as the constant itself, in a module `extract`. The
  pipeline's `extract::protocol::SCHEMA` reads it, so the driver
  protocol's four homes stay four, with this one in place of
  `importer/src/extract/protocol.rs`. Until the model's crate exists the
  number is in `importer/src/extract.rs`, the parent both crates declare
  (Phase 8); Phase 12 moves it to the model's `extract.rs` and edits
  AGENTS.md's list. `extract::Allocation` stays in the pipeline (D1181.3):
  the model holds `api::Account`, which it wraps.
- `input::proof::Watch`, as `input::proof::Watch`.
- The host identity, as `host`: `Embedded` (with `new` and `install`), its
  static, `carried_digest`, `driver_files`, `digest`, `identify` and its
  static. rawr-package reads `digest` and `identify`.
- The evidence lane's instrumentation, `process::{EvidenceStage,
  EvidenceSession, EvidenceInlineStage, EvidenceStages}`, which `classify`
  and `contract` take, as a module of `classify`.
- The reporting hooks the model and rawr-package call, as `progress`:
  `classified`, `generated`, `headed`, `sited`, `joined`,
  `generic_members`, `phase`, `grew_from_source` and `checked_steps`. They
  write into the pipeline's process-wide progress state, so the cut is an
  inversion: the model's `progress` holds a sink the pipeline's `progress`
  installs at startup, as `host::Embedded` is installed.
- `metrics`, if the root keeps D1172.1's placement (see "Choices for the
  root").
- No root `Error`: the model's errors are its modules' own, with
  `api::Error` for the API graph (see "Errors").
- `test_fixture`'s model half under `test-fixtures` (see "Tests").

**Features.** `test-fixtures` (the carrier fixtures, the facade-plan and
graph fixtures, and the profile, supervisor and activation fixtures). See
"Choices for the root" on the `rustc-driver`-gated code left in its
modules.

**Dependencies.** Vocabulary, `rawr-identity`, `rawr-std-table`, `semver`,
`serde`, `serde_json`, `sha2`, `thiserror`. No host dependency: `fd-lock`,
`libc`, `rustix` and `rawr-directory` stay in the pipeline.

**Root file end state.** `importer/model/src/lib.rs` holds the crate docs,
`#![forbid(unsafe_code)]`, the declarations `pub mod api`, `pub mod
bridge`, `pub mod classify`, `pub mod contract`, `pub mod crate_demand`,
`pub mod extract`, `pub mod generator`, `pub mod host`, `pub mod input`, `pub mod parallel`, `pub mod
profile`, `pub mod progress`, `pub mod protocol`, `pub mod record`, `pub
mod runner`, `pub mod supervisor`, `pub mod surface`, `pub mod uses`, and
`#[cfg(any(test, feature = "test-fixtures"))] pub mod test_fixture`, then
`pub use contract::{Classified, Contract};` and `pub use
surface::{Demand, Sealed};`. These are the crate's own items, not
re-exports of another crate's. It has no root `Error` or `Result`
(D1181.1). It builds for
wasm32; its `cfg(not(target_arch = "wasm32"))` gates stay where they gate
host-only code.

### `rawr-import`

The pipeline keeps the package name, the directory `importer/` and the lib
name `rawr_import`.

**Modules, whole.** `applicability`, `bindings`, `blocking`, `cache`,
`cargo`, `checked`, `composition`, `context`, `deps`, `file_digest`,
`node`, `prebuilt`, `store`, `xid`, `location` (the `&Environment`
adapters and `copy`'s failure rendering; the home, the `_here` helpers
and `copy::program` went to `rawr-location`, D1177.1), and `input`
(including the test-only `membership`) without `proof::Watch`.

**Modules, split.**

- `crate_demand`, declaring only `remembered`, the demand file's `load`,
  `load_in`, `load_file`, `store`, `store_in` and `store_file`
  (D1182.3).
- `extract`, without `PROTOCOL`. It keeps `Allocation`, which wraps the
  model's `api::Account` with extraction's limits, document counts,
  evidence counters and policy and lends it to a model transformation
  (`Allocation::lend`, D1181.3); `context`, which reads Cargo's metadata,
  unit graph, selections, toolchain proof and universe into
  `api::context::Parts` (D1181.4); and `engine`, `sidecar` and
  `protocol::attempt`, which the driver shares.
- `process`, without `Limits` and the evidence instrumentation.
- `progress`, without the hooks; it installs the model's sink.
- `host`, without the identity.
- `error`: the pipeline's `Error` and `Bug` (see "Errors").
- `universe`: delivery (see the vocabulary).
- `expand`: the launchers (see the vocabulary).
- The host-side children of model modules, at their landed paths:
  `api::{cached, fresh, memo, retained, schema, stored}`,
  `classify::{cached, kept, records, flags}`,
  `surface::{runner, facade::cached}`, `profile::{cached,
  demand::cached}`, `supervisor::{bootstrap, slot, snapshot::attempt,
  snapshot::freshness}`.
- `bridge`, as children of the parent the model declares (D1180):
  - `key`: `GenerationRequestKey` (its fields hold `input::proof::Proof`
    and `bridge::profile::Profile`), minted from a sealed `Demand` by
    `GenerationRequestKey::{new, evaluated, retained}`, which consume it
    (`transformation-method`; the model's `impl Demand` goes, Phase 8),
    with `promote_profile`, its readers (`build_request_key`, `generator`,
    `api`, `meaning`, `watch`, `kept`, `keeping`, `change_from`,
    `retire_superseded_rounds`), `rendering_key`, `REQUEST_SCHEMA`, and,
    moved down from the generator, `semantic_digest` and
    `facade_item_path`, which the keys and `change_from` read (Phase 4).
    The request fixtures (`fixture_runner_harness`, `fixture_generation`,
    `fixture_lifecycle_generation`, `fixture_generation_from_demand`) stay
    here under `test-fixtures`, since they mint the key.
  - `generation`: `GenerationRequestKey::generate(self, Generator<B>)`,
    the one maker of a generated manifest, with its uncached, cached and
    historical branches, the table check, the harness read and the
    assembly, moved down from the generator (D1180.2, D1180.3).
  - `generator`: `Generator<B>` (the version and the `entries` and
    `render` functions, proving nothing), `Rendering` and `Rendered`
    (D1180.1), and the fixture renderer `fixture_generator(version)` under
    `test-fixtures` that the pipeline's tests generate with (D1180.5).
  - `profile`, and `request` (its `Error`, `drift`, `trial`, `misread`,
    `unwritable`).
- `runner`: the root (`Manifest<P, B>`, `Generated`, `Built`, `fixture`,
  `share_build_directory`) with `artifact`, `build`, `floors`, `mirror`,
  `overlay`, `patches`, `piece` and `runtime`, and a new child
  `runner::workspace` holding the generated workspace's conventions moved
  down from the generator (Phase 4; see "The generator's edges").
  `runner::overlay::product` holds the overlay node's product, codec and
  evaluation, moved down from the generator beside `SCHEMA` (D1180.3).
- `test_fixture`'s pipeline half (see "Tests").

**Symbols it gains.** The proof bundle of D1172.3, constructed only by node
evaluation, which owns a model value with its `node::Chain` and
`input::proof::Proof` and lends `&T` (Phase 7). The pipeline functions
that replace inherent impls on model types (Phase 8; see "The model's
edges"). `api::Fresh`, the bundle that publishes a graph as current
(D1181.6), and `store::api_home`, which hands the model's sealing and
replay rawr's home as `&api::Home` (D1181.2). The `rustc-driver`-gated
readers that leave model modules (Phase 8).

**Features.** `rustc-driver`, `unicode-hosts`, `unicode-names`,
`test-fixtures`, as today.

**Dependencies.** Vocabulary, model, `rawr-identity`, `rawr-location`,
`rawr-canonical`, `rawr-toml`, `rawr-toml-edit`, and today's external
dependencies (`anstream`, `memchr`, `semver`, `serde`, `serde_json`,
`sha2`, `thiserror`, `utf8_iter`, and the optional `icu_*`,
`idna_adapter`, `unicode-ident`, `rmp-serde`, `serde_stacker`), with
`fd-lock`, `libc`, `rawr-directory` and `rustix`. Dev: `rawr-std-table`,
the model with `test-fixtures`, and today's dev-dependencies.

**Root file end state.** `importer/src/lib.rs` holds the crate docs,
`#![forbid(unsafe_code)]`, the module declarations above, `pub use
error::{Bug, Error};` and `pub type Result<T>`. It re-exports nothing from
the vocabulary or the model. It never builds for wasm32, so its
`cfg(not(target_arch = "wasm32"))` gates go.

### `rawr-import-generate`

**Modules.** Landed in `6c9067595`: `lib.rs`, today's `bridge/generate.rs`,
with the modules `around`, `family`, `frame`, `lends`, `locked`,
`member`, `object`, `opaques`, `place`, `program` and `source_map`, which
only it reads. `top_level.rs` and `live_protocol_fixture.rs` are template
files it includes as bytes, not modules. `cached` (the overlay node) and
`runner`, `materialize`, `assemble` and `expected_*` moved down to the
pipeline first (D1180.3), and `item` and `member`'s workspace conventions
to `runner::workspace` (Phase 4). `lends` renders lending calls; the lends
policy it reads moved down to the vocabulary's `lends`.

**Symbols it gains.** `VERSION`, the generator's `generator::Version`,
which holds its number and the digest of the crate's sources that its
build script takes (Phase 13), so an edit that misses a bump still gets
other keys; only it and import-cli name it: import-cli passes it to
`GenerationRequestKey::retained`, and `generate` panics on a request keyed
for another (Phase 4, D1179). `generator()`, the `pub const fn` that
returns its `bridge::Generator<B>`, which import-cli hands to
`GenerationRequestKey::generate` (D1180.1). Generation itself stays the
pipeline's transformation, and the request fixtures stay in the
pipeline's `bridge` (D1180.2, D1180.5); the generator's integration tests
call them.

**Features.** `test-fixtures`.

**Dependencies.** Vocabulary, model, pipeline, `rawr-identity`,
`rawr-std-table`, `rawr-toml-edit`, `serde`, `serde_json`, `sha2`.

**Root file end state.** `importer/generate/src/lib.rs` is today's
`bridge/generate.rs` with its children as the crate's modules, plus
`VERSION` and `generator()`.
It is a parent that holds logic, as `generate.rs` is today; Phase 6 splits
it only if Phase 2's trigger fires. It does not join `HOST_PACKAGES`.

### `rawr-import-driver`

**Files.** `importer/driver/src/main.rs` is today's `importer/src/driver.rs`
(the crate attributes, the `extern crate rustc_*` lines, the `#[path]`
modules and `main`). `importer/driver/src/` holds today's
`importer/src/driver/` (`compat`, `compiler` and its children, `wrapper`
and its children). A driver edit then touches nothing under
`importer/src`, so neither the importer's source digest nor rawr's sees
it.

**Build script.** `importer/driver/build.rs` takes from `importer/build.rs`
the compiler window's cfgs (`compiler_cfgs`, through `window.rs` by
`#[path]`), `RAWR_RUSTC_WINDOW`, `RAWR_RUSTC_COMMIT`, the sysroot's
`rustc-link-search` and `rustc-link-arg-bin=rawr-import-driver` rpaths,
and the `toolchain-host` file (Phase 3). `importer/build.rs` keeps the
`toolchain-host` file the library reads and nothing of the driver.

**Features.** `rustc-driver`, off by default and required by the binary:
the package needs `rustc-dev`, so a plain workspace build leaves it out,
and each build command asks for it. The carried manifest turns it on by
default, since the carried package is built with no flags.

**Dependencies.** `libc`, `rmp-serde`, `serde`, `serde_json` with
`raw_value` and `unbounded_depth`, `serde_stacker` and `sha2`, which
`cargo::toolchain::driver::MANIFEST` asks for too (its test checks it).
None names a rawr crate: the bindings home, which reads
`rawr_location::env::guard`, is `extract::home`, outside the files the
driver carries.

## Every importer module

| Module | Crate | Phase |
|---|---|---|
| `api` | vocabulary: `model`, `identity`, `ledger`, `units`, `keyed`, the retained-usage types; model: the root's graph, `Raw`, `Ledgers`, context, stored graph and codec, `account`, `context`, `decode`, `error`, `frame`, `layout`, `opaque`, `reads`, `recorded`, `selected`'s encoding half, `semantic`; pipeline: `cached`, `fresh`, `memo`, `retained`, `schema`, `stored` and the sidecar builders | 7, 8, 10 |
| `applicability` | pipeline | — |
| `bindings` | pipeline | — |
| `blocking` | pipeline | — |
| `bridge` | model: `BuildRequestKey`, `Meaning`; pipeline: `key` (`GenerationRequestKey` and the key functions), `generation`, `generator`, `profile`, `request`; generator: `generate` (with `VERSION`), `source_map`; vocabulary: the lends policy and `CLASS_TRAITS` | 4, 5, 8 |
| `cache` | pipeline | — |
| `cargo` | pipeline | — |
| `checked` | pipeline | — |
| `classify` | vocabulary: `representability`, `std_binding`; model: the engine and `instrumentation`, `items`, `layout`, `premise`, `resolved`, `sets`, `slice`, `wanted`; pipeline: `cached`, `kept`, `records`, `flags` | 8, 10 |
| `composition` | pipeline | — |
| `context` | pipeline | — |
| `contract` | model | 7 |
| `crate_demand` | model: the value and algebra (`demanded`); pipeline: the demand file (`remembered`) | 9 |
| `deps` | pipeline | — |
| `driver` (the binary) | `rawr-import-driver` | 3 |
| `error` | pipeline: its `Error` and `Bug`; the model has no root error (`api::Error`) | 7, 8 |
| `expand` | vocabulary: the data, `call`, `kept`, `request`; pipeline: the launchers | 10 |
| `extract` | model: `PROTOCOL`; pipeline: the rest, `Allocation` and `context` among it | 8 |
| `file_digest` | pipeline | — |
| `generator` | model: `Version`, with the generator's source digest | 4, 13 |
| `hex` | vocabulary (`importer/vocabulary/`) | 11 |
| `host` | model: the identity; pipeline: the rest | 8 |
| `input` | model: `proof::Watch`; pipeline: the rest | 8 |
| `limits` | vocabulary, with `process::Limits` | 10 |
| `location` | pipeline; the home, the `_here` helpers and `copy::program` went to `rawr-location` (D1177.1) | 9 |
| `metrics` | model per D1172.1, or pipeline (see "Choices for the root") | 8 |
| `node` | pipeline | — |
| `node_parts` | goes | 7 |
| `parallel` | model (`importer/model/`), `pub mod parallel` | 8, 12 |
| `prebuilt` | pipeline | — |
| `process` | vocabulary: `Limits`; model: the evidence instrumentation; pipeline: the rest | 8, 10 |
| `profile` | model: the proofs; pipeline: `cached`, `demand::cached` | 7, 8 |
| `progress` | model: the hooks; pipeline: the rest | 8 |
| `protocol` | model | — |
| `record` | model | 12 |
| `runner` | model: `manifest`; pipeline: the rest, with `workspace` | 4 |
| `store` | pipeline | — |
| `supervisor` | model: the keys, `activation`, `snapshot`; pipeline: `bootstrap`, `slot`, `snapshot::{attempt, freshness}` | 8 |
| `surface` | vocabulary: `identity`, `callable`, `instance`, `member`, `opaque`, `text`, `scalar`, `slice`, `object`, `application`; model: the root and `adapter`, `builder`, `facade`, `headers`, `joined`, `kept`, `stand_in`; pipeline: `runner`, `facade::cached` | 7, 8, 10 |
| `test_fixture` | model and pipeline (see "Tests") | 8 |
| `universe` | vocabulary: the flags; pipeline: delivery | 10 |
| `uses` | model | 12 |
| `xid` | pipeline | — |

## Who links what

| Consumer | Importer crates | Features |
|---|---|---|
| `rawr-runtime` | `rawr-identity`, `rawr-std-table` | none |
| `rawr-resolve` | vocabulary, optional under `rust-import` | none |
| `rawr-lower` | vocabulary, optional under `rust-import` | none |
| `rawr-package` | vocabulary and model, optional under `rust-import`; dev: model with `test-fixtures` | none |
| `rawr` | vocabulary and model through its crates | none |
| A native runner | `rawr-identity`, `rawr-std-table`, vocabulary, model, through rawr's `rust-import` | none |
| The browser universe (wasm32) | the same, built for wasm32 | none |
| `rawr-import-cli` | pipeline, generator, model, vocabulary, and rawr's crates | pipeline `rustc-driver`; tests: `test-fixtures` |
| The generator | vocabulary, model, pipeline | none |
| `watch` | dev: model (`input::proof::Watch`) | none |
| `benches/locks` | model (`runner::manifest::carrier_fixture`) | `test-fixtures` |
| rawr's `tests/` | dev: pipeline with `rustc-driver` (`symbolic_contract`, `main`'s gated tests), model with `test-fixtures` | — |

rawr's `rust-import` turns on the vocabulary and the model (D1171 read per
importer crate). Generated runner manifests keep `debugging`,
`rust-import` and `std` on rawr (`cargo::config`), so they don't change.
rawr's `rust-import-driver` and `rust-import-driver-tests` name
`rawr_import/rustc-driver` today and gate only tests; `rust-import-driver`
gates none since `tests/it/rust_import.rs` and polyglot's import test
moved to import-cli's tests (D1182.5). Once rawr links no
pipeline, the tests they gate take the pipeline as a dev-dependency, and
the two features go or name that dev-dependency, as Cargo allows
(Phase 12).

## Edges

Each row is an edge from a module of one crate to a symbol of a crate
above it, or a coupling that rebuilds across a line. The tables come from
reading the code. "Cut" is one of: move down, move up, inversion, method to
a free function, data at startup.

### The driver's edges

| From | To | Cut | Phase |
|---|---|---|---|
| `importer/build.rs` (`driver_sources`) | every driver file, digested into `OUT_DIR/driver_source.rs` | the digest is computed at startup, from `host::Embedded`'s driver files or from the checkout; the library's build script reads no driver file | 3 |
| `cargo::toolchain::driver` (`include!` of `driver_source.rs`: `DIGEST`, `CHECKOUT`, `NAMES`) | the build script's output | `NAMES` comes from `driver_files::SOURCES`; `DIGEST` from the startup digest; `CHECKOUT` from the library's own manifest directory | 3 |
| `cargo::toolchain::driver_files::SOURCES` | misses `src/uses.rs`, which the driver includes | add it | 3 |
| `process` (the test helper that builds a driver) | `-p rawr-import --features rustc-driver --bin rawr-import-driver` | `-p rawr-import-driver` | 3 |
| `importer/build.rs` (`compiler_cfgs`, the rpaths) | the driver's build needs | to the driver package's `build.rs` | 3 |

### The generator's edges

| From | To | Cut | Phase |
|---|---|---|---|
| `process::runner` (the hot swap) | `GenerationRequestKey::generate` | move up: import-cli generates and hands the hot swap the manifest, or a closure that makes it | 4 |
| `runner::{build, build::cached, build::ahead, piece, mirror, runtime}`, `cargo` (`resident_optimized`), `deps::{project, named}`, `store::eviction` | `generate::member::{DIRECTORY, executable, is_runner_package, rebase, resident_optimized, fill_lock, exclusions}`, `generate::{sync_sources, item, TABLES_PATH, TABLE_DIGESTS_PATH, DIGESTS_EXTENSION, PROGRAM_DIRECTORY, is_member_manifest, is_build_script, is_crate_root}`, `generate::cached::SCHEMA` | move down into the pipeline's `runner::workspace` (`member` as its child); `generate::item` reads a generated source's items, which `runner::piece` reads, so it moves down too | 4 |
| `runner::manifest` (the carrier's check), `bridge` (`build_key`, `rendering_key`, `keys`), `generate::cached`, the runner's and the overlay's store schemas | `GENERATOR_VERSION` through `bridge::generator_version` | a value in the request key (D1179): the model's `generator::Version`, which the request's constructors (`GenerationRequestKey::{new, evaluated, retained}`) take; the keys, the overlay's authority and the manifest read the key's; the carrier writes its five words and its readers compare the model's four; the store schemas fold no generator word | 4 |
| `bridge` (`keys`, `change_from`) | `generate::{semantic_digest, facade_item_path}` | move down into the pipeline's `bridge` | 4 |
| `bridge` (`GenerationRequestKey::generate`) | `generate::{materialize, cached::materialize, cached::materialize_historical}` | move down: `materialize`, `assemble` and the overlay node go to the pipeline's `bridge::generation` and `runner::overlay::product`, and the generator is handed in as `bridge::Generator<B>` (D1180) | 4, 5 |
| rawr-lower (`collect`, `surface`), `surface::joined` | `bridge::{slot_lends, closure_lends, CLASS_TRAITS}`, `#[doc(hidden)]` re-exports of `generate`'s | move down to the vocabulary's `lends` and `class` as plain `pub`, with the predicates they reach | 4 |
| `bridge`'s fixtures | `generate` | the pipeline's tests generate with `bridge::fixture_generator`; the request fixtures stay in the pipeline under `test-fixtures` (D1180.5) | 4, 5 |
| tests that generate code: `importer/tests/it`'s `runner_dag`, `p3`, `p5`, `generate`; `cargo::resolution`'s, `composition`'s and `runner::build::cached::hot`'s tests; rawr's `package/import/resident/tests.rs` | the generator's fixtures | move to the generator's tests or import-cli's, since the pipeline can't take the generator as a dev-dependency | 5 |

### The model's edges

| From | To | Cut | Phase |
|---|---|---|---|
| `api::FreshEvidence` (`Graph<Extracted>`'s evidence) | `input::proof::Proof`, `node_parts::Chain` | the pipeline's proof bundle owns the graph and lends `&Graph` | 7 |
| `contract::Contract` | `node_parts::Chain`, `input::proof::Proof` (`into_native_proof`) | the same bundle | 7 |
| `profile::{Proof, contract::Contract, demand::Demand}`, `bridge::profile::Profile` | `node_parts::Chain` | the same bundle | 7 |
| `surface` (`contract_chain: Option<runner::Binding>`) | `surface::runner::Binding`, which captures a chain | the binding goes with the bundle | 7 |
| `node_parts` | `node::{Chain, Error}` | goes | 7 |
| `error::Error::Node`, `classify::Error::Node`, `profile::Error::Node` | `node_parts::Error` | the model's errors lose their node variants; the pipeline's wrap them | 7 |
| `api` (`SCHEMA`) | `node::reader_schema`, `extract::protocol::SCHEMA` | move up | 8 |
| `api` (`Graph<Captured>`'s builders, `Context`'s constructor, `selected_preflight`) | `cargo::{Limits, Selection, toolchain::Proof, universe::Proof}`, `unit::{Metadata, BuildGraph}`, `extract::protocol::{Preflight, selected_preflight_accounted}` | move up as pipeline functions: `extract::context` reads the resolution into `api::context::Parts` for `Context::new` (D1181.4) | 8 |
| `api`, `api::frame` | `extract::Allocation` | the model's `api::Account`, which the pipeline's `Allocation` wraps and lends (D1181.3) | 8 |
| `api` (`Raw`, `Semantic`, `raw_pair`, `from_stored`) | `api::{selected, semantic}`'s decoding | `selected`'s encoding half and `semantic` stay; `Raw::encode` and `Graph::seal_with_raw` derive the encodings; the decoding moves up to `api::stored`, handed to `Graph::replay` (D1181.4, D1181.5) | 8 |
| `api` (`Context::fixture`) | `extract::protocol::SCHEMA` | `extract::PROTOCOL` moves down | 8 |
| `api::cached` | `StoredGraph`'s private fields | the model's codec: `encode`, `into_encoded`, `decode`, `usage` | 8 |
| `surface` (`Demand::replay_resolved`), `profile::contract` (`Parts::decode_resolved`) | parts the pipeline assembles under its node, `checked::Resolved` | the model's `surface::Resolution` record (D1181.7) | 8 |
| `api::Graph::{classify, classify_with_facade}` | `classify::cached::{classify, classify_facade}` | the cached entry becomes a pipeline function its callers call; the model's methods keep the uncached path | 8 |
| `profile` (`generate`, `classify`, `evaluate`) | `profile::{cached, demand::cached}` | the same | 8 |
| `surface::facade` (`encode`) | `surface::facade::cached` | the same | 8 |
| `surface` (`runner: Option<runner::Inputs>`), `surface::runner`'s `impl Demand<Sealed, B>` and `impl Request<B>` | the host-side runner inputs | split: the owned inputs the model reads (`compile_snapshot` and the facade plan's copy, with `Request::{compile_snapshot, facade_plan}`) move down as `surface::Inputs`, set by `Demand::own_runner`; the facade node they came from stays up in the pipeline holder `surface::runner::Selection`, minted by `Selection::{callbacks, trusted}`, whose `into_request` and `into_retained_request` check the profile's ancestry for `GenerationRequestKey::{new, evaluated, retained}` | 8 |
| `bridge`'s `impl Demand<Sealed, B>` (`request`, `request_evaluated`, `request_retained`), and the key's struct, readers and digests in `bridge.rs` | `GenerationRequestKey`, `composition::profile::Pair`, `input::proof`, `node`, `store`, `host` | the pipeline's `bridge::key`, with `GenerationRequestKey::{new, evaluated, retained}` consuming the demand | 8 |
| `classify::kept`'s `impl ClassifiedParts` | a model type | a pipeline function | 8 |
| `supervisor::snapshot::freshness`'s `impl Bytes` | a model type | pipeline functions | 8 |
| `supervisor::bootstrap`'s `impl Owner` | `runner::Manifest<Built, B>`, `process::{Owner, Candidate}`, `node::read_set::Prepared` | pipeline functions taking `&mut Owner`, or `Owner` moves up (see "Choices for the root") | 8 |
| `supervisor::snapshot` | `snapshot::{attempt, freshness}` (`pub(crate) use freshness::Freshness`) | move up | 8 |
| `classify`, `contract` | `process::{EvidenceStage, EvidenceSession, EvidenceInlineStage}` | move down | 8 |
| `classify`, `surface`, `surface::facade`, `surface::joined` | `progress::{classified, joined, generated, headed, sited, generic_members}` | inversion (the model's `progress` sink) | 8 |
| `classify` | `parallel::{try_map_with_on, workers}` | move down | 8 |
| `classify`, `contract`, `api` | `crate::Error` | `api::Error`, with no root error in the model (D1181.1) | 7, 8 |
| `runner::manifest`, `supervisor`, `surface`, `surface::kept` | `bridge::{BuildRequestKey, Meaning}` | none: they land in the model's `bridge` | — |
| `profile::{activation, runtime}`, `protocol::resident` | `supervisor::{GenerationKey, Revision}` | none: model | — |
| `surface::facade` (fixture) | `test_fixture::derive_exports` | `test_fixture` splits | 8 |
| `profile::demand` (fixture) | `test_fixture::graph` | the same | 8 |

### rawr's edges

The rawr split's crates read these importer paths. The phase rewrites its
paths against the split tree when it starts.

| From (rawr crate) | To | Cut | Phase |
|---|---|---|---|
| rawr-package (`package::rust`) | `cargo::{Request, config, unit::PIN_FILE, universe::Catalog}`, `crate_demand::{join, drop_qualifiers}`, `extract::Policy`, `location::rawr_directory`, `rawr_import::{Error, Result}` | D1182: rawr-package keeps the seed and the shadow writer and hands import-cli a `rust::Layout` (`Graph::rust_layout`), failing with `rust::Error`; the request half is import-cli's `request` (`runner`, `inventory`); `crate_demand`'s value is the model's; `PIN_FILE` is `rawr_location::canonical::PIN_FILE` | 9 |
| rawr-package (`package::import`'s `compile_imported_with_applications`, `Brand::replay`) | `surface::facade::cached::Cached` | take the plan's bytes | 9 |
| rawr-package (`manifest::script`), and rawr-resolve's `expand::call::Call::adopt_shared` | `store::home`, `host::cargo_home` | rawr-location's home; `Call::adopt_shared` takes it as a parameter rawr-package passes through rawr-resolve (D1177.1) | 9, 10 |
| rawr-package (`called`, `graph`, `import`, `instances`, `crate_source::wheel`, `resolve::package::kept`), rawr's `reload::source` | `location::{rawr_directory_here, outputs_here, checkouts_here, resolved, copy::program}` | rawr-location (D1177.1) | 9 |
| rawr-package (`instances`) | `host::{digest, identify}` | none after the model takes the identity | 8 |
| rawr-package (`import`) | `progress::{phase, grew_from_source, checked_steps}` | none after the hooks move down | 8 |
| rawr-package (`crate_source::wheel`) | `extract::PROTOCOL` | none after it moves down | 8 |
| rawr-package (`reload::source`) | `input::proof::Watch` | none after it moves down | 8 |
| rawr-package (`import/resident/tests`) | `bridge::fixture_generation_from_demand`, `supervisor::Owner` | the test moves to the generator's tests or import-cli's (Phase 5); `Owner` as the root decides | 5, 8 |
| rawr-package (`host::image`) | `surface::{facade, Error}`, `limits`, `test_fixture::runner_*_facade_plan` | none: model and vocabulary | — |
| rawr-package (`import`, `import::kept`), rawr's `tests/it/symbolic_contract` | `rawr_import::{Contract, Classified, Demand, Sealed}` | name the model's root items | 12 |
| rawr-resolve (`native`), rawr-lower (`imported`, `kept`, `demand`, `collect`, `host_call`) | `surface::Error` (25 uses in the lowering), mostly `Error::Allocation` | the vocabulary's `Error`, which the identity constructors and instance builders return | 10 |
| rawr-lower | `classify::representability`, `surface::{identity, instance, member, text, scalar, slice, object, opaque, application}`, `expand::{kept, call, directory}`, `universe::enabled` | none: vocabulary | — |
| rawr-lower (`host_signature`) | `representability::convert::Constant::checked` (`#[doc(hidden)]`) | plain `pub` in the vocabulary | 11 |
| rawr-resolve (`type_ref`, `error`, `model`) | `representability::object`, `surface::{opaque, application}`, `expand::call`, `universe::enabled` | none: vocabulary | — |
| rawr (`universe::runner`) | `universe::{set, enabled}` | none: vocabulary | — |
| rawr (`inspect`), rawr-package (`compile::captured`, `import::runner`) | `runner::manifest` | none: model | — |

### The vocabulary's edges

| From | To | Cut | Phase |
|---|---|---|---|
| `surface::identity` (constructors) | `classify::Error` (`Allocation`, `IndexOverflow`) | the vocabulary's `Error`; `classify::Error` converts from it | 10 |
| `classify::representability::convert`, `surface::{callable, instance, application}` | `surface::Error` (`Allocation`, `InstanceMismatch`, `Consumed`, `Limit`, `UnconstrainedGeneric`, `Encoding`) | the vocabulary's `Error`; `surface::Error` converts from it | 10 |
| `surface::opaque` (`identities`) | `api::Graph` | move up to the model's `api::opaque` | 10 |
| `surface::instance` (`FunctionItem::selected`, `instantiated`) | `surface::Accepted` | model functions: the model's `Accepted::into_function_item(position, Option<Arguments>)` seals the accepted selector into the vocabulary's `FunctionItem::new(position, Identity)`, which proves nothing | 10 |
| `api::identity` (`retain`) | `api::Retained` | move down | 10 |
| `api::keyed` (`Keyed::of`) | `extract::sidecar::read` | move up as a pipeline function | 10 |
| `limits` | `process::Limits` | move down | 10 |
| `expand` (`Basis::of`, `Basis::capture`, `expand`, `run`, `drive`), `expand::call` (`expand`) | `extract::plan::Expansion`, `cargo::{Request, Lane}`, `process::Native`, `crate::Error` | move up as pipeline functions | 10 |
| `expand::call` (`Call::shared_path`, `Call::adopt_shared`) | `store::home`, `host::cargo_home` | take rawr's home as `home: &Path`; rawr-resolve's `resolved_macro_use` and `Program::unresolved_crate_macros` pass rawr-package's through, and the pipeline's `expand::launch` computes its own (D1177.1) | 10 |
| `universe` (`deliver`) | `runner::{Manifest, Built}` | move up with delivery | 10 |
| `classify::representability::structure` | `crate::Renderer` | none: a doc comment | — |

### Digests

| From | To | Cut | Phase |
|---|---|---|---|
| root `build.rs` (`BUILD_SOURCES`) | `importer/src` | done: `package/build.rs`'s `BUILD_SOURCES` is `src` and codegen's; the vocabulary, the model and `rawr-std-table` digest their own sources (`links`), and rawr-package's build script folds their digests into `RAWR_BUILD_DIGEST`, the importer's under `rust-import`, which `import::BUILD` passes to `Disk::new` (D1171 condition 4, D1172.6, D1173.5). The pipeline and the generator are in no rawr build, so their edits keep it | 13 |
| `importer/embedded/build.rs` (`HOST_PACKAGES`) | `"importer"` | done: `"importer/vocabulary"` and `"importer/model"` replace it; the generator and the driver never join | 12 |
| `runner::runtime`'s key | the host digest | done: the model's `RUNTIME_VERSION` 10 and `runner::runtime`'s `DOMAIN` v7 | 13 |
| the generator's `VERSION` | its hand-bumped number | done: its build script digests `importer/generate/src`, and `generator::Version` holds the digest beside the number; the keys and the overlay's authority digest both, and the carrier writes the number (D1179) | 13 |

## The driver's shared files

| File today | Library module | Lands in | The driver's `#[path]` after |
|---|---|---|---|
| `importer/src/record.rs` | `record` | model | `importer/model/src/record.rs` (Phase 12) |
| `importer/src/uses.rs` | `uses` | model; it names `crate::record`, which the driver also has at its root | `importer/model/src/uses.rs` (Phase 12); `SOURCES` gains it at Phase 3 |
| `importer/src/expand/request.rs` | `expand::request` | vocabulary | `importer/vocabulary/src/expand/request.rs` (Phase 11) |
| `importer/src/extract/engine.rs` and `extract/engine/` | `extract::engine` | pipeline | unchanged |
| `importer/src/extract/sidecar.rs` | `extract::sidecar` | pipeline | unchanged |
| `importer/src/extract/protocol/attempt.rs` | `extract::protocol::attempt` | pipeline | unchanged |
| `importer/src/cargo/toolchain/host.rs` | `cargo::toolchain::host` | pipeline; `importer/build.rs` and the driver's `build.rs` include it | the driver's `build.rs` (Phase 3) |
| `importer/src/cargo/toolchain/window.rs` | `cargo::toolchain::window` | pipeline; the driver's `build.rs` includes it | the driver's `build.rs` (Phase 3) |
| `importer/src/cargo/toolchain/driver_files.rs` | `cargo::toolchain::driver_files` (under `rustc-driver`), which digests the driver's files when the library first needs it | pipeline; `importer/embedded/build.rs` includes it; the driver doesn't | unchanged |

Each phase that moves a shared file rewrites its entry in
`driver_files::SOURCES` (paths relative to `importer/`), in
`cargo::toolchain::driver::MANIFEST` and in what `rawr-host-sources`
carries, and checks that the driver builds from its carried files.

## Paths written as text

| Where | Text | After the split | Phase |
|---|---|---|---|
| `importer/build.rs` | `#[path = "src/cargo/toolchain/{host, window, driver_files}.rs"]`, their `rerun-if-changed`, the `src/driver.rs` test, `driver_source.rs`, `rustc-link-arg-bin=rawr-import-driver` | the driver's half goes to `importer/driver/build.rs`; `driver_files` and the `src/driver.rs` test leave | 3 |
| `cargo::toolchain::driver_files::SOURCES` | `build.rs`, `src/driver.rs`, `src/driver`, `src/expand/request.rs`, `src/record.rs`, `src/extract/engine.rs`, `src/extract/engine`, `src/extract/protocol/attempt.rs`, `src/extract/sidecar.rs`, `src/cargo/toolchain/{driver_files, host, window}.rs`, each under `importer/` | the driver package's files and `src/uses.rs` (Phase 3); `vocabulary/src/expand/request.rs` (Phase 11); `model/src/{record, uses}.rs` (Phase 12) | 3, 11, 12 |
| `cargo::toolchain::driver::MANIFEST` | `build = "importer/build.rs"`, `path = "importer/src/driver.rs"` | the driver package's own build script and `main.rs` | 3 |
| `cargo::toolchain::driver`'s test `the_driver_manifest_asks_what_the_importer_does` | `include_str!("../../../Cargo.toml")` | the driver package's manifest | 3 |
| `importer/src/driver.rs`, `driver/compiler.rs` | `#[path]` to `expand/request.rs`, `record.rs`, `uses.rs`, `extract/protocol/attempt.rs`, `../extract/engine.rs`, `../extract/sidecar.rs` | relative to `importer/driver/src/` (Phase 3), then to the vocabulary (Phase 11) and the model (Phase 12) | 3, 11, 12 |
| `importer/src/driver.rs` (`compile_error!`) | `importer/src/cargo/toolchain/window.rs` | unchanged path, new crate | 3 |
| `process` (the driver build for tests) | `-p rawr-import --features rustc-driver --bin rawr-import-driver` | `-p rawr-import-driver` | 3 |
| `scripts/install-local.sh`, `.github/workflows/{linux, binaries, nightly-window}.yml` | the same command | `-p rawr-import-driver`; the install's driver call stays separate, so `serde_json/unbounded_depth` doesn't unify into rawr-cli | 3 |
| AGENTS.md | the protocol constant's four homes: `importer/src/driver.rs`, `importer/src/driver/compiler.rs`, `importer/src/cargo/toolchain.rs`, `importer/src/extract/protocol.rs` | `importer/driver/src/main.rs`, `importer/driver/src/compiler.rs` (Phase 3); the model's `extract.rs` (Phase 12) | 3, 12 |
| `importer/embedded/build.rs` | `HOST_PACKAGES`'s `"importer"`; `#[path = "../src/cargo/toolchain/driver_files.rs"]` | `"importer/vocabulary"`, `"importer/model"`; the `#[path]` unchanged | 12 |
| root `build.rs` | `BUILD_SOURCES`'s `"importer/src"` | done: per-crate digests (see "Digests") | 13 |
| `deps::rawr_units` | a unit named `rawr_*`, other than `rawr_generated_runner*` and `rawr_resolution_harness`, is rawr's own | unchanged: `rawr_import_vocabulary` and `rawr_import_model` match it, and the generator and the driver never build in the shared runtime directory; the test `prune_removes_only_rawr_units_of_another_install` names `rawr_import` as a fixture only | — |
| `host::View::of` | none: it copies the feature names of rawr's manifest | unchanged; its test `a_hosts_cargo_view_names_rawr_s_features_and_none_of_its_dependencies` writes `rawr_import = { path = "importer", optional = true }` and `rust-import = ["dep:rawr_import"]`, which follow rawr's manifest | 12 |
| `input::proof` (the resolution harness's manifest) | `[dependencies.__rawr_internal] package = "rawr"` with `debugging`, `rust-import`, `std` | unchanged by this split; the rawr split owns it | — |
| `#[serde(with = "crate::hex")]` (84), `crate::hex::option` (8), `crate::api::units` (2) | the vocabulary's `hex` and `api::units` | `rawr_import_vocabulary::hex` and `::api::units` in model and pipeline files (`surface::facade` 24, `classify` 6, `surface` 5, `api` 5, `surface::kept` 4, `classify::items` 4, `composition::resolved` 4, `surface::headers` 3, and 2 or fewer in `surface::adapter`, `classify::sets`, `applicability::inventory`, `api::{selected, recorded, semantic}`, `surface::facade::{sites, contribution}`, `surface::builder`); `crate::hex` in vocabulary files | 11 |
| `bridge/generate.rs` (`operator_traits`) | the toolchain's `paths.tsv`, else `rawr_std_table::PATHS` | done (D1173) | — |
| `scripts/bump-version.sh`, `plan/plan.test.mjs` | the crate list | the driver (3), the generator (5), the vocabulary (11), the model (12) | 3, 5, 11, 12 |
| root `Cargo.toml`, `import-cli/Cargo.toml`, `watch/Cargo.toml`, `benches/locks/Cargo.toml` | `rawr-import` dependencies | each names the crates "Who links what" gives it | 3, 5, 11, 12 |

## Errors

- **`rawr-identity`**: `Allocation`, as landed.
- **The vocabulary**: one `Error`, in `error`, with the variants its code
  raises today through `surface::Error` and `classify::Error`
  (`Allocation`, `IndexOverflow`, `InstanceMismatch`, `Consumed`, `Limit`,
  `UnconstrainedGeneric`, `Encoding`), and `From<rawr_identity::Allocation>`.
  `surface::Error` and `classify::Error` convert from it. The lowering and
  the resolver name it where they name `surface::Error` today. `universe`'s
  delivery `Error` leaves with delivery.
- **The model**: no root `Error` or `Result` (D1181.1). `api::Error`
  (`Extraction`, `Allocation`, `Limit`, `Refused`, with `invariant`), in
  api's child `error`, is what the API graph's transformations refuse;
  `api::Malformed` is a stored graph's bytes that don't hold its form.
  Neither has a `Node` variant. The module errors stay in
  their modules (`classify::Error`, `surface::Error`, `profile::Error`,
  `protocol::Error`, `protocol::resident`'s, `supervisor::Error`,
  `supervisor::snapshot::Error`, `supervisor::activation::Error`,
  `runner::manifest::Error`), each without a node variant:
  `classify::Error::Node` and `profile::Error::Node` go.
  `classify::EvidenceError::Process` wraps `crate::Error` today; it wraps
  the model's `Error`, or leaves with the evidence lane (see "Choices for
  the root", 2).
- **The pipeline**: its own `Error`, with today's variants (`Node`,
  `Request`, `Path`, `Io`, `Allocation`, `Limit`, `NonSendFuture`,
  `ErasedBound`, `Process`, `Toolchain`, `Schema`, `Unanswered`,
  `Changed`, `ResolutionDrift`, `Invariant`, `Input`,
  `InputAccountRefused`, `Extraction`) and `Api(#[from] api::Error)`,
  whose `invariant` delegates to it; `node::terminal_replay_failure` takes
  `Api(Extraction)` as a miss and every other `Api` variant as terminal.
  `node::Error::Importer` holds the pipeline's `Error`, so the recursion
  stays inside one crate. `Bug` stays with it.
  `bridge::request::Error` keeps `Node` and `Native`, which wraps the
  pipeline's `Error`.
- **The generator**: none of its own. Generation returns the pipeline's
  `bridge::request::Error`.
- **The driver**: none shared; it keeps its own.

## Crate roots' `pub use`

| Crate | `pub use` lines at the end |
|---|---|
| vocabulary | `pub use error::Error;` |
| model | `pub use contract::{Classified, Contract};`, `pub use surface::{Demand, Sealed};` |
| `rawr-import` | `pub use error::{Bug, Error};` (today's `Classified`, `Contract`, `Demand` and `Sealed` lines go; callers name the model) |
| generator | none |
| `api` in the model | `pub use account::Account;`, `pub use error::{Error, Malformed};`, `pub use selected::Places;`, `pub use semantic::{Home, Sections};` (`retained`'s `Continuation`, `Deferred` and `Kept` left with it) |
| `classify` in the model | `pub use items::{Anew, Items};`, `pub use wanted::Wanted;` (`Flags`, `Kept` and `Sources` left with their modules) |
| `bridge` in the model | none |
| `bridge` in the pipeline | `pub use generator::{Generator, Rendered, Rendering};`, `pub use key::{facade_item_path, semantic_digest, GenerationRequestKey};`, and under `test-fixtures` `fixture_generator` and the request fixtures (the `#[doc(hidden)]` `pub use generate::{closure_lends, slot_lends, sync_sources, CLASS_TRAITS}` went) |

The pipeline keeps `pub type Result<T>` over its own `Error`; the model's
`api` keeps `api::Result` over `api::Error`.

## `#[doc(hidden)]` items

There are 138 outside `bridge/generate*.rs` and two inside (a generated
template's text). Each extraction turns every hidden item a crate above
calls into plain `pub`, under `test-fixtures` where only tests call it.
An item only its own crate calls loses the attribute and becomes
`pub(crate)` or private. An item nothing calls goes. An item the generator
calls becomes plain `pub` at Phase 5, whichever crate it lands in later.
The tables below give each group's end state; the extraction's own `grep`
is the check.

| File | Items | End state | Phase |
|---|---|---|---|
| `api.rs` | `FreshEvidence`, `Phase::Evidence`, `Graph::node_chain`, `Graph::with_node_chain_for_test` | go: the proof bundle holds the chain and the proof | 7 |
| `api.rs` | `Graph::resolution_universe` | plain `pub` (rawr-package) | 12 |
| `api.rs` | `Graph::{driver_retained_usage, driver_transaction_usage}` | plain `pub` where pipeline code calls them, else `pub(crate)` | 12 |
| `api.rs` | `Graph::driver_recount_retained_usage` | private: nothing outside its file calls it | 12 |
| `bridge.rs` | `pub use generate::{closure_lends, slot_lends, CLASS_TRAITS}` | plain `pub` in the vocabulary's `lends` and `class` | 4 |
| `bridge.rs` | `pub use generate::sync_sources` | plain `pub` in `runner::workspace` (`importer/tests/it/generate.rs` calls it) | 4 |
| `bridge.rs` | `fixture_runner_harness`, `fixture_generation`, `fixture_lifecycle_generation`, `fixture_generation_from_demand` | plain `pub` under the generator's `test-fixtures` | 4 |
| `bridge.rs` | `fixture_lifecycle_generation_application` | private or goes: nothing outside its file calls it | 4 |
| `cargo.rs`, `cargo/universe.rs` | `pub mod universe`, `Request::resolution_universe`, `Catalog::plain` | plain `pub`: import-cli's `request` and `plain` call them (done) | 9 |
| `cargo.rs` | `replay_native` | went: nothing called it | 9 |
| `classify/representability/convert.rs` | `Constant::checked` | plain `pub` (rawr-lower) | 11 |
| `contract.rs` | `Allocation` and its `allocation`, `select`, `accepts`, `retain`, `retain_checked`, `retained_usage`, `driver_usage`, `driver_retained_usage` | plain `pub` (rawr-package's allocation newtype and account); `Contract`'s `accepts` and `driver_usage` went at Phase 13, since nothing called them | 12, 13 |
| `contract.rs` | `node_chain`, `into_native_proof` | go with the evidence cut | 7 |
| `extract.rs` | `measure_classification`, `verify_facade_surface` | private or go: nothing outside their file calls them | 12 |
| `lib.rs` | `pub mod test_fixture` | plain `pub` under `test-fixtures`, in the model and the pipeline | 8 |
| `limits.rs` | `item_limit`, `byte_limit` | plain `pub` (model, pipeline and rawr-package call them) | 11 |
| `metrics.rs`, `metrics/recorder.rs` | `transform_at`, `record_node`, `record_process`, `record_milestone`, `record_runner_owned`, `record_scalar`, `record_scalar_wide`, `executed`, `monotonic_ns` | plain `pub` where another crate calls them (pipeline code, `importer/tests`), else `pub(crate)` | 12 |
| `node/content.rs` | `Chain::fixture` | goes with the evidence cut, or plain `pub` under the pipeline's `test-fixtures` | 7 |
| `profile.rs`, `profile/*.rs` | `node_chain` (4), `with_chain`, `neutral_with_chain`, `neutral_with_chain_application`, `fixture_lifecycle_with_chain_application` | go with the evidence cut | 7 |
| `profile.rs`, `profile/*.rs` | `generated_source`, `extension_abis`, `operation_endpoints`, `owns_product_lifecycle`, the `profile_payload`, `node_chain` and `owns_product_lifecycle` trait methods, `contract::{EventProjectionRules, digest, implementation}`, `demand::{checked_payload, rules_digest}`, `identity::{digest, value}`, `activation::fixture`, `runtime::from_generation` | plain `pub` where the generator or the pipeline calls them (Phase 5 for the generator's), the fixtures under `test-fixtures`; `from_generation`, the five `extension_abis` and `contract`'s `implementation` went at Phase 13, since nothing called them; `runtime` (`Prepare` and `Runtime`) and `EventProjectionRules` went with #2716, since nothing could build them | 5, 12, 13 |
| `runner.rs`, `runner/build.rs` | `fixture`, `share_build_directory` and its `pub use` | plain `pub` in the pipeline (`importer/tests` calls `share_build_directory`), `fixture` under `test-fixtures` | 5 |
| `runner/manifest.rs` | `carrier`, `transform`, `identity`, `cover`, `stands_in`, `coverage_digest`, `contains`, `contains_all` | plain `pub` (rawr-package, rawr's `inspect`) | 12 |
| `runner/manifest.rs` | `carrier_fixture`, `carrier_fixture_covering` | plain `pub` under the model's `test-fixtures` (`benches/locks`, rawr's `inspect` tests) | 12 |
| `runner/manifest.rs` | `carrier_versions` | plain `pub`: the pipeline's `runner::build::cached` calls it | 12 |
| `store.rs` | `isolate_for_tests`, `test_lane`, `TestProject`, `retire_fixture` | plain `pub` under the pipeline's `test-fixtures` | 12 |
| `supervisor.rs` | `GenerationKey::fixture` | plain `pub` under the model's `test-fixtures` | 12 |
| `surface.rs` | `pub mod facade`, `SnapshotBuilder`, `Named`, `Snapshot::{from_rawr_digest, builder}`, `entry`, `features`, `named`, `carried`, `file`, `seal`, `checked`, `compiler`, `compiler_with_allocation`, `require_builder`, `require_application`, `require_selected`, `require_instance`, `carry`, `last_identity`, `application_catalogs`, `replay_cached`, `cached_retained_usage`, `driver_retained_usage`, and the `facade_plan` trait method | plain `pub` (rawr-package, rawr's `reload`, import-cli, the pipeline's `checked` and `composition`, the generator) | 5, 12 |
| `surface.rs` | `with_event_projection_rules`, and `driver_retained_usage` on `Snapshot` and `Demand<Sealed, B>` | went at Phase 13: nothing called them; `Compiler`'s always-`None` event projection and its proof went with #2716, so an event mapper is a mismatch | 12, 13 |
| `surface/facade.rs` | `verify_exact_surface` | went at Phase 13: nothing called it | 12, 13 |
| `surface/facade/cached.rs` | `Cached::node_chain` | goes with the evidence cut | 7 |
| `surface/identity.rs` | `driver_retained_bytes` | private | 11 |
| `surface/instance.rs` | `with_impls`, `with_slots`, `with_function_items`, `with_event_mappers`, `borrowed`, `shared`, `mutable`, `once`, `selected` (2), `instantiated`, `normalized` | plain `pub` (rawr-package builds instances; the model's `surface` calls them) | 11 |
| `surface/application.rs` | `encode_all`, `decode_all` | plain `pub` (the generator, rawr-package) | 5 |
| `surface/runner.rs` | `with_trusted_runner` | went: `surface::runner::Selection::trusted`, plain `pub` in the pipeline (import-cli) | 5, 8 |
| `test_fixture.rs` | `interleaved_support_outcomes`, `iced_profile_with_universe`, `projected_implementations` | plain `pub` under `test-fixtures` | 8 |

The census behind these rows was a text search, and names like `entry`,
`select` or `contains` match unrelated code. Each extraction re-runs it
for its own line.

## Tests

- `test_fixture` splits at Phase 8. Its graph fixtures seal an
  `api::Graph` on a model `api::Account` and name only model items, so
  they go to the model under `test-fixtures` with the facade-plan fixtures
  (`runner_*_facade_plan`, `runner_*_plan_json`, `iced_*_facade_plan`).
  The iced fixtures take a fixed universe, so no fixture reads
  `cargo::universe` and the pipeline needs no `test_fixture` half
  (D1181).
- A unit test that uses a `test-fixtures` item (`bridge::fixture_generator`,
  the request fixtures, the hot-union fixtures) is gated on
  `test-fixtures` as the item is, and so is a test-only item only such
  tests read, so `cargo check -p rawr-import --tests` builds with no
  features.
- The in-crate tests follow their module. A test that reaches a private
  item of a module in another crate moves to that crate or to the reader's
  integration tests.
- `importer/tests/it` is the pipeline's integration suite. The tests that
  generate code move as "The generator's edges" says.

## Crate names

D1170.5's rule: landed names stay, new names follow RUST_STYLE, and every
library name starts with `rawr_` so that `deps::rawr_units` counts it as
rawr's own unit in the shared runtime directory.

- **`rawr-identity`**, **`rawr-std-table`**: landed.
- **`rawr-import`** (`importer/`, `rawr_import`): landed; the pipeline
  keeps it (D1172.1).
- **`rawr-import-driver`** (`importer/driver/`): landed as the binary's
  name and as the package name `cargo::toolchain::driver::MANIFEST`
  already writes.
- **`rawr-import-vocabulary`** (`importer/vocabulary/`,
  `rawr_import_vocabulary`): named for D1172's concern, spelled out.
- **`rawr-import-model`** (`importer/model/`, `rawr_import_model`): the
  importer's crate root already calls this set "the model".
- **`rawr-import-generate`** (`importer/generate/`,
  `rawr_import_generate`): named for its landed module, `bridge::generate`.
  `bridge` doesn't name it, because `bridge`'s request keys stay in the
  model and the pipeline under that landed name. The plan's
  `importer/bridge/` paths (Phases 5 and 6) become `importer/generate/`.

## Decided placements

The map's four open placements were decided by an Oracle and recorded as D1177:

1. Rawr's home, the `_here` helpers and `copy::program` go to `rawr-location`; the vocabulary's `Call::shared_path` and `Call::adopt_shared` take the home as a parameter.
2. The model and the vocabulary get no feature of their own; each `rustc-driver` gate moves up, goes under the model's `test-fixtures` (the evidence lane), or is dropped.
3. `metrics` stays in the pipeline, whole.
4. `supervisor::Owner` stays in the model; `bootstrap` becomes methods of the pipeline's `runner::Manifest<runner::Built, B>`.

Later Oracles placed what Phases 4–9 met, recorded as D1179–D1182:

- **D1179.** The generator's version is a value, `generator::Version`, in
  the request key; the store's schemas fold only formats.
- **D1180.** Generation is the pipeline's transformation
  (`GenerationRequestKey::generate(self, Generator<B>)`), and the
  generator is a renderer handed in as a value. The overlay node,
  `materialize` and `assemble` moved down; the pipeline's tests run on
  `bridge::fixture_generator`.
- **D1181.** The model derives the API graph's encodings in one
  transformation (`Raw::encode`, `Graph::seal_with_raw`) and owns the
  stored form's writing and framing (`StoredGraph`'s codec); the pipeline
  decodes the stored body (`api::stored`), handed to `Graph::replay`.
  `api::Error` replaces a model root error; `extract::Allocation` stays up
  around the model's `api::Account`; freshness is the pipeline's
  `api::Fresh`; replays check against the model's `surface::Resolution`;
  `classify::wanted` stays in the model; and gated model items become
  reachable instead of gated.
- **D1182.** rawr-package keeps the shadow-crate writer and the demand
  seed and hands import-cli a read-only `rust::Layout`, from which
  import-cli's `request` builds the cargo request; `crate_demand`'s value
  and algebra are the model's and its file half the pipeline's;
  `PIN_FILE` is `rawr-location`'s.

## Baseline and results

Measured on 2026-12-06 at `b7f45af09` (the rawr split through its Phase 11, the importer split through its Phase 1), in a quiet window another session held free, after a warm build. Each edit appends one character to a string literal in a function body. Loop 1 is the local install's two builds (`-p rawr-cli -p rawr-gui -p rawr-import-cli`, then the driver); loop 2 is `rawr-import cache warm` from that build with `RAWR_HOME` on a scratch home whose runtime was already built; loop 3 is the commit hook's Clippy over the packages it selects for the edited file. Wall time, CPU (user plus system) in brackets.

| Edit site | Loop 1 | Loop 2 | Loop 3 | After |
|---|---|---|---|---|
| `bridge/generate.rs` | 52 s (33 + 20; 184 s CPU) | 121 s (720 s CPU) | 16 s (34 s CPU) | loop 1 about 10 s (generator and import-cli only) |
| `parallel.rs` (small) | 59 s (36 + 23; 364 s CPU) | 123 s (723 s CPU) | 16 s (34 s CPU) | not re-measured |
| `classify.rs` | 59 s (35 + 24; 322 s CPU) | 122 s (717 s CPU) | 16 s (34 s CPU) | not re-measured |
| `cargo.rs` | 51 s (32 + 19; 213 s CPU) | 120 s (716 s CPU) | 16 s (34 s CPU) | loop 1 12.5 s; loop 2 0.13 s (a hit); loop 3 14 s |
| `surface.rs` | 51 s (32 + 19; 234 s CPU) | 121 s (716 s CPU) | 16 s (34 s CPU) | not re-measured |
| `runner.rs` | 43 s (31 + 13; 109 s CPU) | 120 s (715 s CPU) | 16 s (33 s CPU) | not re-measured |
| `extract.rs` | 52 s (32 + 20; 205 s CPU) | 119 s (715 s CPU) | 16 s (33 s CPU) | not re-measured |
| `driver/compiler.rs` | 51 s (31 + 20; 205 s CPU) | 119 s (714 s CPU) | 16 s (34 s CPU) | not re-measured |

The `generate.rs` edit's loop 1 is no more than the small module's, so Phase 6's trigger (a large module's codegen unit dominating) did not fire. Loop 2 is about 120 s for every site because the host digest covers the whole importer directory, so any importer edit is a new host; Phase 12's `HOST_PACKAGES` change addresses it.

The After column was measured on 2026-12-06 after Phase 13, in a quiet window another session held free. Andy asked for one or two sites, so the pipeline's `cargo.rs` and the generator stand for the rest. A pipeline edit now rebuilds only rawr-import, rawr-import-cli's library and its link (12.5 s). It changes neither `host::DIGEST` nor `RAWR_BUILD_DIGEST`, so loop 2 is a 0.13 s hit. A generator edit rebuilds the generator and import-cli in about 10 s (Phase 5's check) and, under D1183, changes the generator's version value. The driver is its own package. Every importer edit measured meets the 30 s bar.
