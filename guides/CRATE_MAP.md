# Where code goes when the rawr crate splits

Today's `rawr` lib (`src/`) becomes five workspace crates with no cycle
between them. This map says which crate each top-level module and each moved
symbol lands in, and how each edge that points up a tier is cut, and in which
phase of `.agents/minimap/split-rawr-crate.md`. Symbols are named by their
module path; line numbers drift. D1169 and D1170 decide the contested
placements; "Decided placements" points to them.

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
| `rawr-runtime` (`runtime/`) | values, the interpreter, a compiled program's model and native interop | `rawr-codegen`, `rawr-toml-edit`, `rawr-identity` (feature `rust-import`) |
| `rawr-resolve` (`resolve/`) | name resolution and checking of one program, and the compile error | `rawr-runtime`, `rawr-import` (feature `rust-import`) |
| `rawr-lower` (`lower/`) | the nominal lowering | `rawr-runtime`, `rawr-resolve`, `rawr-import` (feature `rust-import`) |
| `rawr-package` (`package/`) | packages, package resolution, imports and their accounting, the compile pipeline and the compile API | everything below, `rawr-import`, `rawr-identity`, `rawr-location` (feature `rust-import`) |
| `rawr` (`.`) | sessions, reload's scheduler, the debugger, the playground, the bins | everything below, `rawr-import` (feature `rust-import`, for the universe) |

`rawr-resolve` and `rawr-lower` depend on `rawr-import`, as D1171 allows: an
optional dependency that each crate's own `rust-import` turns on. The lowering
names 92 distinct importer paths in 35 files, and the rest of `resolve` names a
few, most of which D1170 moves up. Phase 3 stops rawr-import from rebuilding
on rawr edits, so an edit to rawr's crates rebuilds nothing in rawr-import. An
importer edit still rebuilds `rawr-resolve` and `rawr-lower`. The runtime's
checks run with `rust-import` on (D1171 condition 1).

A sixth crate, `rawr-identity`, is a leaf under both rawr-import and the
runtime. It holds the importer vocabulary the runtime stores (D1170.4). See
"Phase 9: the importer edges".

### `rawr-runtime`

**Modules, whole.** `access`, `ast`, `config`, `counted`, `counters`,
`crossing`, `defer`, `digest`, `edition`, `engine`, `eval`, `frames`,
`func`, `future`, `grain`, `hot`, `item`, `module`, `object`, `optimizer`,
`option`, `packages`, `parse`, `parser`, `piece`, `place`, `process`,
`receiver`, `redraw`, `reify`, `result`, `scope`, `serde`, `signature`,
`source`, `std_facade`, `std_table`, `stored`, `teller`, `tests`,
`tokenizer`, `type_def`, `types`, `value`.

**Modules, split.**

- `api`, without `files` and `script`, which go to `rawr-package`.
  `api::compile`, `api::eval` and `api::run` keep `Engine`'s runtime
  methods, which runtime code calls and which return `EvalAltResult`
  (D1169.2): `eval_ast`, `eval_ast_with_scope`, `eval_ast_with_scope_raw`,
  `run_ast`, `run_ast_with_scope`, `eval_binary_op`, `eval_fn_call`,
  `eval_fn_call_with_arguments`, `compile_legacy_script_with_scope_raw`
  and `compile_legacy_piece`. Their compile-from-source bodies are
  `package::Compiler`'s methods (Phase 7). `Engine::authorize` became
  `program::Authority::new(engine, executable)` in `rawr-package` (done,
  D1175.4). `api::hosted` holds the execution surface `Authority`'s body
  calls, which takes no metadata: `Engine::{call_hosted, eval_hosted,
  next_hosted}`, beside `AST::{kept_statics, machine_body}` in
  `ast::admission`, `Engine::origin`'s opaque `program::Origin` and a plain
  `pub` `GenerationId::issue` (done, D1175.5).
- `capability`, without its derive resolution (`resolve`, `Derive`,
  `Expanded`), which goes to `rawr-resolve` (Phase 8).
- `diagnostic`, without `adapter`, `arguments`, `arm`, `requirement`,
  `definition`, `implemented` and `code::private`, which go to
  `rawr-resolve`'s `resolve::report` (Phase 6). `requirement`, `definition`
  and `implemented` serve only `adapter`. `Report::from_resolution` and
  `from_parse`'s `Resolution` arm become free functions there (Phase 6), and
  `from_project` is `resolve::report::from_project`. `Report`, its rendering and its wire
  form stay (D1169.5).
- `features`, without the discovery that launches rustc. `Enabled`'s
  target is a plain `cfg::Target`, empty by default: no target option
  holds, and the runtime never launches rustc. `Engine::parse_unit` parses
  with no feature and no target option, and `Engine::parse_unit_with`
  takes a configuration the caller knows (done, D1176.3).
- `host`, without `image`, which goes to `rawr-package` (Phase 9).
  `image::outline`'s data (`Outline`, `Entry`, `Key`), which the lowering
  reads, stays in the runtime's `host` (D1170.4). The adapter tables' rows
  are the runtime's `host::structural::{Row, Kind}`, which prove nothing;
  `authenticate_structural` stays in `rawr-package` (done, D1176.4).
- `island`, without `run_tests`, which is `rawr-package`'s
  `package::test::published::run` (done, D1175.3). `island` holds the
  published program as `Shared<dyn program::Bound>` (`Current`, `Shared`,
  `publish`, `admit`), and `refusal` stays in it over the runtime facts
  `island::{Facts, Next}`, which `reload::Candidate::refusal` supplies
  (done, D1176.2).
- `program`, without `executable`, `authority`, `signatures`, `compile` and
  `Positions`, which go to `rawr-package` with `Executable`'s private
  construction (D1175.1, D1169.6). It gains `bound`, the runtime's
  `program::Bound` (under `rust-import`): a bound, authorized program's
  reads and calls, which `island` holds and `reload::BoundCatalog`
  implements (done, D1175.2). Every read of `resolve::Program` moved up
  (Phase 8 and
  Phase 11). See "program's parts".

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
  functions stay in `rawr-resolve`'s `type_ref`. A new reader of
  `resolved::Type` that only the compiler calls is a free function in
  `rawr-resolve`'s `type_ref`, not a method (D1170.1).
- `resolve::BUNDLED`, `BUNDLE_TAG` and `bundled_len` into `eval::data_check`,
  which reads them.
- `reload::live` as a new module `live`.
- `project::frontmatter` as `frontmatter`, and `project::cargo::features`
  with `project::cargo::cfg` as `features` with its child `cfg`.
- `package::test::panic` as a new module `harness`.
- `inspect::Unreadable`, `inspect::Undebuggable` and
  `inspect::name_undebuggable_with`, which generated adapters call, into
  `eval::debugger`.
- A runtime keep-alive, `keep::Keep`, in a module of its own (Phase 8,
  D1170.7). It replaced `package::import::runner::account::support::Owner`
  and `account::Receipt` wherever a runtime or lowering type held them:
  `host::runtime::Registry.imported_receipt`, `Executable`'s `kept`, the
  lowering's `Models`, and `host::ImportAllocation::support_owner`'s result.
  `Keep` is a newtype over a private `Arc<dyn Send + Sync>`, made by
  `Keep::new(Arc<T>)`. Its only method is `same_as`, which compares the two
  `Arc`s by pointer. `rawr-package` makes one `Keep` per original allocation
  (`support::Pending::transform`, `account::Receipt::into_keep`) and clones
  it, so `same_as` names the allocation, not a wrapper.
  `support::Completed::require(executable.kept())` is the identity check
  `Executable::retain_imported` was. `Keep` is not generic: nothing calls a
  method through it, so a type parameter would only spread through
  `Authority` and its holders and compile again in every crate that names
  them.

**Symbols still to move in.**

- `host::ImportAllocation` keeps its place in `host` and returns a
  runtime-owned error, `host::Error::Allocation` (Phase 9, D1170.7).

**Features.** `std`, `decimal`, `serde`, `unicode-xid-ident`, `metadata`,
`internals`, `debugging`, `browser-debugger`, `fuzz`, `grain`,
`wasm-bindgen`, `unstable`, `testing-environ`, `lock-counters`, `syntax`,
and `rust-import` (D1170.6). The runtime's `rust-import` gates its crate
interop code (`island`, `object`, `stored`, `piece`, the host registry's
crate parts) and pulls in no importer. It turns on `dep:thiserror`,
`dep:rawr_identity`, and `dep:serde` with `serde/std` and `serde/rc`. The
manifest says so beside the feature. There is no `native` feature.

**Extracted (Phase 10).** The crate is `runtime/`, package `rawr-runtime`,
`links = "rawr_runtime"`. Its build script makes the hashing seed and
digests its own sources and its parser sources; rawr's build script reads
them as `DEP_RAWR_RUNTIME_DIGEST` and `DEP_RAWR_RUNTIME_PARSER` (D1168.4).
Test helpers the crates above use are plain `pub` under its `test-fixtures`
feature (D1176.5). `missing_docs` is allowed: about 500 items became public
undocumented, which is open work. The edges this map missed, cut before the
move: rawr-tier reads of runtime fields (now accessors), struct literals of
runtime types (now `new`), and `NominalPattern::renewed`, now
`Models::renewed_pattern` in the lowering. No root macro crosses the crate
line, so `reify!`, `defer!` and `counted!` stay crate-local.

**Dependencies.** `smallvec`, `thin-vec`, `ahash`, `num-traits`,
`once_cell`, `bitflags`, `self_cell`, `futures-core`, `sha2`, `smartstring`,
`rawr_codegen`, `toml_edit`, `serde_json`, `annotate-snippets`, and the
optional `serde`, `thiserror`, `rawr-identity`, `syn`, `proc-macro2`,
`unicode-xid`, `rust_decimal`, `getrandom`, `arbitrary`,
`document-features`. Target dependencies: `stacker`, `libc`, `web-time`,
`js-sys`, `wasm-bindgen`, as the root manifest gives them today.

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

**Modules.** `resolve` (without `lower_nominal` and `package`, and without
what moved down), `method`, `layer`, `splice`, `project` (without
`frontmatter` and `cargo::features`). `resolve::native` and
`resolve::record` stay in `resolve` (D1170.3). `Program.native` holds a
`native::Capture`, about 10 signatures in `resolve` and `type_ref` name
`native::Site`, and `Program.natives` holds `record::Native`, which the
lowering reads. The lowering reads `Program`, `Script` and `Namespace`
through borrowing accessors, and adds a program's instances and reveals
its opaque outputs only through `resolve::instantiation` (D1178); the
instance tables are the lowering's (`lower_nominal::instances`), beside the
program in `Revealed`.

**Symbols it gains.**

- `resolve::compile` (Phase 6, D1169.1): the compile error,
  `resolve::compile::Error`, a `ParseError` or a `resolve::Error` reached
  through `kind()`. A leaf of `resolve::compile` holds the resolution
  message arms, moved verbatim from `ParseErrorType`'s `Display`.
  `LoweringFailure.error`, `package::Error`'s `Kind::Compilation`,
  `into_file_error`, `one_file` and `Script`'s `Refused` hold it.
- `resolve::report` (Phase 6, D1169.5): the resolution half of
  `diagnostic::adapter` as free functions, with `diagnostic`'s `arguments`,
  `arm`, `requirement`, `definition`, `implemented` and `code::private` as
  its children. An inherent `Report::from_resolution` can't leave the
  runtime, so it becomes a function here.
- `capability`'s derive resolution (`capability::resolve`, `Derive`,
  `Expanded`) as `resolve::derive` (Phase 8).
- `resolve::model` (Phase 8, D1170.2): the reads of `resolve::Program` that
  leave the runtime's `program`, as free functions: `Model::new`,
  `Model::mirroring` and `schema::Manifest::from_program` (done).
  `Signature::from_resolved`, `collect_callables` and `this_parameter` stay
  with `Executable` and the lowering, above it (D1175.1). Its tests hold the
  runtime's tests that need only `resolve::resolve` (D1176.5).
- One function that runs the last passes (definitions, methods, functions)
  and builds `Program` (Phase 11, D1170.3). `resolve::package` calls it
  instead of building a `Program` literal, so `Program`'s fields stay
  private.
- `write_renamed_modules`, `ORDERING_VARIANTS` and `collect_item_type_paths`
  from `resolve::package` into `resolve` (Phase 11, D1170.3).
- `features`' rustc discovery, as functions in `project::cargo`:
  `host_target`, `unit_target`, `unit_features`, `platform` and
  `outside_package` (no features, the host's options), for a source built
  outside any Cargo package. `cfg::Error` folds into `cargo::Error`. Every
  site that compiles for the host says so: the graph's packages without a
  unit, `Snapshot`'s one-file compile, the universe's sources,
  `project`'s module discovery, `polyglot::parameter_cfg`, and a crate
  copy's features (done, D1176.3).

**Features.** `rust-import` (turns on `rawr-runtime/rust-import`,
`dep:rawr_import`, `dep:rawr_identity` and `dep:serde`) and
`test-fixtures`. No code in it checks `debugging`, `decimal`, `metadata` or
`serde`, so it declares none of them.

**Dependencies.** `rawr-runtime` (without its default features), optional
`rawr-import`, `rawr-identity` and `serde`, `smallvec` and `serde_json`. It
names no `rawr-std-table`, `sha2`, `toml_edit` or `rmp-serde` item, so it
takes none of them.

**Extracted (Phase 12).** The crate is `resolve/`, package `rawr-resolve`,
`links = "rawr_resolve"`. Its build script digests its own sources, which
rawr's build script reads as `DEP_RAWR_RESOLVE_DIGEST` and folds into
`RAWR_BUILD_DIGEST` (D1168.4). `missing_docs` is allowed, as in the
runtime. `lower_nominal` waits in rawr as its top-level module
(`src/lower_nominal.rs`) for Phase 13, and names the resolver as
`rawr_resolve`. The edge this map missed was the lowering's reads and
writes of `Program`'s, `Script`'s and `Namespace`'s private fields, cut
before the move by D1178 (accessors, `resolve::instantiation` and
`lower_nominal::instances`). The runtime build lists rawr-resolve in
`config::COMPILER_PACKAGES`: a runner's profile optimizes it as rawr, and
`rawr_dependent` doesn't take it for a project crate. No generated runner
text names a resolver path, so it has no alias.

**Root file end state.** `resolve/src/lib.rs` is today's `src/resolve.rs`
without the `lower_nominal` and `package` declarations and the cell
re-exports, plus the declarations of `method`, `layer`, `splice`,
`project`, `compile`, `report`, `derive` and `model`.

### `rawr-lower`

**Modules.** `resolve::lower_nominal` without the symbols that moved down,
with `lower_nominal.rs` as the crate root. Its unit tests stay. The pipeline
tests (`language_tests`, `divergence_tests`, `rustc_code_tests`,
`collected_tests`, `reveal_tests`) move to `rawr-package`'s tests (Phase 11).

**What it names in import accounting.** Nothing in `account` (D1170.7). The
lowering's `Models` and `kept::Recording` hold the runtime's `Keep`
(Phase 8). It reads no imported native metadata: `lower_package_with_uses`,
`Executable::from_package_with_uses` and `lower_imported` receive the
carrier's identity, `Option<[u8; 32]>`, from `package::Compiler` and lend it
to the `Lowerings`, where `interface` asks `is_some()` and `Disk::known` keys
its cache by the value (D1174.4).

**Features.** `rust-import` (turns on `rawr-runtime/rust-import`,
`rawr-resolve/rust-import`, `dep:rawr_import`, `dep:rawr_identity`,
`dep:rmp-serde` and `dep:serde`), `debugging` and `decimal` (each turns on
the runtime's), and `test-fixtures` (turns on rawr-resolve's).

**Dependencies.** `rawr-runtime` (without its default features),
`rawr-resolve`, optional `rawr-import`, `rawr-identity`, `rmp-serde` and
`serde`, and `sha2`, `ahash`, `rawr-toml-edit` and `serde_json`.

**Extracted (Phase 13).** The crate is `lower/`, package `rawr-lower`,
`links = "rawr_lower"`, with `lower/src/lib.rs` as its root. Its build
script digests its own sources, which rawr's build script reads as
`DEP_RAWR_LOWER_DIGEST` and folds into `RAWR_BUILD_DIGEST` (D1168.4).
`missing_docs` is allowed, as in the runtime and the resolver. Only rawr
depends on it; it reaches rawr's package tier through `rawr_lower::` until
Phase 14. The edge this map missed was `Disk::new`'s read of
`env!("RAWR_BUILD_DIGEST")`, which only rawr's build script sets; it was cut
before the move by passing the digest down at run time: `Disk::new` takes
it, and `package::import` passes `import::BUILD`. The runtime build lists
rawr-lower in `config::COMPILER_PACKAGES` beside rawr-resolve. No generated
runner text names a lowering path, so it has no alias.

**Root file end state.** The parent described by
`guides/LOWER_NOMINAL_MAP.md`: the `mod` declarations, the imports that tie
the modules together, the `Parser` struct and its constructors.

### `rawr-package`

**Modules.** `package`, with `import::runner::account` whole (D1170.7),
`resolve::package` (with `kept`, `scope`, `tables`), `host::image` without
its outline data, `program::{executable, authority, signatures, compile}`
with `Positions` and `compile_authority` (D1169.6, D1175.1), `reload`
without `scheduler` (`Generation`, `Candidate`, `catalog`, `bound`,
`installation`, `source`; D1175.1), and from `api` the `files` and
`script` modules. The compile-from-source
methods are `package::Compiler`'s, in `package::compiler`, beside the free
functions `eval` and `run` (Phase 7). No `impl Engine` block is left in it:
`compile_imported` and `compile_imported_with_applications` are
`Compiler`'s, and the imported-native blocks became `resident::Owner`
(D1174).

**Symbols it gains.**

- `package::eval` (Phase 6, D1169.2): the error of the operations that
  compile and run, `package::eval::Error`, which is `Compile`,
  `Evaluation`, `Read`, or a source-identity failure with its typed cause.
- `package::Compiler`, the compile-API type, borrowing `&Engine`
  (Phase 6, D1169.7). Phase 6 adds it with its final error types and moves
  the callers to it once. Phase 7 moves the bodies and the remaining
  high-tier `impl Engine` blocks without changing a caller-facing
  signature. It lends `Option<&account::Native>` under `rust-import`:
  `Compiler::new(&Engine)` lends none, and only `resident::Owner::compiler`
  lends one (D1174.2).
- `package::import::resident::Owner` (D1174.1), `Clone`: the shared engine
  and its `account::Native`, made by `Owner::new(engine, native)`. It gives
  `engine()`, `engine_mut()`, `native()` and `compiler()`, and compiles a
  runner's saves (`compile_resident`) and a universe's snippets
  (`compile_covered`). `runner::Runtime::begin(&Owner)` begins a runtime,
  and `account::Native::reconstruct` makes a replacement compiler's native.
  Runners and `universe::Universe` hold an `Owner`, and
  `universe::Bindings::engine` returns one.
- `reload::{Generation, Candidate, BoundCatalog, installation::Bootstrap,
  source}`, which the compile pipeline makes and binds (D1175.1).
  `Bootstrap::{publish, admit}` hand the runtime's `island` the bound
  catalog as a `program::Bound` and set the panic locator through
  `diagnostic::locate_panics_with`; `Candidate::refusal(&Generation)`
  supplies `island::refusal`'s facts (done, D1175.3, D1176.2).
- `program::Authority::new(engine, executable)`, which replaced
  `Engine::authorize` (done, D1175.4). `Authority`'s body calls only the
  runtime's execution surface (`api::hosted`, `ast::admission`,
  `Engine::origin`).
- `inspect::Located`, which `Executable::located` makes. It keeps the
  `account::Native` of the compile that placed it, which the
  `inspect::Program` it makes pairs with the engine a pause runs on
  (D1174.2).
- `Executable` and its private construction, whole: the lowering's
  `Output`, `Location` and `closure::Callable` stay in `rawr-lower`, and
  `collect_callables`, `retain_locations` and `Signature::from_resolved`
  move with `Executable` (D1175.1, which cancels D1170.2's moves down and
  its assembly bundle).
- `package::test::published::run`, which was `island::run_tests`: it calls
  the published program through `program::Bound::invoke` (done, D1175.3).
- `package::runtime_tests`, the runtime's tests and doc examples that
  compile their program, each in a module named for the runtime module it
  tests (`examples`, `family`, `future`, `island`, `limits`, `parser`,
  `site`, `slot`). The runtime's tests that need only `resolve::resolve`
  are `rawr-resolve`'s, under `resolve::model` (`model_tests`,
  `migration_tests`, `nominal_tests`, `registry_tests`) (done, D1176.5).
- The free function that replaces
  `From<facade::Form> for host::type_def::Form` (`runner::form`), since an
  impl of neither crate's type can live here.
- `native::Capture::from_graph`, as a constructor from the dependency
  aliases (Phase 11, D1170.3).
- A holder of the kept resolutions beside `Lowerings`, which takes
  `Lowerings.resolutions` (Phase 11, D1170.3).
- A newtype that gives `rawr_import::contract::Allocation` the runtime's
  `host::ImportAllocation` (Phase 9). `account::Attempt` and
  `support::Pending` keep their `ImportAllocation` impls, since they are
  this crate's types.

The test helpers the top tier's tests read are the `fixtures` modules
`compile::captured::fixtures` (the iced and native facades, `compiler`,
`preview_runtime`, `structure`) and `import::runner::account::fixtures`
(`carrier`, `carrier_entries`, `carrier_bytes`), plain `pub` under
`test-fixtures` (done, D1176.5).

**Features.** `rust-import` (turns on the runtime's, `rawr-resolve`'s and
`rawr-lower`'s, and `dep:rawr_import`, `dep:rawr_identity`,
`dep:rawr_location`, `dep:thiserror`, `dep:rmp-serde`, `dep:serde`),
`syntax`, `internals` and `grain` (each turns on the runtime's),
`debugging` (turns on `internals`, the runtime's and `rawr-lower`'s), and
`test-fixtures` (turns on the test fixtures of the crates below and
rawr-import's). `rust-import-driver` and `rust-import-driver-tests` stay
`rawr`'s: only `tests/` checks them.

**Dependencies.** Everything below, optional `rawr-import`,
`rawr-identity`, `rawr-location`, `thiserror`, `rmp-serde` and `serde`,
and `ahash`, `once_cell`, `futures-core`, `sha2`, `rawr-toml-edit` and
`serde_json`.

**Extracted (Phase 14).** The crate is `package/`, package `rawr-package`,
with `package/src/lib.rs` as its root. Its build script is rawr's former
one: it digests its own sources and codegen's, with the runtime's, the
resolver's and the lowering's digests, into `RAWR_BUILD_DIGEST` (D1168.4),
and its cell encoding into `RAWR_PARSER_DIGEST`. Since the importer split's
Phase 13 it reads no importer source: the digests of `rawr-std-table`
(`DEP_RAWR_STD_TABLE_DIGEST`, D1173.5) and, under `rust-import`, of the
importer vocabulary and model (`DEP_RAWR_IMPORT_VOCABULARY_DIGEST`,
`DEP_RAWR_IMPORT_MODEL_DIGEST`) join it (D1171 condition 4, D1172.6), so a
pipeline or generator edit keeps it. It has no `links` key: no crate above reads its
digest, and `rawr` has no build script. `missing_docs` is allowed, as in
the crates below. The embedding API's root items (`eval`, `run`,
`eval_file`, `run_file`, `Func`, `Parameters`, `Script`) are its root
re-exports, and `compiler.rs` names the error module as `crate::eval`
beside the `eval` function. The edges this map missed were cut before the
move: `inspect::Located` made the top tier's `inspect::Program`, which
paired an engine with a native through the package-private
`Compiler::lending` (now `Located::compiler`, D1174.2, and
`Program::of`/`from_located`); and the top tier's tests called helpers
inside the package tier's test modules (now the `fixtures` modules). The
runtime build lists rawr-package in `config::COMPILER_PACKAGES`, and
generated runner text reaches it as `__rawr_package`.

**Root file end state.** `package/src/lib.rs` is the former `package`
module's file plus the declarations of `api`, `host`, `inspect`, `program`
and `reload` and the embedding API's re-exports.

### `rawr`

**Modules.** `universe`, `reload::scheduler` (D1175.1), `inspect` (without
`Located` and the adapter hooks),
`repl`, `play`, `src/bin/*`, `tests/`, `benches/`.

**Features.** `default`, `std`, and each feature above forwarded under the
same name to the crates that check it, so generated runner manifests that
enable `debugging`, `rust-import` and `std` keep working. Its `rust-import`
turns on the runtime's and `rawr-package`'s and its own optional
`rawr-import` and `thiserror`, which the universe names.

**Extracted (Phase 14).** `rawr` holds only the top and has no build
script. It re-exports nothing (D1168.2). Its dependents name the
narrowest crates: `cli` takes `rawr-package` (with `syntax`) beside `rawr`
(with `debugging`); `import-cli`, `watch` and `play` take `rawr-package`
beside `rawr`; `web`, `benches/locks`, codegen's tests,
`codegen/tests/custom_root` and `examples/rules` take `rawr-package` alone;
`fuzz` takes `rawr-runtime` alone; `play/snippet`, which used nothing of
`rawr`, takes neither.

**Root file end state.** `src/lib.rs` holds the crate docs and the module
declarations. Bins, tests and dependents name the lower crates directly.
The `extern crate` aliases live in generated code (see "Generated code").

## program's parts

| Part | Tier | Why |
|---|---|---|
| `origin` | runtime | `Engine.origin` holds `origin::Slot`, and `Engine::origin` returns the opaque `Origin` (D1175.5). |
| `path` | runtime | `item` and `type_def` build `program::Path`. |
| `schema` | runtime | `KindParts.schema`, `host::projection`, `host::structural` and `future::runtime` hold `schema::Fingerprint`. `Manifest::from_program` moved up to `resolve::model::manifest`. |
| `construction` | runtime | `types::nominal` returns `construction::Error`. |
| `model` | runtime | `types::nominal`, `host::runtime`, `place::statics` and `island` read `Model` and `model::island`, and `Model` stores resolved types in its fields. `Model::new` and `Model::mirroring` moved up to `resolve::model` (done): the runtime's `Model::new` takes the declared types (`Declared`, `Layout`, `Field`, `Variant`) and the universe's `Crossed` names, then `with_associated`, `with_members`, `with_inputs` and `with_mirrored`, so the members read from the partly built model come after it. |
| `hosted` | runtime | It names only `host`, `future::facade` and `origin`. `AST.host` then needs no cut. |
| `bound` | runtime | `program::Bound`, a bound, authorized program's reads and calls: `island` holds `Shared<dyn Bound>`, and `reload::BoundCatalog` implements it. It has no constructor and no downcast, and implementing it makes no executable (D1175.2). |
| `authority` | `rawr-package` | It holds an `Executable` and is made by `Authority::new(engine, executable)` (D1175.4). Its body calls the runtime's execution surface: `Engine::{call_hosted, eval_hosted, next_hosted}`, `AST::{kept_statics, machine_body}`, `Engine::origin` (D1175.5). |
| `executable` | `rawr-package` | Its fields and constructors stay private to the module that consumes one `resolve::Program`, with `collect_callables` and `retain_locations` (D1175.1). |
| `signatures` | `rawr-package` | Only `api::script` and `package::compiler` read it. `Signature::from_resolved` moves with `Executable` (D1175.1). |
| `generation` | runtime | `GenerationId` is a counter that `Model` holds. `GenerationId::issue` is plain `pub` (D1175.5). |
| `source` | runtime | `type_ref::Opaque` and `Executable` hold `source::Id`. |
| `error`, `termination` | runtime | They name only `ParseError`, `item` and `std_facade`. |
| `compile` | `rawr-package` | After Phase 6 its `Compilation` variant holds a `resolve::compile::Error`. It moves with `compile_authority`, its only producer (D1169.6). |

`Executable` and `Authority` live in `rawr-package` with their private
construction, so D27–D28's pairing holds by type: no crate pairs a lowering
with another compile's proofs. The runtime reaches a bound program only
through `program::Bound`, which confers no authority (D1175, which amends
D1170.2 after its stop condition fired).

## Other placements

- **`grain`** goes to `rawr-runtime` under its `grain` feature. It names
  only `ast`, `types`, `tokenizer`, `eval`, `func`, `engine` and `config`.
  Its `rawr::config` and `rawr::grain` paths become `crate::` or
  `rawr_runtime::` paths in the extraction commit.
- **`project`** goes to `rawr-resolve`. `frontmatter` and
  `cargo::features` with `cargo::cfg` moved down first (Phase 5), because
  the tokenizer and the parser read them. `project.rs`'s call to
  `package::polyglot::declarations` is an edge (Phase 11).
- **`features`** keeps configuration facts and predicates in the runtime.
  The discovery that launches rustc moved up to `project::cargo` (done,
  D1176.3).
- **`harness`** is renamed for its concern when it becomes public beside
  `package::test::harness`, inside Phase 10's re-pathing (D1170.5).
- **`item`** goes to `rawr-runtime`. It names no `program::Authority`
  (done, D1175).
- **`diagnostic`** goes to `rawr-runtime`, split as "rawr-runtime" says.
- **`From<facade::Form> for host::type_def::Form`** becomes the free
  function `package::import::runner::form` in `rawr-package` (Phase 9).
  `host::type_def::Form` is a runtime type and `facade::Form` an importer
  type, so after the split no crate may hold the impl.
- **`api::formatting`, `api::limits`, `api::options`, `api::deprecated`,
  `api::default_limits`** stay with `api` in the runtime.
- **`reload`** splits: `live` down to the runtime, `Generation`,
  `Candidate`, `catalog`, `bound`, `installation` and `source` down to
  `rawr-package`, and `scheduler` stays in `rawr` (D1175.1). `Candidate`
  holds `Arc<Generation>` and the catalog, and `Candidate::bind` returns
  the `Bootstrap`, so they go together.
- **`inspect`** stays in `rawr`, except `Located` (to `rawr-package`) and
  the adapter hooks (to the runtime).
- **`signature`** goes to `rawr-runtime`, since `item::Value` holds a
  `signature::Fingerprint`.
- **`parse`** goes to `rawr-runtime`, since the parser builds `parse::Unit`.
  Its `resolve::block::contains` and `resolve::resolve` uses are edges.
- **`package::import::runner::account`** stays whole in `rawr-package`
  (D1170.7). Its `Native::decode` and `reconstruct` return `runner::Error`,
  which is in the same crate.
- **`lib.rs`'s inline `cow` module** disappears. Generated code names
  `std_value::cow::text` in the runtime.

## lower_nominal's runtime values

Each symbol below is called from the runtime. It moves to the runtime
module named, under the new parent `std_value`. Symbols not named stay in
the lowering. Phase 5 moved every row except `narrow` and `Location`;
Phase 8 moved `narrow` (D1176.1), and `Location` stays in the lowering
(D1175.1).

| From | Symbols that move | To | What they read in the lowering |
|---|---|---|---|
| `cow` | `Value`, `text` | `std_value::cow` | nothing; its std path checks stay |
| `counted` | `Counted`, `Link`, `link`, `native`, `new`, `pointee`, `value`, `weak`, `is_weak`, `std_weak` | `std_value::counted` | `option`, `result`, `host::item`; its `Requirement` checks stay |
| `lazy` | `Items`, `is`, `next`, `invoke` | `std_value::lazy` | `range::next`, `future::{Poll, Frame}` |
| `range` | `Open`, `Kind`, `Bounds`, `parts`, `read`, `new`, `next`, `steps`, `empty`, `stepped_item` | `std_value::range` | `ty` (the element's `Ty`); that use becomes a parameter or stays with a lowering-side wrapper |
| `cell` | `Cell`, `made`, `cell_new`, `cell_held`, `cell_lock`, `is_cell` | `std_value::cell` | `crossing::StdOf`, `island::place`, `func::waited_*` |
| `thread` | `Receiver` (and `Receiver::values`) | `std_value::thread` | `entry::HiddenSend` moves with it |
| `wide` | `Wide`, `wide_range`, `wide_operator`, `wide_binary` | `std_value::wide` | `op::PreludeOp` (the operator's name); that use becomes a plain enum in `wide` |
| `op`, `operator` | `narrow`, `cast_value` (as `cast`) | `std_value::narrow`, beside `wide` (done, D1176.1) | `ty::Int`'s kind facts, which `std_value::int::Kind` now holds |
| `wide` | `store`, `kind_value` | `std_value::wide`, over `int::Kind` (done, D1176.1) | nothing |
| `ty` | `Int`'s twelve concrete kinds, the kind-code table and the named codes (`WIDE_I128`, `UNSIGNED_SOURCE`, …) | `std_value::int` as `Kind` and constants (done, D1176.1); `Int` keeps its thirteen variants and its serde form, and projects onto `Kind` (`Int::kind`, `From<Kind>`) | nothing |
| `op` | `NARROW` | `naming` | nothing |
| `builtin_method` | `slice_window` | `std_value::slice` | nothing |
| `compare` | `equal_value` | `std_value::compare` | nothing |
| `tokens` | `lex_rust`, `token_text_in`, `location_calls`, `location_origins` | `tokenizer`'s new child `rust` | `resolve::Unsupported` for one message; it becomes the caller's |
| `naming` | `function_display_name`, `private_function_name`, `PRIVATE_METHOD` | `naming` | `item::Key` |
| `drops` | `GLUE` | `naming` | nothing |

`compare_value` stays in the lowering. It reads the lowering's `Models`, and
no runtime module calls it.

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
| `types::parse_error` | `resolve::Error` and its 90 variants and constants | `ParseErrorType::Resolution` goes; `resolve::compile::Error` holds a `ParseError` or a `resolve::Error`, and `EvalAltResult::ErrorParsing` holds runtime parse failures only (D1169.1, D1169.3) | 6 |
| `types::parse_error` | `diagnostic::{Report::from_parse, Source::new, render}` | none: `diagnostic` is runtime | — |
| `parser::item` (`parse_macro_rules`) | `resolve::Error::Macro` | a `macro_rules!` definition error is a `ParseErrorType::Unexpected` with a new `note: Option<String>` (D1169.4) | 6 |
| `parser::item` (`parse_type`) | `resolve::std_path::experimental_never` | `!` as a type is `ParseErrorType::ExperimentalNever(Span)` with E0658; its note is one runtime constant that `std_path::experimental_never` also reads (D1169.4) | 6 |
| `parser::item` | `resolve::std_trait::is_operator` | done: `std_table::is_operator` reads only the table's trait names, not the resolver's written traits | 6 |
| `types::nominal` | `program::schema::Fingerprint`, `program::model::{Model, Construction}`, `program::construction::Error` | none: runtime | — |
| `types::nominal` | `resolve::type_ref::{Type, Target, UNSIZED_STR}` | move down (`resolved`) | 5 |
| `types::nominal`, `types::dynamic`, `types::error` | `lower_nominal::{counted, lazy, cow, function_display_name}` | move down (`std_value`, `naming`) | 5 |
| `types::nominal::roots`, `future::runtime` | `reload::live::live` | move down (`live`) | 5 |
| `ast::ast` | `program::hosted::Hosted` | none: runtime | — |
| `engine` | `program::origin::{Origin, Slot}` | none: runtime | — |
| `engine` | `package::import::runner::account::Native` (`imported_native`) | done: the field is gone; `package::import::resident::Owner` holds the shared engine and its `Native`, and `package::Compiler` lends it only when an `Owner` made it (D1174) | 7 |
| `engine` | `api::{limits, options, default_limits}` | none: runtime | — |
| `eval::data_check` | `resolve::bundled_len` | move down | 5 |
| `eval::stmt`, `eval::view` | `lower_nominal::{NARROW, slice_window, cow}` | move down | 5 |
| `eval::threads`, `island::panic` | `diagnostic::{located, hooked, panic_message, Report}` | none: runtime | — |
| `func::builtin` | `lower_nominal::{wide_operator, wide_range}` | move down | 5 |
| `parser`, `parser::item`, `parser::item_macro` | `resolve::macro_rules`, `resolve::macros::sites` | move down | 5 |
| `parser::item`, `parser::item_macro`, `splice` | `lower_nominal::{lex_rust, token_text_in, location_calls, location_origins}` | move down (`tokenizer::rust`) | 5 |
| `parser`, `parser::item` | `project::cargo::features` | move down (`features`) | 5 |
| `tokenizer` | `project::frontmatter::read` | move down (`frontmatter`) | 5 |
| `parser`, `parser::item` | `parse::Unit` | none: runtime | — |
| `parse` | `resolve::resolve` | done: it was a doc link; `Unit`'s doc says the compiler resolves it | 8 |
| `host::item` | `resolve::macro_rules::Rules` | move down | 5 |
| `host::runtime::type_ref`, `program::model`, `program::model::island`, `program::signatures` | `resolve::type_ref::{Type, Target, Argument, is_native_trait, substitute_parameters}` | move down (`resolved`) | 5 |
| `program::model` | `resolve::{Program, item::Kind}` (`Model::new`, `Model::mirroring`) | done: `resolve::model::{new, mirroring}` build a `Model` from the parts they read, over the runtime's staged constructor (D1170.2) | 8 |
| `program::model`, `crossing` | `lower_nominal::{counted, cell, range, is_cell}` | move down | 5 |
| `host::value` | `lower_nominal::equal_value` | move down | 5 |
| `host` | `package::crate_source::REGISTRY` | move down (`naming`) | 5 |
| `host::image::entry` | `package::import::runner::{Error, shape, imported_type, signature, item_definition, ty, impl_header}` | move up: `host::image` goes to `rawr-package`; the registry asks a `host::Source` trait object for a root's entries | 9 |
| `host`, `host::facade`, `host::runtime` | `host::image::Held` (fields of the registry, the facade and the runtime registry) | inversion: the runtime's `host::Source` trait object, which `rawr-package`'s `host::image` fills | 9 |
| `host::runtime` (`Registry.imported_receipt`) | `package::import::runner::account::Receipt` | done: the field holds `Keep` (D1170.7) | 8 |
| `host` (`ImportAllocation::support_owner`) | `package::import::runner::account::support::Owner` | done: it returns `Option<Keep>` (D1170.7) | 8 |
| `capability` | `resolve::{item, std_path, type_ref, Error, Expansion, LocatedError, attribute::unknown, full_type_name}`, `package::{expansion_path, snapshot::Snapshot}` | done: derive resolution (`resolve`, `Request`, `Derive`, `Loaded`, `Expanded`, `type_supports`, `compares_with_self`, `builtin_supports`) and its tests are `resolve::derive`; `capability` keeps `Kind`, `Set` and `Fingerprint`, and `Set` gained `BitOrAssign` and `BitAnd` | 8 |
| `item` | `signature::Fingerprint` | none: runtime | — |
| `island` | `reload::installation::Bootstrap`, `inspect::Located`, `program::Authority` | done: `island` holds `Shared<dyn program::Bound>`; `Bootstrap::{publish, admit}` hand it over and set the panic locator through `diagnostic::locate_panics_with` (D1175.2, D1175.3) | 8 |
| `island` | `reload::{Generation, Candidate}` (`refusal`) | done: `refusal` stays in `island` over `island::{Facts, Next}`, which `reload::Candidate::refusal` supplies (D1176.2) | 8 |
| `island` | `package::test::{harness, Test}` (`run_tests`) | done: moved up to `package::test::published::run`, which calls the published program through `Bound::invoke` (D1175.3) | 8 |
| `island`, `std_facade::panic` | `package::test::panic::{hook, print}` | move down (`harness`) | 5 |
| `island` | `package::crate_source::is_name` | move down (`naming`) | 5 |
| `island`, `program::authority` | `lower_nominal::{lazy, function_display_name, GLUE}` | move down | 5 |
| `program::executable` | `lower_nominal::{Output, closure::Callable}` | none: `executable` is `rawr-package`'s, above the lowering (D1175.1 cancels D1170.2's move down) | — |
| `program::executable` | `lower_nominal::{reveal, with_uses, ImportedOutput, Lowerings}`, `package::compile::steps`, `package::import` | none: `executable` is `rawr-package`'s (D1175.1) | — |
| `program::executable` | `resolve::Program` (`from_resolved_at`, `collect_callables`) | none: `collect_callables` stays with `Executable` in `rawr-package` (D1175.1) | — |
| `program::executable` | `package::import::runner::account::support::{Owner, Completed}` | done: `Executable` keeps `Option<Keep>`, and `retain_imported` became `support::Completed::require(executable.kept())` in `rawr-package` (D1170.7) | 8 |
| `program::executable` | `inspect::Located` | none: `Executable::located` and `Located` are both `rawr-package`'s (D1175.1) | — |
| `program::executable` | `lower_nominal::private_function_name` | move down (`naming`) | 5 |
| `program::signatures` | `resolve::item::Function` (`Signature::from_resolved`) | none: `signatures` is `rawr-package`'s (D1175.1) | — |
| `program::schema` | `resolve::Program` (`Manifest::from_program`) | done: `resolve::model::manifest` reads the program's members and calls the runtime's `Manifest::new(types, members)` (D1170.2) | 8 |
| `program::schema` (`for_struct`, `for_enum`) | `resolve::item::{Struct, Enum}` | done: they take the key, the header and the members' names and types, and `resolve::model::{struct_schema, enum_schema}` read them from the items | 8 |
| `program::compile` | `resolve::compile::Error` (once Phase 6 lands) | move up: the module goes to `rawr-package` with `compile_authority` (D1169.6) | 6 |
| `std_facade::io` | `cow::text` | move down (`std_value::cow`) | 5 |
| `std_facade::path` | `lower_nominal::cow::Value` | move down | 5 |
| `packages::iter_basic` | `lower_nominal::thread::Receiver` | move down | 5 |
| `diagnostic::adapter` | `resolve`, `program::Positions`, `project::Error` | move up: its resolution half becomes free functions in `resolve::report` (D1169.5); done for `from_project`, now `resolve::report::from_project` | 6, 8 |
| `diagnostic::{arguments, arm}` | `resolve::{Arguments, Missing, Arms}` | move up (`resolve::report`) | 6 |
| `diagnostic::requirement` | `resolve::{Requirement, Site}` | move up with `adapter` (`resolve::report`); `definition` and `implemented` go with it, since only `adapter` uses the three | 6 |
| `diagnostic::report` | `resolve::macro_rules::written` | none after `macro_rules` moves | 5 |
| `signature` | `resolve::type_ref::Type` | move down | 5 |
| `signature` (`Fingerprint::function`) | `resolve::item::Parameter` | done: it takes the parameters' types, which each caller reads from its own items | 8 |
| `api::{compile, eval, run, files, script}` | `package::compile`, `layer`, `parse`, `project`, `reload` | move up: the compile-from-source bodies are `package::Compiler`'s; `api::{compile, eval, run}` keep only `Engine`'s runtime methods, and `api::{files, script}` go to `rawr-package` whole | 7 |
| 37 `impl Engine` blocks | — | the runtime keeps those in `api` (with the runtime methods of `api::{compile, eval, run}`), `eval`, `func`, `engine`, `optimizer`, `parser`, `tokenizer`, `serde::metadata`, `host::export`, `program::hosted`. Phase 6 added `package::Compiler` with the final error types; Phase 7 moved onto it the compile-from-source bodies of `api::{compile, eval, run, files}` and `compile_package`, `compile_package_with_positions`, `compile_package_tests`, `compile_package_executable` and the three `compile_package_snapshot*`, each caller moving once (D1169.7), and `api::script`'s block became `Program::call`. The two blocks in `package::import` became `Compiler`'s (`compile_imported`, `compile_imported_with_applications` and the check's `installed`). The blocks in `package::import::resident`, `package::import::runner` and `account` became `resident::Owner`'s (`new`, `compile_resident`, `compile_covered`), `runner::Runtime::begin` and `account::Native::reconstruct` (D1174), so no package-tier `impl Engine` block remains | 6, 7 |
| `engine`'s `pub(crate)` fields | read from other modules | accessor | 4 |

### Edges Phase 5 left in place

Phase 5 booked these and did not move them. Each is cut as below.

| From | To | Cut | Phase |
|---|---|---|---|
| `eval::slot::run` | `lower_nominal::narrow` | done: `std_value::narrow::narrow`, over `std_value::int::Kind` (D1176.1) | 8 |
| — | `lower_nominal::compare_value` | none: it reads the lowering's `Models`, and no runtime module calls it | — |
| `program::executable` (`locations`) | `lower_nominal::Location` | none: `executable` is `rawr-package`'s (D1175.1) | — |
| `program::executable` (`collect_callables`) | `lower_nominal::this_parameter` | none: `collect_callables` stays with `Executable` in `rawr-package`; `this_parameter` becomes `pub` in `rawr-lower` at Phase 13 (D1175.1) | 13 |
| `parse` | `resolve::block::contains` | done: `parse::contains`, a span test | 8 |
| `diagnostic::code` (`borrow`) | `resolve::borrowck::LIFETIME` | done: `diagnostic::code::LIFETIME`, a string constant | 6 |
| `diagnostic::implemented` | `resolve::forced_trim::trimmed` | move up: `implemented` goes to `resolve::report` with `adapter`, its only user, and `forced_trim` stays in `rawr-resolve` | 6 |
| `diagnostic::code` (`private`) | `resolve::Private` | move up: `code::private` goes to `resolve::report`, since only `adapter` calls it | 6 |

### The runtime's importer edges

| From | To | Cut | Phase |
|---|---|---|---|
| `host::image`, `host::image::{entry, lookup, outline}` | `surface::facade::{Macro, image::{Image, Facade, Kind}}`, `test_fixture::runner_foreign_facade_plan` | move up with `host::image`; the outline data stays in `host` | 9 |
| `host`, `host::{facade, family, item, path, signature, type_def, type_ref, runtime}` | `surface::Error` (`Allocation`, `AdapterPlan`) as `try_clone`'s and `try_fingerprint`'s error | a runtime-owned error, `host::Error::Allocation`; `rawr-package` maps it | 9 |
| `host` | `contract::Allocation` (`ImportAllocation` impl) | the impl becomes a newtype's in `rawr-package`, beside `account` | 9 |
| `host::type_def` (`ImportedSelector`), `host::item`, `host::defined`, `host::family`, `future` tests | `surface::identity::{Selector, Definition, Field, Form}` | the contract crate (`rawr-identity`) | 9 |
| `host::type_ref` | `classify::representability::object::{Pointer, Auto}` | the contract crate | 9 |
| `host::item` | `classify::representability::signature::Scope` | the contract crate | 9 |
| `host::family` | `classify::representability::ownership` | the contract crate | 9 |
| `host::facade` | `classify::representability::signature::Outputs` | move up: the function that reads it converts a facade plan and goes to `rawr-package` | 9 |
| `host::defined` | `surface::opaque::declared` | the contract crate (a function of `&str`) | 9 |
| `program::model` (`Model::new`) | `universe::enabled` | done: moved up with `Model::new` (`resolve::model::new`'s `crossing`) | 8 |
| `crossing` | `universe::set` | move up: `rawr-package` calls it where the runtime called it, or the runtime keeps its own flag that `rawr-package` reads | 9 |

### `rawr-resolve`'s edges

| From | To | Cut | Phase |
|---|---|---|---|
| `resolve` (`lower_resolved`, `imported`, `reveal`) | `lower_nominal::{lower, reveal, imported, Output, ImportedOutput, Lowerings, CarriedInstance, ImportedUse, runtime_entry}` | done: the package tier lowers through `Executable` and the lowering directly, and the check's reveal is `package::import`'s `lower_imported`; `ImportedUse` and its function and mapper uses moved down as `resolve::imported_use`; `CarriedInstance` holds the lowering's `Ty`, so `Instances.added` and `Instances.carried` moved up into the reveal's `Readings` instead; `runtime_entry` moved down into `resolve` | 11 |
| `resolve` | `lower_nominal::cell::Cell` and `cell_*` re-exports | move down (`std_value::cell`) | 5 |
| `resolve` | `lower_nominal::counted::std_weak` | move down | 5 |
| `resolve::macro_rules` | `lower_nominal::lex_rust` | both move down | 5 |
| `resolve::item`, `resolve::type_ref`, `resolve::borrowck` | `lower_nominal::*` | done: only doc comments named it; the differential harness moved up (below) | 11 |
| `resolve::package` (whole) | `package::{graph, source, snapshot, Graph, compile::steps, crate_source, instances::key, island::BIN}` | done: it is `package::resolution`, with `kept`, `scope` and `tables` | 11 |
| `resolve` | `resolve::package::{write_renamed_modules, ORDERING_VARIANTS, collect_item_type_paths}` | done: the signature walks are `resolve::signature_path`, and `ORDERING_VARIANTS` sits beside `resolve::std_ordering` | 11 |
| `resolve::native` (`Capture::from_graph`, `Site`) | `package::{Graph, source::Id}` | done: `Capture::new` takes the crate aliases, which `package::Graph::native_capture` passes, and a `Site` reads its scope's own names through the caller's `&dyn Fn(&str) -> bool` (D1170.3) | 11 |
| `resolve::borrowck::differential` | `package::{Graph, Error}` | done: it is `package::resolve_tests::borrowck` | 11 |
| `resolve::extern_prelude` | `package::graph::Package` | done: `Prelude::new` takes `Package::dependency_aliases` | 11 |
| `method` | `lower_nominal::PRIVATE_METHOD` | move down (`naming`) | 5 |
| `layer` | `package::Graph::load` | done: `Facts::of` and `Sheet::update` take a `layer::Loaded`, which `package::Graph` implements; the graph tests are `package::resolve_tests::layer` | 11 |
| `project` | `package::polyglot::declarations` | done: `polyglot` is `project::polyglot`; its `generic_items`, which reads `crate_source`, moved to `crate_source::generic` first | 11 |
| everything | `package::compile::steps::next` | done: `resolve::steps` | 11 |
| `derive` | `package::expansion_path` | done: `resolve::derive::expansion_path`; derive's graph tests are `package::resolve_tests::derive` | 11 |
| `resolve` (tests) | `program::Executable` | done: the allocation-order test is `package::resolve_tests::allocation` | 11 |

### `rawr-lower`'s edges

| From | To | Cut | Phase |
|---|---|---|---|
| `entry`, `imported` | `package::compile::steps::next` | done: `resolve::steps` | 11 |
| `body`, `construct` | `package::ENTRY_MODULE`, `package::crate_source::{literal, updated}` | done: the lowering's `naming` holds `ENTRY_MODULE`, `literal` and `updated` | 11 |
| `imported`, `demand`, `interface`, `dispatch`, `models`, `body`, `provided` | `package::crate_source::{is_binding, is_inherent, is_name, is_provided, provided, provided::SELF_TYPE}` | move down (`naming`) | 5 |
| `models` (`Models._imported_owner`), `kept` (`Recording::support_owner`) | `package::import::runner::account::support::Owner` | done: they hold `Keep` (D1170.7) | 8 |
| `interface`, `disk` | `Engine::imported_native()` (`is_some`, `carrier().identity()`) | done: the lowering's entries take the carrier's identity, `Option<[u8; 32]>`, from `package::Compiler` and lend it to the `Lowerings` (D1170.7, D1174.4) | 7 |
| `kept` | `package::Graph`, `resolve::package::{resolve_kept, resolve_captured, Failure}` | done: the captured compile resolves its graph itself | 11 |
| `kept` (`Lowerings.resolutions`) | `resolve::package::Resolutions` | done: `package::import::resident::Cache` holds them beside its `Lowerings` (D1170.3) | 11 |
| `kept`, `interface` | `host::image::{Held, Outline::new, outline::Key::of}` | `Outline`, `Entry` and `Key` stay in the runtime's `host`; `Outline::new` and `Key::of`, which read `Held`, go up with `host::image`, and the lowering gets the outline through the runtime's `host::Source` trait object (D1170.4) | 9 |
| `interface` | `resolve::record::Native` | none: `resolve::record` stays in `rawr-resolve` | — |
| `disk` (`Disk::new`) | rawr's build script's `RAWR_BUILD_DIGEST` | done: `Disk::new` takes the build's digest, and `package::import` passes `import::BUILD` | 13 |
| pipeline tests | `package::*` | done: `package::lowering_tests`; the tests that compile nothing stay, and what both read is the lowering's `#[cfg(test)]` `fixtures` (D1176.5) | 11 |

### `rawr-package`'s edges

| From | To | Cut | Phase |
|---|---|---|---|
| `package::compile`, `package::compile::captured`, `package::import::resident` | `reload::Candidate`, `Candidate::from_package_plain` | move down (`Candidate` to `rawr-package`) | 11 |
| `package::compile`, `package::import`, `package::error` | `reload::source::{Graph, Snapshot, Error}` | move down (`reload::source` to `rawr-package`) | 11 |
| `resolve::package` (the `Program { .. }` literal) | `resolve::Program`'s private fields | done: `Program::assemble` (`resolve::assembly`) runs the last passes over `assembly::Parts` (D1170.3) | 11 |
| `resolve::package` | about 50 `resolve` items it reaches through `super::` | done: they are `pub(crate)`, with accessors for `Namespace` and `LocatedError` and constructors for `Namespace` and `Script`; Phase 12 makes them `pub` | 11 |
| `inspect::Located` (`program`, `program_from`) | the top tier's `inspect::Program` | done: `inspect::Program::of(&located)` and `Program::from_located(&located, snapshot)` read `Located`'s borrowing accessors (`entry`, `positions`, `snapshot`, `parses`) | 14 |
| `inspect::Program::compiler` (top tier) | `Compiler::lending` (package-private, D1174.2) | done: `Located::compiler(engine)` lends the native of the compile that placed it, and `Program` keeps that `Located` | 14 |
| the top tier's tests (`inspect::evaluate`, `universe::tests`) | `compile::captured::{tests, native_tests}` and `account::tests` helpers | done: the helpers moved to `fixtures` modules, plain `pub` under `test-fixtures` (D1176.5) | 14 |

Phase 11 left these `#[cfg(test)]` items that `rawr-package`'s tests read
in the lower tiers. Each extraction makes them plain `pub` under its
crate's `test-fixtures` feature (D1176.5): in `rawr-resolve` (done,
Phase 12), `resolve_with`, `Namespace::new`, `Program::written` and
`Program::renamed_scripts` (with `rust-import`), `LoweringFailure` and
`ImportedFailure`'s `into_error`, `borrowck::{UNMODELED, note_body,
note_unlowered}` with the checks that note, and
`project::cargo::Unit::{linking, linking_for}`; `AllocationOrder` was
never test-only. In `rawr-lower` (done, Phase 13), the `fixtures` module
(its crate-facade fixtures with `rust-import`), `inference_metrics`,
`reset_inference_metrics`, `model_clones`, `reset_model_clones` and the
counters they read, `builtin_type_key`, `DEBUG_DECLARED` and
`DEBUG_GENERIC`, `interface::Native::new`, which the fixtures call, and the
borrow notes (`note_body`, `note_unlowered`) that the package tier's borrowck
harness reads.

## Phase 9: the importer edges

**Placement: a narrow data-contract crate, and everything else moves up
(D1170.4).**

The runtime names 24 distinct importer paths, 103 times, in 13 files: 101
in `host`, 1 in `crossing` and 1 in a `future` test. A read in
`program::model` (`universe::enabled`) went up with `Model::new` in
Phase 8. The rest fall into three groups.

1. **The facade plan's image** (`surface::facade::image::{Image, Facade,
   Kind}`, `surface::facade::Macro`, 6 paths). `host::image` reads it and
   builds entries through 12 calls to `package::import::runner`, so it is
   package-tier code already. It moves up, and the registry takes it as a
   `host::Source` trait object. Its plain outline data (`Outline`,
   `Entry`, `Key`), which the lowering reads, stays in the runtime's
   `host`. `host::image` keeps its lazy lookup: it builds an entry only
   when a name reaches it.
2. **Plain data the runtime stores in its own fields**
   (`surface::identity::{Selector, Definition, Field, Form}`,
   `representability::ownership::Receiver`,
   `representability::object::{Pointer, Auto}`,
   `representability::signature::Scope`, and `surface::opaque::declared`,
   10 paths). These go into a new crate, `rawr-identity`, which both
   rawr-import and the runtime depend on. Every caller names them as
   `rawr_identity::…`, and rawr-import keeps no re-export at their old paths
   (D1168.2, D1172.8). `host::type_def::ImportedSelector` names
   rawr-identity's `Selector`.
3. **Errors, allocation and flags** (`surface::Error`,
   `contract::Allocation`, `universe::set`,
   `representability::signature::Outputs`, 8 paths). The runtime owns
   `ImportAllocation` and its error. The `contract::Allocation` impl becomes
   a newtype's in `rawr-package`. `Outputs`'s reader moves up, and
   `universe::set` moves up. The runtime registry's import receipt is a
   `Keep`, not an edge that moves with `host::image` (D1170.7).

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

**`rawr-identity`'s contents.**

- The types: `Selector`, `Definition`, `Field`, `Form`, `Receiver`,
  `Pointer`, `Auto`, `Scope`, and the function `declared`.
- The methods that touch only their data: `as_bytes`, `authenticated`,
  `try_clone`, `retained_bytes` and `fingerprint`.
- The selector framing (`Framed` over SHA-256), which `Selector::fingerprint`,
  `impl Hash for Selector` and rawr-import's `Identity` digest all use.
- Its own 32-byte hex serde helper. The importer's `hex::serialize` is 129
  lines and serves `Definition`.
- An `Allocation` error, which its fallible methods return.
  rawr-import's `surface::Error` converts from it.

**`rawr-identity`'s closure.** `serde` and `sha2`. Nothing from `api`,
`classify`, `limits` or the importer's `hex` module.

**What stays in rawr-import.** `Definition`'s digest constructors (about
30, among them `of(&api::Definition)` and `std_path`, which read `api` and
`classify`) become free functions or a trait that adds methods to
rawr-identity's type. `Form::from_fields`, which reads importer model
types, becomes a free function there too.

## Generated code

Generated runner code names rawr through `__rawr_internal`, the runtime
through `__rawr_runtime` (done, Phase 10) and the package tier through
`__rawr_package` (done, Phase 14). Each prefix goes to one crate alias. The
package tier's paths lose their `package::` segment under its alias
(`__rawr_package::import::resident::Owner`, `__rawr_package::reload::Candidate`).
The top crate stays on `__rawr_internal`, not the `__rawr` the table
names. A runner's manifest names `rawr-runtime` as `__rawr_runtime` and
`rawr-package` as `__rawr_package` beside rawr, and the shared runtime puts
`extern crate rawr_runtime as __rawr_runtime;` and
`extern crate rawr_package as __rawr_package;` in each crate root and each
grown piece. The runtime build's wrapper package is `rawr-shared-runtime`.

| Prefix | Crate | Alias |
|---|---|---|
| `scope`, `place`, `host`, `crossing`, `island`, `future`, `option`, `result`, `object`, `teller`, `process`, `piece`, `hot`, `frames`, `field!`, `cow` (as `std_value::cow`), `features` (today `project::cargo::features`), `eval::debugger`'s hooks (today `inspect::{Unreadable, name_undebuggable_with}`), `Value`, `EvalAltResult`, `Position`, `Dynamic`, `Shared`, `Engine`, `AST`, `Array`, `Access`, `Output`, `self_cell` | `rawr-runtime` | `__rawr_runtime` |
| `package::import::{resident, runner}`, `package::snapshot`, `package::test::{harness, published}`, `package::instances::identify`, `reload::{Candidate, Generation, installation::Bootstrap}` | `rawr-package` | `__rawr_package` |
| `inspect::{Inspector, menu::install}`, `universe`, `play::{SOCKET, serve}` | `rawr` | `__rawr` |

Adapters (`bridge/generate.rs`'s per-crate code) name only
`__rawr_runtime`; their structural rows are `host::structural::{Row, Kind}`
(D1176.4). The root `main` publishes and admits through the bootstrap's
`publish` and `admit` and refuses through the candidate's `refusal`
(D1175.6). The root `main` and the runner's protocol name the other
two. codegen's `#[export]` and `#[rawr_type]` paths (`host::export`,
`host::type_ref`, `host::Error`, `Dynamic`, `plugin`) are all runtime, so
their default root becomes `::rawr_runtime`.

## Text matched as paths

| Where | Text | After the split |
|---|---|---|
| `std_facade::buffered::unheld` | `"rawr::std_facade::"` | `"rawr_runtime::std_facade::"` (Phase 10) |
| `api::formatting::map_std_type_name`, `format_param_type_for_display` | `"rawr::"` | `"rawr_runtime::"` (Phase 10) |
| `importer/src/process.rs` | `rawr_internal::Value`, `rawr::Value` | `rawr_runtime::Value` (Phase 10) |
| `std_facade`'s declared-table test | `-p rawr` | `-p rawr-runtime` (Phase 10) |

All four were fixed in Phase 10's move commit.

## Check commands

The wasm32 command passed at Phase 10 with `-p rawr-runtime`, at
Phase 12 with `-p rawr-runtime -p rawr-resolve`, at Phase 13 with
`-p rawr-runtime -p rawr-resolve -p rawr-lower`, and at Phase 14 with
`-p rawr-package` too, building no rawr-import. After Phase 14 all three
commands pass. The importer split's Phase 13 ran it with
`-p rawr-import-vocabulary -p rawr-import-model` too, which passed: the
crates a runner and the browser universe link build for wasm32, and their
build scripts, which digest their sources, run on the host. rawr's grain targets (`tests/grain`,
`tests/it/nominal_match.rs`'s grain tests) and the fuzz targets compile
through `rawr_package::Compiler`, since `Engine::compile`,
`eval_with_scope` and `run_with_scope` left `Engine` at Phase 7 (D1169.7).

- **wasm32.**
  `RUSTFLAGS='--cfg getrandom_backend="wasm_js"' cargo check -p rawr-web --target wasm32-unknown-unknown`
  with its own `CARGO_TARGET_DIR`. From Phase 10, add `-p rawr-runtime`,
  from Phase 12, `-p rawr-resolve`, from Phase 13, `-p rawr-lower`, and
  from Phase 14, `-p rawr-package`. From the importer split's Phase 13,
  `-p rawr-import-vocabulary -p rawr-import-model`.
- **grain.** `cargo check -p rawr --features grain --all-targets`. From
  Phase 10, `cargo check -p rawr-runtime --features grain --all-targets`.
- **fuzz.** `cargo check --manifest-path fuzz/Cargo.toml` with its own
  `CARGO_TARGET_DIR`. The fuzz crate is its own workspace. From Phase 14
  it depends on `rawr-runtime` and `rawr-package`.

## Decided placements

D1170 decides the seven contested placements, and D1169 decides the compile
error. The decisions are the authority. Each entry below states the
placement and its reason.

1. **`resolve::type_ref`'s data is in the runtime's `resolved`** (D1170.1).
   `Model` stores resolved types in its fields, so their readers can't move
   up.
2. **`Executable` and `Authority` live in `rawr-package` with their private
   construction, and the runtime's `island` holds a bound program through
   `program::Bound`** (D1175, amending D1170.2 after its stop condition
   fired). Rust privacy is per crate, so a runtime assembly would be plain
   `pub` and pair any lowering with any compile's proofs. The rest of
   `program` (`model`, `schema`, `construction`, `generation`, `origin`,
   `hosted`, `bound`) is runtime, and its reads of `resolve::Program` went
   up.
3. **`resolve::package` goes to `rawr-package`, and `resolve::native` and
   `resolve::record` stay in `rawr-resolve`** (D1170.3). Package resolution
   reads loaded graphs, and moving the graph down would rebuild the
   lowering on every graph edit.
4. **A narrow `rawr-identity` crate holds the importer vocabulary the
   runtime stores, and `host::image` goes to `rawr-package`** (D1170.4).
   Importer types are fields of runtime types, and the whole facade plan
   would pull `classify` under the runtime.
5. **The landed module names stay** (D1170.5). Each names a concern, and
   renaming them buys no build time.
6. **Every crate's feature is called `rust-import`** (D1170.6). One name
   forwards uniformly and moved code keeps its `cfg`s.
7. **`account` lives whole in `rawr-package`, behind the runtime's `Keep`**
   (D1170.7). The lowering only keeps an allocation alive and reads a
   carrier's identity, and `Keep` and passed-in values cover both.
8. **Compile failures are `resolve::compile::Error`, and the operations
   that compile and run return `package::eval::Error`** (D1169). The
   runtime can't name `resolve::Error`, and `EvalAltResult` keeps runtime
   failures only.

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
  took 171 s (968 s CPU). The Before column ran with the runtime's
  non-incremental default (D622). On a development machine
  `scripts/install-local.sh` writes `runtime-builds/.cargo/config.toml`
  with `[profile.dev] incremental = true` under the runtime home, so loop 2
  builds rawr's crates incrementally (D1184.1). The After column measures
  loop 2 with that file in the scratch home. Installed users keep the
  non-incremental default.
- After each edit is reverted, loop 1 builds and loop 2 warms once
  untimed. One run's revert then never lands in the next run's time.
- Loop 3 is the hook's
  `clippy --workspace --all-targets -- -D warnings` through
  `scripts/cargo.mjs`. A cold run took 75 s.

| Loop | Edit site | Before | After |
|---|---|---|---|
| 1 | `lower_nominal` | 82 s (329 s CPU) | 44–49 s (117–222 s CPU) |
| 1 | `package` | 62 s (322 s CPU) | not re-measured |
| 1 | `resolve` | 74 s (330 s CPU) | not re-measured |
| 1 | `host` | 60 s (329 s CPU) | not re-measured |
| 1 | `eval` | 65 s (351 s CPU) | 21 s (64 s CPU) |
| 2 | `lower_nominal` | 126 s (619 s CPU) | 45 s (98–204 s CPU) |
| 2 | `package` | 115 s (607 s CPU) | not re-measured |
| 2 | `resolve` | 118 s (608 s CPU) | not re-measured |
| 2 | `host` | 120 s (616 s CPU) | not re-measured |
| 2 | `eval` | 120 s (610 s CPU) | 18 s (45 s CPU) |
| 3 | `lower_nominal` | 20 s (46 s CPU) | 9 s (14 s CPU) |
| 3 | `package` | 20 s (45 s CPU) | not re-measured |
| 3 | `resolve` | 18 s (46 s CPU) | not re-measured |
| 3 | `host` | 18 s (47 s CPU) | not re-measured |
| 3 | `eval` | 19 s (48 s CPU) | not re-measured |

The After column was measured on 2026-12-06 in two short quiet windows another session held free (load 7–15, Spotlight indexing during the first). Andy asked for one or two sites, not all five, so the others are not re-measured. The `lower_nominal` site is now `lower/src` (rawr-lower). Its loop 1 spans an edit in `postfix`, converted to free functions (44 s, 222 s CPU), and one in `branch.rs` (49 s, 117 s CPU). Its loop 2 runs on the incremental runtime build (D1184.1).

Loop 3 meets the 30 s bar. Loop 2 fell from about 120 s to 45 s. Loop 1 for a rawr-lower edit stays at 44–49 s. The measured cause: `[profile.local]`'s thin-local LTO keys each codegen unit's ThinLTO cache on the units it imports from, and almost every unit imports the shared `Vec` and iterator units, so a rawr-lower edit re-optimizes up to 192 of 256 units, and `Parser`'s methods share one 3 MB unit. `lto = "off"` brings the edit to 12–31 s but makes the installed rawr lower 37–49% slower and evaluate 13% slower, and Andy chose the installed speed (D1185). The `eval` site is now `runtime/src/eval` (rawr-runtime, the bottom crate), measured in a third window at load 7–8: an edit there rebuilds every rawr crate above it and still meets the bar in loops 1 and 2. Importer edits are measured in `guides/IMPORTER_MAP.md`.
