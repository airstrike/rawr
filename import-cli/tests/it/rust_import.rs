//! A program's manifest through rawr-package's layout and import-cli's
//! request to the importer: resolved, extracted and classified.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rawr_import::cargo::config::{Environment, Role};
use rawr_import::process::Native;
use rawr_import_vocabulary::api::ledger;
use rawr_import_vocabulary::limits::Limits;
use rawr_package::Graph;
use rawr_resolve::project;
use rawr_runtime::Engine;

static TEST_ID: AtomicU64 = AtomicU64::new(1);

/// The repository's root, which holds the fixtures.
fn repository() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("import-cli sits in the repository")
}

/// The request a runner of `graph`'s program declares, with no universe
/// and no demand, as the importer's own tests make one.
fn request(
    graph: &Graph,
    environment: Environment,
    limits: &Limits,
) -> Result<Option<rawr_import::cargo::Request>, rawr_import_cli::request::Error> {
    let Some(layout) = graph.rust_layout(
        rawr_package::rust::Scope::Declared,
        &mut rawr_package::Copies::default(),
    )?
    else {
        return Ok(None);
    };
    Ok(Some(rawr_import_cli::request::runner(
        &layout,
        environment,
        None,
        &[],
        limits,
    )?))
}

/// A project of its own, under the temporary directory, by `name`.
struct Scratch {
    root: PathBuf,
}

impl Scratch {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "rawr-rust-import-{}-{}-{name}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            format!("[package]\nname = \"poly-{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"),
        )
        .unwrap();
        Self {
            root: fs::canonicalize(root).unwrap(),
        }
    }

    fn path(&self) -> &Path {
        &self.root
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Project {
    workspace: PathBuf,
    root: PathBuf,
}

impl Project {
    fn new() -> Self {
        let workspace = std::env::temp_dir().join(format!(
            "rawr-rust-import-{}-{}",
            std::process::id(),
            TEST_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let root = workspace.join("tests/fixtures/rust-import-zero");
        let catalog = workspace.join("importer/tests/fixtures/catalog-api");
        let repository = repository();
        for (source, destination) in [
            (
                repository.join("tests/fixtures/rust-import-zero/Cargo.toml"),
                root.join("Cargo.toml"),
            ),
            (
                repository.join("tests/fixtures/rust-import-zero/src/main.rs"),
                root.join("src/main.rs"),
            ),
            (
                repository.join("importer/tests/fixtures/catalog-api/Cargo.toml"),
                catalog.join("Cargo.toml"),
            ),
            (
                repository.join("importer/tests/fixtures/catalog-api/src/lib.rs"),
                catalog.join("src/lib.rs"),
            ),
        ] {
            fs::create_dir_all(destination.parent().expect("fixture files have parents"))
                .expect("the isolated fixture directory is created");
            fs::copy(source, destination).expect("the immutable fixture is copied byte-for-byte");
        }
        Self { workspace, root }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.workspace);
    }
}

#[test]
fn unchanged_rust_library_flows_from_manifest_to_extracted_graph() {
    crate::support::driver();
    let mut lane = rawr_import::store::test_lane();
    let project = Project::new();
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let target = project::Target::discover(&project.root, &mut answers)
        .expect("the zero-Rawr project is discoverable");
    let graph = Graph::load(&Engine::new(), &target, &mut answers)
        .expect("the Rawr package graph validates");
    let limits = Limits::standard();
    let environment = Environment::capture()
        .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
        .expect("the test environment seals");
    let request = request(&graph, environment, &limits)
        .expect("the validated manifest transforms into an importer request")
        .expect("the entry manifest declares Rust imports");
    let native = Native::pinned().expect("the crate-owned nightly is installed");
    let resolution = request
        .resolve(&mut lane, &native, &limits)
        .expect("the manifest-derived Cargo universe resolves");

    let catalog = resolution
        .selections()
        .find(|selection| selection.alias() == "catalog")
        .expect("the manifest library selection is present");
    assert!(catalog.roles().contains(Role::Library));
    assert!(!catalog.roles().contains(Role::Runtime));
    assert!(!catalog.roles().contains(Role::Compiler));
    let rawr = resolution
        .selections()
        .find(|selection| selection.alias() == "__rawr_internal")
        .expect("the crate-owned Rawr selection is injected");
    assert!(!rawr.roles().contains(Role::Library));
    assert!(rawr.roles().contains(Role::Runtime));
    assert!(rawr.roles().contains(Role::Compiler));
    let harness = fs::read_to_string(resolution.harness_root().join("Cargo.toml"))
        .expect("the final-form harness manifest is readable");
    let internal = harness
        .lines()
        .find(|line| line.starts_with("__rawr_internal = "))
        .expect("the generated manifest contains the internal Rawr dependency");
    assert!(internal.contains("default-features = false"));
    // Generated runtime assembly binds imported types through Rawr's
    // `rust-import`-gated runtime API, so the internal dependency enables it.
    assert!(
        internal.contains("features = [\"debugging\", \"rust-import\", \"std\"]"),
        "{internal}"
    );

    let extracted = rawr_import::extract::from_resolution(resolution, &mut lane, &native, &limits)
        .expect("the unchanged Rust library canonicalizes");
    assert!(extracted.value().exports().any(|outcome| {
        outcome.key().root_alias() == "catalog"
            && outcome.key().path().eq(["Availability"].into_iter())
            && matches!(outcome, ledger::Path::Imported(_))
    }));
}

#[test]
fn manifest_cannot_claim_the_reserved_internal_alias() {
    let project = Scratch::new("reserved-rust-alias");
    project.write("src/main.rs", "// rawr\n");
    // A real package of that name, so Cargo resolves it and rawr's own refusal is what fails.
    project.write(
        "internal/Cargo.toml",
        "[package]\nname = \"__rawr_internal\"\nedition = \"2024\"\n",
    );
    project.write("internal/src/lib.rs", "");
    project.write("Cargo.toml", "[package]\nname = \"reserved-rust-alias\"\nedition = \"2024\"\n[workspace]\n[dependencies]\n__rawr_internal = { path = \"internal\" }\n");
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let target = rawr_resolve::project::Target::discover(project.path(), &mut answers).unwrap();
    let graph = Graph::load(&Engine::new(), &target, &mut answers).unwrap();

    let error = request(&graph, Environment::empty(), &Limits::standard())
        .expect_err("the crate-owned alias cannot be forged by Cargo.toml");
    let message = error.to_string();
    assert!(
        message.contains("the dependency name `__rawr_internal` is reserved by rawr"),
        "{message}"
    );
}

/// The app's own crate is a Cargo dependency generated from its
/// `Cargo.toml` and its native modules; `view.rs` uses `crate::model::Thing`
/// defined in `model.rs`, through the real importer.
#[test]
fn the_app_crate_is_imported_and_a_rawr_module_uses_its_rust_module() {
    use rawr_import::extract;
    use rawr_import_model::classify;

    crate::support::driver();
    let mut lane = rawr_import::store::test_lane();
    let project = Scratch::new("import");
    let fixture = repository().join("tests/fixtures/polyglot");
    for file in ["Cargo.toml", "src/main.rs", "src/view.rs", "src/model.rs"] {
        project.write(file, &fs::read_to_string(fixture.join(file)).unwrap());
    }
    let engine = Engine::new();
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let target = rawr_resolve::project::Target::discover(project.path(), &mut answers).unwrap();
    let graph = Graph::load(&engine, &target, &mut answers).unwrap();

    let limits = graph.rust_limits();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let environment = Environment::capture()
        .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
        .unwrap();
    let mut import = |graph: &Graph| {
        request(graph, environment.clone(), &limits)
            .expect("the app crate request seals")
            .expect("the package declares a Rust import")
            .resolve(&mut lane, &native, &limits)
            .and_then(|resolution| {
                extract::from_resolution(resolution, &mut lane, &native, &limits)
            })
            .expect("the generated app crate builds without its marked modules and extracts")
            .classify(&classify::Policy::standard(), &limits)
            .expect("the app crate classifies")
    };
    let contract = import(&graph);

    let source = rawr_package::reload::source::Graph::from_package(&graph);
    let snapshot = rawr_package::reload::source::Snapshot::from_graph(&source);
    assert!(snapshot
        .inputs()
        .paths()
        .iter()
        .any(|path| path.ends_with("src/model.rs")));
    assert!(!snapshot
        .inputs()
        .is_source_only(&project.path().join("src/model.rs")));
    let demand = rawr_package::Compiler::new(&engine)
        .compile_imported(contract.value(), snapshot)
        .expect("crate::model::Thing resolves and type-checks");
    assert!(
        demand.entries().len() >= 2,
        "Thing::new and doubled are demanded"
    );

    // An edit to the `.rs` module reaches the next import, and a
    // `pub(crate)` method is visible to the marked modules of its crate.
    let model = fs::read_to_string(project.path().join("src/model.rs")).unwrap();
    project.write("src/model.rs", &model.replace("    pub fn doubled", "    pub(crate) fn tripled(&self) -> i64 {\n        self.count * 3\n    }\n\n    pub fn doubled"));
    project.write("src/view.rs", "// rawr\nuse crate::model::Thing;\n\npub fn total() -> i64 {\n    Thing::new(1).tripled()\n}\n");
    let graph = Graph::load(&engine, &target, &mut answers).unwrap();
    let contract = import(&graph);
    let snapshot = rawr_package::reload::source::Snapshot::from_graph(
        &rawr_package::reload::source::Graph::from_package(&graph),
    );
    rawr_package::Compiler::new(&engine)
        .compile_imported(contract.value(), snapshot)
        .expect("the new pub(crate) Rust method is imported");
    let copy = fs::read_to_string(project.path().join("target/rawr/crate/src/model.rs")).unwrap();
    assert!(copy.contains("    pub        fn tripled"), "{copy}");
}
