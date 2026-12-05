# Where code goes when the rawr crate splits

Today's `rawr` lib (`src/`) becomes five workspace crates with no cycle
between them. This map says which crate each top-level module and each moved
symbol lands in, and how each edge that points up a tier is cut, and in which
phase of `.agents/minimap/split-rawr-crate.md`. Symbols are named by their
module path; line numbers drift.

## Rules

- A crate names only the crates below it. Cargo enforces this once the
  crates exist.
- An extraction that fails to compile on an edge this map doesn't list cuts
  that edge in its own commit, before the pure move.
- A tier holds every module this map gives it. A whole module that changes
  tier changes nothing in the code until its crate is extracted. A symbol
  that leaves a higher module for a lower one moves as a pure move: only
  its path, its visibility and its callers' imports change.
- An inherent impl stays with its type. A method that reads a higher tier
  becomes a free function or a method of a type in that higher tier.
- A trait is defined only for generic code. An inversion is a trait object
  or a generic parameter that the higher tier fills, never a type-erased map.
- New modules follow `guides/RUST_STYLE.md`: a parent holds only
  declarations, and private modules draw the boundaries.
- "Keep Dependencies' Types Out of the Public API" does not apply between
  these crates. They ship together.

## The crates

| Crate (dir) | Concern | Depends on |
|---|---|---|
| `rawr-runtime` (`runtime/`) | values, the interpreter, a compiled program's model and native interop | `rawr-codegen`, `rawr-toml-edit` |
| `rawr-resolve` (`resolve/`) | name resolution and checking of one program | `rawr-runtime`, `rawr-import` (feature `rust-import`) |
| `rawr-lower` (`lower/`) | the nominal lowering | `rawr-runtime`, `rawr-resolve`, `rawr-import` (feature `rust-import`) |
| `rawr-package` (`package/`) | packages, imports, the compile pipeline and the compile API | everything below, `rawr-import`, `rawr-location` |
| `rawr` (`.`) | sessions, reload, the debugger, the playground, the bins | everything below |

`rawr-resolve` and `rawr-lower` depend on `rawr-import`. The lowering names
65 distinct importer paths and the rest of `resolve` names 9, so neither can
leave it. Phase 3 stops rawr-import from rebuilding on rawr edits, so this
costs loop 1 nothing.

### `rawr-runtime`

**Modules, whole.** `access`, `ast`, `config`, `counted`, `counters`,
`crossing`, `defer`, `digest`, `edition`, `engine`, `eval`, `frames`,
`func`, `future`, `grain`, `hot`, `item`, `module`, `object`, `optimizer`,
`option`, `packages`, `parse`, `parser`, `piece`, `place`, `process`,
`receiver`, `redraw`, `reify`, `result`, `scope`, `serde`, `signature`,
`source`, `std_facade`, `std_table`, `stored`, `teller`, `tests`,
`tokenizer`, `type_def`, `types`, `value`.

**Modules, split.**

- `api`, without `compile`, `eval`, `run`, `files` and `script`, which go to
  `rawr-package` (Phase 7).
- `capability`, without its derive resolution (`resolve`, `Derive`,
  `Expanded`), which goes to `rawr-resolve` (Phase 8).
- `diagnostic`, without `adapter`, `arguments` and `arm`, which go to
  `rawr-resolve`. `Report::from_resolution`, `from_parse`'s `Resolution` arm
  and `from_project` become functions there (Phase 6 and Phase 8).
- `host`, without `image`, which goes to `rawr-package` (Phase 9).
- `island`, without `refusal`, `run_tests` and `publish`'s
  `reload::installation::Bootstrap`, which go up (Phase 8).
- `program`, without `Executable::from_package_resolved`,
  `from_package_with_uses`, `located`, `retain_imported`, and
  `Model::new`'s reading of `resolve::Program` (Phase 8 and Phase 11). See
  "program's parts".

**Symbols moved in (Phase 5).**

- `resolve::macro_rules`, `resolve::fragment` and `resolve::macros`, whole,
  as siblings at the crate root.
- lower_nominal's runtime values, as "lower_nominal's runtime values"
  lists them, into a new parent `std_value`.
- lower_nominal's shared names (`function_display_name`,
  `private_function_name`, `PRIVATE_METHOD`, `GLUE`, `NARROW`) and
  `package::crate_source`'s generated-name conventions (`REGISTRY`, `ITEMS`,
  `provided`, `is_provided`, `is_binding`, `is_inherent`, `is_name`, `name`,
  `crate_of`, `provided::SELF_TYPE`) into a new module `naming`.
- `resolve::type_ref`'s data (`Type`, `Path`, `Target`, `Opaque`, `Alias`,
  `Argument`, `UNSIZED_STR`, the `impl Type` methods that read no resolve
  internals, `substitute_parameters`, `is_native_trait`) and
  `resolve::full_type_name` into a new module `resolved`. The resolution
  functions stay in `rawr-resolve`'s `type_ref`.
- `resolve::BUNDLED`, `BUNDLE_TAG` and `bundled_len` into `eval::data_check`,
  which reads them.
- `reload::live` as a new module `live`.
- `project::frontmatter` as `frontmatter`, and `project::cargo::features`
  with `project::cargo::cfg` as `features` with its child `cfg`.
- `package::test::panic` as a new module `harness`.
- `inspect::Unreadable`, `inspect::Undebuggable` and
  `inspect::name_undebuggable_with`, which generated adapters call, into
  `eval::debugger`.
- `package::import::runner::account::support::Owner`'s role in
  `program::Executable` becomes a runtime keep-alive, `program::Keep`, filled
  by `rawr-package` (Phase 8). `Keep` is a newtype over a private
  `Arc<dyn Send + Sync>`. Its only method is `same_as(&self, other: &Keep) ->
  bool`, which compares the two `Arc`s by pointer. `Executable` holds
  `Option<Keep>`, and `retain_imported`'s identity check calls `same_as`.
  `Keep` is not generic: nothing calls a method through it, so a type
  parameter would only spread through `Authority` and its holders and
  compile again in every crate that names them.

**Features.** `std`, `decimal`, `serde`, `unicode-xid-ident`, `metadata`,
`internals`, `debugging`, `browser-debugger`, `fuzz`, `grain`,
`wasm-bindgen`, `unstable`, `testing-environ`, `lock-counters`, `syntax`,
and `native`. `native` is today's `rust-import` as the runtime sees it: the
crate interop code (`island`, `object`, `stored`, `piece`, the host
registry's crate parts) without any importer dependency. It turns on
`dep:serde` with `serde/std` and `serde/rc`.

**Dependencies.** `smallvec`, `thin-vec`, `ahash`, `num-traits`,
`once_cell`, `bitflags`, `self_cell`, `futures-core`, `sha2`, `smartstring`,
`rawr_codegen`, `toml_edit`, `serde_json`, `annotate-snippets`, and the
optional `serde`, `syn`, `proc-macro2`, `unicode-xid`, `rust_decimal`,
`getrandom`, `arbitrary`, `document-features`. Target dependencies:
`stacker`, `libc`, `web-time`, `js-sys`, `wasm-bindgen`, as the root manifest
gives them today.

**Root file end state.** `runtime/src/lib.rs` holds the crate docs and lint
attributes, `pub const VERSION`, the module declarations, the type aliases
(`INT`, `FLOAT`, `Array`, `Blob`, `Map`, `Identifier`, `StaticVec`,
`FnArgsVec`, `ThinVec`, `SmartString`, `RawrError`, `RawrResult`,
`RawrResultOf`, `PERR`, `ERR`, `SharedModule`, `ExclusiveRange`,
`InclusiveRange`, `UNSIGNED_INT`), the size constants, the public `pub use`
list (`Engine`, `Dynamic`, `EvalAltResult`, `ParseError`, `Position`,
`Scope`, `Module`, `FnPtr`, `ImmutableString`, `AST`, `Value`,
`CustomType`, `TypeBuilder`, `Export`, `Exports`, `debugger`, the `internals` re-exports, `pub use rawr_codegen::*`,
`pub use self_cell`), `extern crate self as rawr_runtime;` for the code
codegen emits, and the `wasm-bindgen` compile guard. The root macros
(`reify!`, `defer!`, `counted!`, `field!`) become `#[macro_export]` with
`$crate`.

### `rawr-resolve`

**Modules.** `resolve` (without `lower_nominal`, `package`, `native` and
`record`, and without what moved down), `method`, `layer`, `splice`,
`project` (without `frontmatter` and `cargo::features`), and from
`diagnostic` the `adapter`, `arguments` and `arm` modules as
`resolve::report`'s children.

**Symbols it gains.** `capability`'s derive resolution (`capability::resolve`,
`Derive`, `Expanded`) as `resolve::derive`. The constructor that reads a
resolved program into a `program::model::Model` (today `Model::new`), as
`resolve::model` (Phase 8). The compiler-tier error that wraps a
`ParseError` or a `resolve::Error` (Phase 6). A newtype that gives
`rawr_import::contract::Allocation` the runtime's `host::ImportAllocation`
(Phase 9).

**Features.** `rust-import` (turns on `rawr-runtime/native` and
`dep:rawr_import`), `debugging`, `decimal`, `metadata`, `serde`.

**Dependencies.** `rawr-runtime`, optional `rawr-import`, `sha2`,
`serde_json`, `toml_edit`, `rmp-serde` (the kept lowerings' format, if
`resolve::record` stays here; see Choices).

**Root file end state.** `resolve/src/lib.rs` is today's `src/resolve.rs`
without the `lower_nominal` declaration and the cell re-exports, plus the
declarations of `method`, `layer`, `splice`, `project`, `report`, `derive`
and `model`.

### `rawr-lower`

**Modules.** `resolve::lower_nominal` without the symbols that moved down,
with `lower_nominal.rs` as the crate root. Its unit tests stay. The pipeline
tests (`language_tests`, `divergence_tests`, `rustc_code_tests`,
`collected_tests`, `reveal_tests`) move to `rawr-package`'s tests (Phase 11).

**Symbols it gains.** `package::import::runner::account` (`Native`,
`Attempt`, `Receipt`, `Axis`, `support`), which the lowering reads and
which needs only the runtime and rawr-import (Phase 11).

**Features.** `rust-import`, `debugging`, `decimal`.

**Dependencies.** `rawr-runtime`, `rawr-resolve`, optional `rawr-import`,
`rmp-serde`, `serde`, `sha2`.

**Root file end state.** The parent described by
`guides/LOWER_NOMINAL_MAP.md`: the `mod` declarations, the imports that tie
the modules together, the `Parser` struct and its constructors.

### `rawr-package`

**Modules.** `package`, `resolve::package` (with `kept`, `scope`,
`tables`), `resolve::native`, `resolve::record`, `host::image`, and from
`api` the `compile`, `eval`, `run`, `files` and `script` modules on the
compile-API type (Phase 7).

**Symbols it gains.** `reload::Candidate` and `reload::source`
(`Graph`, `Snapshot`, `Error`), which the compile pipeline makes.
`inspect::Located`, which `Executable::located` makes. The `Executable`
constructors that drive the lowering. `island::refusal` and
`island::run_tests`. The free function that replaces
`From<facade::Form> for host::type_def::Form` (`runner::form`), since an
impl of neither crate's type can live here.

**Features.** `rust-import` (turns on `rawr-lower/rust-import` and
`dep:rawr_import`, `dep:rawr_location`, `dep:thiserror`, `dep:rmp-serde`),
`rust-import-driver`, `rust-import-driver-tests`, `syntax`, `debugging`.

**Dependencies.** Everything below, optional `rawr-import`,
`rawr-location`, `thiserror`, `rmp-serde`, `serde_json`, `sha2`,
`toml_edit`, `futures-core`.

**Root file end state.** `package/src/lib.rs` is today's `src/package.rs`
plus the declarations of the modules it gains.

### `rawr`

**Modules.** `universe`, `reload` (without `live`, `source` and
`Candidate`), `inspect` (without `Located` and the adapter hooks),
`repl`, `play`, `src/bin/*`, `tests/`, `benches/`.

**Features.** `default`, `std`, and each feature above forwarded to the
crates that check it, so generated runner manifests that enable
`debugging`, `rust-import` and `std` keep working.

**Root file end state.** `src/lib.rs` holds the crate docs and the module
declarations. Bins, tests and dependents name the lower crates directly.
The `extern crate` aliases live in generated code (see "Generated code").

## program's parts

| Part | Tier | Why |
|---|---|---|
| `origin` | runtime | `Engine.origin` holds `origin::Slot`. |
| `path` | runtime | `item` and `type_def` build `program::Path`. |
| `schema` | runtime | `KindParts.schema`, `host::projection`, `host::structural` and `future::runtime` hold `schema::Fingerprint`. `Manifest`'s reading of `resolve::Program` moves up. |
| `construction` | runtime | `types::nominal` returns `construction::Error`. |
| `model` | runtime | `types::nominal`, `host::runtime`, `place::statics` and `island` read `Model` and `model::island`. Its constructor from a `resolve::Program` moves up. |
| `hosted` | runtime | It names only `host`, `future::facade` and `origin`. `AST.host` then needs no cut. |
| `authority` | runtime | `island`, `future` and `host::runtime` hold `Authority`. |
| `executable` | runtime, type and readers only | `Authority` holds an `Executable`. Its constructors from a package go to `rawr-package`. |
| `signatures` | runtime | `Executable::into_hosted_parts` returns them. It names `resolve::type_ref`, which moves down. |
| `generation` | runtime | `GenerationId` is a counter that `Model` holds. |
| `source` | runtime | `type_ref::Opaque` and `Executable` hold `source::Id`. |
| `error`, `termination`, `compile` | runtime | They name only `ParseError`, `item` and `std_facade`. |

The plan's table put `executable`, `compile` and `generation` in
`rawr-package`. The runtime holds `Authority`, which holds `Executable`, so
the type stays down and only its constructors move up.

## Other placements

- **`grain`** goes to `rawr-runtime` under its `grain` feature. It names
  only `ast`, `types`, `tokenizer`, `eval`, `func`, `engine` and `config`.
  Its `rawr::config` and `rawr::grain` paths become `crate::` or
  `rawr_runtime::` paths in the extraction commit.
- **`project`** goes to `rawr-resolve`. `frontmatter` and
  `cargo::features` with `cargo::cfg` move down first (Phase 5), because
  the tokenizer and the parser read them. `project.rs`'s call to
  `package::polyglot::declarations` is an edge (Phase 11).
- **`item`** goes to `rawr-runtime`. Its `program` use is a doc link.
  `program::Authority` is runtime too.
- **`diagnostic`** goes to `rawr-runtime`, split as "rawr-runtime" says.
- **`From<facade::Form> for host::type_def::Form`** becomes the free
  function `package::import::runner::form` in `rawr-package` (Phase 9).
  `host::type_def::Form` is a runtime type and `facade::Form` an importer
  type, so after the split no crate may hold the impl.
- **`api::formatting`, `api::limits`, `api::options`, `api::deprecated`,
  `api::default_limits`** stay with `api` in the runtime.
- **`reload`** splits: `live` down to the runtime, `Candidate` and `source`
  down to `rawr-package`, the rest (`Generation`, `installation`,
  `scheduler`, `bound`, `catalog`) stays in `rawr`.
- **`inspect`** stays in `rawr`, except `Located` (to `rawr-package`) and
  the adapter hooks (to the runtime).
- **`signature`** goes to `rawr-runtime`, since `item::Value` holds a
  `signature::Fingerprint`.
- **`parse`** goes to `rawr-runtime`, since the parser builds `parse::Unit`.
  Its `resolve::block::contains` and `resolve::resolve` uses are edges.
- **`lib.rs`'s inline `cow` module** disappears. Generated code names
  `std_value::cow::text` in the runtime.

## lower_nominal's runtime values

Each symbol below is called from the runtime. It moves to the runtime
module named, under the new parent `std_value`. Symbols not named stay in
the lowering.

| From | Symbols that move | To | What they read in the lowering |
|---|---|---|---|
| `cow` | `Value`, `text` | `std_value::cow` | nothing; its std path checks stay |
| `counted` | `Counted`, `Link`, `link`, `native`, `new`, `pointee`, `value`, `weak`, `is_weak`, `std_weak` | `std_value::counted` | `option`, `result`, `host::item`; its `Requirement` checks stay |
| `lazy` | `Items`, `is`, `next`, `invoke` | `std_value::lazy` | `range::next`, `future::{Poll, Frame}` |
| `range` | `Open`, `Kind`, `Bounds`, `parts`, `read`, `new`, `next`, `steps`, `empty`, `stepped_item` | `std_value::range` | `ty` (the element's `Ty`); that use becomes a parameter or stays with a lowering-side wrapper |
| `cell` | `Cell`, `made`, `cell_new`, `cell_held`, `cell_lock`, `is_cell` | `std_value::cell` | `crossing::StdOf`, `island::place`, `func::waited_*` |
| `thread` | `Receiver` (and `Receiver::values`) | `std_value::thread` | `entry::HiddenSend` moves with it |
| `wide` | `Wide`, `wide_range`, `wide_operator`, `wide_binary` | `std_value::wide` | `op::PreludeOp` (the operator's name); that use becomes a plain enum in `wide` |
| `op` | `narrow`, `NARROW` | `std_value::narrow` | nothing |
| `builtin_method` | `slice_window` | `std_value::slice` | nothing |
| `compare` | `equal_value`, `compare_value` | `std_value::compare` | nothing |
| `tokens` | `lex_rust`, `token_text_in`, `location_calls`, `location_origins` | `tokenizer`'s new child `rust` | `resolve::Unsupported` for one message; it becomes the caller's |
| `location` | `Location` | `program::executable`'s `Location` | nothing |
| `naming` | `function_display_name`, `private_function_name`, `PRIVATE_METHOD` | `naming` | `item::Key` |
| `drops` | `GLUE` | `naming` | nothing |

## Edges

Each row is an edge from a module in a tier to a symbol in a higher one.
The tables come from reading the code. An edge they miss is cut in its own
commit when an extraction fails to compile on it, before the pure move.
"Cut" is one of: move down (the symbol goes to the lower tier), move up (the
caller goes to the higher tier), inversion (the lower tier takes a trait
object or a parameter the higher one fills), method to owning type,
accessor.

### The runtime's edges

| From | To | Cut | Phase |
|---|---|---|---|
| `types::parse_error` | `resolve::Error` and its 90 variants and constants | The compiler-tier error wraps `ParseError` | 6 |
| `types::parse_error` | `diagnostic::{Report::from_parse, Source::new, render}` | none: `diagnostic` is runtime | — |
| `types::nominal` | `program::schema::Fingerprint`, `program::model::{Model, Construction}`, `program::construction::Error` | none: runtime | — |
| `types::nominal` | `resolve::type_ref::{Type, Target, UNSIZED_STR}` | move down (`resolved`) | 5 |
| `types::nominal`, `types::dynamic`, `types::error` | `lower_nominal::{counted, lazy, cow, function_display_name}` | move down (`std_value`, `naming`) | 5 |
| `types::nominal::roots`, `future::runtime` | `reload::live::live` | move down (`live`) | 5 |
| `ast::ast` | `program::hosted::Hosted` | none: runtime | — |
| `engine` | `program::origin::{Origin, Slot}` | none: runtime | — |
| `engine` | `package::import::runner::account::Native` (`imported_native`) | move up: the field goes to the compile-API type | 7 |
| `engine` | `api::{limits, options, default_limits}` | none: runtime | — |
| `eval::data_check` | `resolve::bundled_len` | move down | 5 |
| `eval::slot`, `eval::stmt`, `eval::view` | `lower_nominal::{narrow, NARROW, slice_window, cow}` | move down | 5 |
| `eval::threads`, `island::panic` | `diagnostic::{located, hooked, panic_message, Report}` | none: runtime | — |
| `func::builtin` | `lower_nominal::{wide_operator, wide_range}` | move down | 5 |
| `parser`, `parser::item`, `parser::item_macro` | `resolve::macro_rules`, `resolve::macros::sites` | move down | 5 |
| `parser::item`, `parser::item_macro`, `splice` | `lower_nominal::{lex_rust, token_text_in, location_calls, location_origins}` | move down (`tokenizer::rust`) | 5 |
| `parser`, `parser::item` | `project::cargo::features` | move down (`features`) | 5 |
| `tokenizer` | `project::frontmatter::read` | move down (`frontmatter`) | 5 |
| `parser`, `parser::item` | `parse::Unit` | none: runtime | — |
| `parse` | `resolve::block::contains` | move down (`block::contains` is a span test) | 5 |
| `parse` | `resolve::resolve` | move up: the caller resolves the unit | 8 |
| `host::item` | `resolve::macro_rules::Rules` | move down | 5 |
| `host::runtime::type_ref`, `program::model`, `program::model::island`, `program::signatures` | `resolve::type_ref::{Type, Target, Argument, is_native_trait, substitute_parameters}` | move down (`resolved`) | 5 |
| `program::model` | `resolve::{Program, item::Kind}` | move up: `Model::new` becomes `resolve::model`, which builds a `Model` from a proof bundle of the parts it read | 8 |
| `program::model`, `crossing` | `lower_nominal::{counted, cell, range, is_cell}` | move down | 5 |
| `host::value` | `lower_nominal::equal_value` | move down | 5 |
| `host` | `package::crate_source::REGISTRY` | move down (`naming`) | 5 |
| `host::image::entry` | `package::import::runner::{Error, shape, imported_type, signature, item_definition, ty, impl_header}` | move up: `host::image` goes to `rawr-package`; the registry asks a `host::Source` trait object for a root's entries | 9 |
| `host`, `host::runtime` | `package::import::runner::account` | move up with `host::image`, and `host::ImportAllocation`'s importer impl as a newtype | 9 |
| `capability` | `resolve::{item, std_path, type_ref, Error, Expansion, LocatedError, attribute::unknown, full_type_name}`, `package::{expansion_path, snapshot::Snapshot}` | move up: derive resolution goes to `resolve::derive` | 8 |
| `item` | `signature::Fingerprint` | none: runtime | — |
| `island` | `reload::installation::Bootstrap` | inversion: `publish` takes the runtime parts of a bootstrap (proof bundle) | 8 |
| `island` | `reload::{Generation, Candidate}` (`refusal`) | move up to `rawr-package` | 8 |
| `island` | `package::test::{harness, Test}` (`run_tests`) | move up to `rawr-package` | 8 |
| `island`, `std_facade::panic` | `package::test::panic::{hook, print}` | move down (`harness`) | 5 |
| `island` | `package::crate_source::is_name` | move down (`naming`) | 5 |
| `island`, `program::authority` | `lower_nominal::{lazy, function_display_name, GLUE}` | move down | 5 |
| `program::executable` | `lower_nominal::{reveal, with_uses, Output, ImportedOutput, Lowerings}`, `package::compile::steps`, `package::import` | move up: the constructors go to `rawr-package` | 11 |
| `program::executable` | `package::import::runner::account::support::{Owner, Completed}` | inversion: `program::Keep` | 8 |
| `program::executable` | `inspect::Located` | move down (`Located` to `rawr-package`) and move up (`located` to `rawr-package`) | 8 |
| `program::executable` | `lower_nominal::{Location, this_parameter, private_function_name}` | move down (`Location`, `naming`); `this_parameter` reads `item::Function` only and moves down too | 5 |
| `program::schema` | `resolve::Program` | move up: the manifest's reading of a program becomes `resolve::model` | 8 |
| `std_facade::io` | `cow::text` | move down (`std_value::cow`) | 5 |
| `std_facade::path` | `lower_nominal::cow::Value` | move down | 5 |
| `packages::iter_basic` | `lower_nominal::thread::Receiver` | move down | 5 |
| `diagnostic::adapter` | `resolve`, `program::Positions`, `project::Error` | move up (`resolve::report`) | 6, 8 |
| `diagnostic::{arguments, arm}` | `resolve::{Arguments, Missing, Arms}` | move up (`resolve::report`) | 8 |
| `diagnostic::code` | `resolve::{borrowck::LIFETIME, Private}` | move down (the two constants) | 5 |
| `diagnostic::implemented` | `resolve::forced_trim::trimmed` | move down (`forced_trim` is 72 lines of text trimming) | 5 |
| `diagnostic::report` | `resolve::macro_rules::written` | none after `macro_rules` moves | 5 |
| `signature` | `resolve::type_ref::Type` | move down | 5 |
| `api::{compile, eval, run, files, script}` | `package::compile`, `layer`, `parse`, `project`, `reload` | move up (Phase 7's compile-API type) | 7 |
| 37 `impl Engine` blocks | — | the runtime keeps those in `api`, `eval`, `func`, `engine`, `optimizer`, `parser`, `tokenizer`, `serde::metadata`, `host::export`, `program::hosted`; those in `package::import`, `package::import::resident`, `package::import::runner`, `account` and `api::{compile, eval, run, files, script}` move to the compile-API type | 7 |
| `engine`'s `pub(crate)` fields | read from other modules | accessor | 4 |

### The runtime's importer edges

| From | To | Cut | Phase |
|---|---|---|---|
| `host::image`, `host::image::{entry, lookup, outline}` | `surface::facade::{Macro, image::{Image, Facade, Kind}}`, `test_fixture::runner_foreign_facade_plan` | move up with `host::image` | 9 |
| `host`, `host::{facade, family, item, path, signature, type_def, type_ref, runtime}` | `surface::Error` (`Allocation`, `AdapterPlan`) as `try_clone`'s and `try_fingerprint`'s error | a runtime-owned error, `host::Error::Allocation`; `rawr-package` maps it | 9 |
| `host` | `contract::Allocation` (`ImportAllocation` impl) | the impl becomes a newtype's in `rawr-resolve` | 9 |
| `host::type_def`, `host::item`, `host::defined`, `host::family`, `future` tests | `surface::identity::{Selector, Definition, Field, Form}` | the contract crate | 9 |
| `host::type_ref` | `classify::representability::object::{Pointer, Auto}` | the contract crate | 9 |
| `host::item` | `classify::representability::signature::Scope` | the contract crate | 9 |
| `host::family` | `classify::representability::ownership` | the contract crate | 9 |
| `host::facade` | `classify::representability::signature::Outputs` | move up: the function that reads it converts a facade plan and goes to `rawr-package` | 9 |
| `host::defined` | `surface::opaque::declared` | the contract crate (a function of `&str`) | 9 |
| `crossing` | `universe::set` | move up: `rawr-package` calls it where the runtime called it, or the runtime keeps its own flag that `rawr-package` reads | 9 |

### `rawr-resolve`'s edges

| From | To | Cut | Phase |
|---|---|---|---|
| `resolve` (`lower_resolved`, `imported`, `reveal`) | `lower_nominal::{lower, reveal, imported, Output, ImportedOutput, Lowerings, CarriedInstance, ImportedUse, runtime_entry}` | move up: the pipeline's driver goes to `rawr-package`; `ImportedUse` and `CarriedInstance` move down as data | 11 |
| `resolve` | `lower_nominal::cell::Cell` and `cell_*` re-exports | move down (`std_value::cell`) | 5 |
| `resolve` | `lower_nominal::counted::std_weak` | move down | 5 |
| `resolve::macro_rules` | `lower_nominal::lex_rust` | both move down | 5 |
| `resolve::item`, `resolve::type_ref`, `resolve::borrowck` | `lower_nominal::*` | per symbol: data the runtime reads moves down, the rest of the caller moves up | 11 |
| `resolve::package` (whole) | `package::{graph, source, snapshot, Graph, compile::steps, crate_source, instances::key, island::BIN}` | move up: `resolve::package` goes to `rawr-package` | 11 |
| `resolve` | `resolve::package::{write_renamed_modules, ORDERING_VARIANTS, collect_item_type_paths}` | move down into `resolve` | 11 |
| `resolve::native` | `package::{Graph, source::Id}` | move up with `resolve::package` | 11 |
| `resolve::borrowck::differential` | `package::{Graph, Error}` | move up (a differential test driver) | 11 |
| `resolve::extern_prelude` | `package::graph::Package` | inversion: take the package's crate names | 11 |
| `method` | `lower_nominal::PRIVATE_METHOD` | move down (`naming`) | 5 |
| `layer` | `package::Graph::load` | move up: `layer` reads a loaded graph's facts from its caller | 11 |
| `project` | `package::polyglot::declarations` | move down (`polyglot`'s module scan to `project`) | 11 |
| everything | `package::compile::steps::next` | move down (`steps` is a progress marker) | 11 |

### `rawr-lower`'s edges

| From | To | Cut | Phase |
|---|---|---|---|
| `entry`, `imported` | `package::compile::steps::next` | move down | 11 |
| `imported`, `demand`, `interface`, `dispatch`, `models`, `body`, `provided` | `package::crate_source::{is_binding, is_inherent, is_name, is_provided, provided, provided::SELF_TYPE}` | move down (`naming`) | 5 |
| `kept`, `models` | `package::import::runner::account` | move down (`account` to `rawr-lower`) | 11 |
| `kept` | `package::Graph`, `resolve::package::{resolve_kept, resolve_captured, Resolutions, Failure}` | move up: the function that resolves a graph goes to `rawr-package` | 11 |
| pipeline tests | `package::*` | move up to `rawr-package`'s tests | 11 |

### `rawr-package`'s edges

| From | To | Cut | Phase |
|---|---|---|---|
| `package::compile`, `package::compile::captured`, `package::import::resident` | `reload::Candidate`, `Candidate::from_package_plain` | move down (`Candidate` to `rawr-package`) | 11 |
| `package::compile`, `package::import`, `package::error` | `reload::source::{Graph, Snapshot, Error}` | move down (`reload::source` to `rawr-package`) | 11 |

## Phase 9: the importer edges

**Choice: a narrow data-contract crate, and everything else moves up.**

The runtime names 24 distinct importer paths, 103 times, in 13 files: 101
in `host`, 1 in `crossing` and 1 in a `future` test. They fall into three
groups.

1. **The facade plan's image** (`surface::facade::image::{Image, Facade,
   Kind}`, `surface::facade::Macro`, 6 paths). `host::image` reads it and
   builds entries through 12 calls to `package::import::runner`, so it is
   package-tier code already. It moves up, and the registry takes it as a
   trait object.
2. **Plain data the runtime stores in its own fields**
   (`surface::identity::{Selector, Definition, Field, Form}`,
   `representability::ownership::Receiver`,
   `representability::object::{Pointer, Auto}`,
   `representability::signature::Scope`, and `surface::opaque::declared`,
   10 paths). These go into a new crate, `rawr-identity`, which both
   rawr-import and the runtime depend on. rawr-import re-exports them at
   their old paths.
3. **Errors, allocation and flags** (`surface::Error`,
   `contract::Allocation`, `universe::set`,
   `representability::signature::Outputs`, 8 paths). The runtime gets its
   own allocation error, the `ImportAllocation` impl becomes a newtype's
   above, `Outputs`'s reader moves up, and `universe::set` moves up.

**Why not the whole facade plan as a contract crate.** `image::view` reads
`facade::{Item, TypeDefinition, ImplHeader, TraitHeader, TypeAlias,
Macro}`. `TypeDefinition`'s body holds `representability::convert::Type`,
`representability::signature::{Associated, Outputs}` and
`api::model::Layout`, and `TraitHeader` holds
`surface::headers::AssociatedBounds`. That closure reaches `classify` and
`api` (5,173 lines of `facade.rs`, 4,000 of `representability`), which the
plan's rule forbids, and splitting them is out of scope.

**Why not runtime-owned copies of group 2.** The lowering builds and
matches `Selector`s it hands back to rawr-import (in `collect`, `demand`,
`imported`, `path`, `surface`), and `Selector` is named in 22 files. Copies
would need conversions both ways at each of them.

**`rawr-identity`'s closure.** `serde` and its own 32-byte hex serde helper
(the importer's `hex::serialize` is 129 lines and serves `Definition`).
Nothing from `api`, `classify`, `limits` or the importer's `hex` module.

## Generated code

Generated runner code names rawr through `__rawr_internal` today. Each
prefix goes to one crate alias.

| Prefix | Crate | Alias |
|---|---|---|
| `scope`, `place`, `host`, `crossing`, `island`, `future`, `option`, `result`, `object`, `teller`, `process`, `piece`, `hot`, `frames`, `field!`, `cow` (as `std_value::cow`), `features` (today `project::cargo::features`), `eval::debugger`'s hooks (today `inspect::{Unreadable, name_undebuggable_with}`), `Value`, `EvalAltResult`, `Position`, `Dynamic`, `Shared`, `Engine`, `AST`, `Array`, `Access`, `Output`, `self_cell` | `rawr-runtime` | `__rawr_runtime` |
| `package::import::{resident, runner}`, `package::snapshot`, `package::test::harness`, `package::instances::identify`, `reload::Candidate` | `rawr-package` | `__rawr_package` |
| `reload::{Generation, installation::Bootstrap}`, `inspect::{Inspector, menu::install}`, `universe`, `play::{SOCKET, serve}` | `rawr` | `__rawr` |

Adapters (`bridge/generate.rs`'s per-crate code) name only
`__rawr_runtime`. The root `main` and the runner's protocol name the other
two. codegen's `#[export]` and `#[rawr_type]` paths (`host::export`,
`host::type_ref`, `host::Error`, `Dynamic`, `plugin`) are all runtime, so
their default root becomes `::rawr_runtime`.

## Text matched as paths

| Where | Text | After the split |
|---|---|---|
| `std_facade::buffered::unheld` | `"rawr::std_facade::"` | `"rawr_runtime::std_facade::"` (Phase 10) |
| `api::formatting::map_std_type_name`, `format_param_type_for_display` | `"rawr::"` | `"rawr_runtime::"` (Phase 10) |
| `importer/src/process.rs` | `rawr_internal::Value`, `rawr::Value` | `rawr_runtime::Value` (Phase 10) |

## Check commands

None of these has been run yet.

- **wasm32.**
  `RUSTFLAGS='--cfg getrandom_backend="wasm_js"' cargo check -p rawr-web --target wasm32-unknown-unknown`
  with its own `CARGO_TARGET_DIR`. From Phase 10, add `-p rawr-runtime`.
- **grain.** `cargo check -p rawr --features grain --all-targets`. From
  Phase 10, `cargo check -p rawr-runtime --features grain --all-targets`.
- **fuzz.** `cargo check --manifest-path fuzz/Cargo.toml` with its own
  `CARGO_TARGET_DIR`. The fuzz crate is its own workspace.

## Choices

These are decided. Each keeps its alternative and its reason.


1. **`resolve::type_ref`'s data moves down** (to the runtime's `resolved`)
   instead of moving `types::nominal::{construct, matches_type}`,
   `host::runtime::type_ref`'s readers and `program::model::island` up.
   The runtime reads resolved types in four modules; the data names only
   runtime types.
2. **Most of `program` is runtime**, `Executable` included, against the
   plan's table. The runtime holds `Authority`, which holds `Executable`.
3. **`resolve::package` goes to `rawr-package`** instead of moving
   `package::{graph, source, snapshot}` down to `rawr-resolve`. Package
   resolution reads loaded graphs, snapshots and instances; the rest of
   `resolve` resolves one program.
4. **Phase 9: `rawr-identity`** (narrow contract crate) plus moving the
   image reader up, instead of moving every site up or the whole facade
   plan into a contract crate.
5. **New module names**: `std_value` (lowered runtime values), `naming`,
   `resolved`, `live`, `features`, `frontmatter`, `harness`. The
   alternatives are keeping today's paths under a runtime `lowering`
   parent, or `std_facade` children.
6. **The runtime's feature is `native`**, not `rust-import`, since it pulls
   in no importer. The top crate's `rust-import` turns it on.
7. **`account` goes to `rawr-lower`**, the lowest tier that has both the
   runtime and rawr-import and reads it.

## Baseline and results

Measured on 2026-12-05 at `5f9df494f`, on a quiet machine, after a warm
build. Each edit appends one character to a string literal inside a
function body, and each figure is wall time with CPU time (user plus
system) in brackets.

- Loop 1 is `cargo build --profile local --locked -p rawr-cli -p rawr-gui
  -p rawr-import-cli`, followed by the driver's build
  (`-p rawr-import --features rustc-driver --bin rawr-import-driver`). The
  driver's part was under 1 s at every site.
- Loop 2 is `rawr-import cache warm` from that build, with `RAWR_HOME` set
  to a scratch home whose runtime was already built. A cold runtime build
  took 171 s (968 s CPU).
- Loop 3 is the hook's
  `clippy --workspace --all-targets -- -D warnings` through
  `scripts/cargo.mjs`. A cold run took 75 s.

| Loop | Edit site | Before | After |
|---|---|---|---|
| 1 | `lower_nominal` | 82 s (329 s CPU) | |
| 1 | `package` | 62 s (322 s CPU) | |
| 1 | `resolve` | 74 s (330 s CPU) | |
| 1 | `host` | 60 s (329 s CPU) | |
| 1 | `eval` | 65 s (351 s CPU) | |
| 2 | `lower_nominal` | 126 s (619 s CPU) | |
| 2 | `package` | 115 s (607 s CPU) | |
| 2 | `resolve` | 118 s (608 s CPU) | |
| 2 | `host` | 120 s (616 s CPU) | |
| 2 | `eval` | 120 s (610 s CPU) | |
| 3 | `lower_nominal` | 20 s (46 s CPU) | |
| 3 | `package` | 20 s (45 s CPU) | |
| 3 | `resolve` | 18 s (46 s CPU) | |
| 3 | `host` | 18 s (47 s CPU) | |
| 3 | `eval` | 19 s (48 s CPU) | |
