//! A runner's resident compiler against the inventory the generator
//! checked: a save at the instance a generated runner covers compiles, and
//! one at a type it lacks is a source error.

use rawr_import_model::surface::facade;
use rawr_import_vocabulary::classify::representability::convert;
use rawr_import_vocabulary::surface::instance;
use rawr_package::compile::captured::fixtures::compiler;
use rawr_package::import::resident::{Cache, Error, Outcome, Owner};
use rawr_package::import::runner::{self, account};

/// How many scopes keep the owner's decoded native metadata alive.
fn owners(owner: &Owner) -> usize {
    owner.native().owners()
}

/// A one-file snapshot of `source`.
fn snapshot(source: &str) -> rawr_package::snapshot::Snapshot {
    let path = std::path::PathBuf::from("/resident-fixture/main.rs");
    rawr_package::snapshot::Snapshot::new(path.clone(), vec![(path, source.into())]).unwrap()
}

struct GenerationRoot(std::path::PathBuf);

impl GenerationRoot {
    fn new() -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "rawr-resident-coverage-{}-{unique}",
            std::process::id()
        ));
        std::fs::create_dir(&path).unwrap();
        let owned = Self(path);
        let harness = owned.0.join("runner-harness");
        std::fs::create_dir(&harness).unwrap();
        // The source-only harness transform uses this existing minimal fixture
        // shape; this test neither resolves dependencies nor builds native code.
        std::fs::write(
            harness.join("Cargo.lock"),
            b"version = 4\n\n[[package]]\nname = \"rawr-resolution-harness\"\nversion = \"0.0.0\"\n",
        )
        .unwrap();
        owned
    }
}

impl Drop for GenerationRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn resident_actual_snapshot_matches_checked_generated_inventory_and_misses_changed_type() {
    let limits = rawr_import::cargo::Limits::standard();
    let contract = rawr_import_model::test_fixture::representability_generic()
        .classify(&rawr_import_model::classify::Policy::standard(), &limits)
        .unwrap();
    let selected = contract
        .outcomes()
        .find(|outcome| outcome.export().path().eq(["family_2"]))
        .unwrap();
    let original = "pub fn main() -> bool { fixture::family_2(7) }\n\
        #[preview] pub fn sample() -> iced::Element<()> { panic!(\"not invoked\") }";
    let path = "/resident-fixture/main.rs";
    let mut inputs = rawr_import_model::surface::Snapshot::builder(&limits);
    inputs.entry(path).unwrap();
    inputs.file(path, original.as_bytes()).unwrap();
    let mut demand = contract
        .compiler((), inputs.seal().unwrap(), &limits)
        .unwrap();
    // An unsuffixed literal is an `i32`, as in Rust.
    let arguments = instance::Arguments::new(
        Box::from([convert::Type::Builtin(convert::Builtin::I32)]),
        Box::default(),
        Box::default(),
        None,
        &limits,
    )
    .unwrap();
    let start = original.find("fixture::family_2").unwrap() as u32;
    demand
        .require_instance(
            contract
                .accept(
                    &selected.identity().to_identity(),
                    &selected.identity().selector().clone(),
                )
                .unwrap(),
            arguments,
            path,
            start,
            start + "fixture::family_2(7)".len() as u32,
        )
        .unwrap();
    let root = GenerationRoot::new();
    let mut supervisor = rawr_import_model::supervisor::Owner::new();
    let request = rawr_import::bridge::fixture_generation_from_demand(
        demand.seal().unwrap(),
        rawr_import_model::profile::Proof::neutral(),
        &root.0,
        supervisor.revision().unwrap(),
        rawr_import_generate::VERSION,
    )
    .unwrap();
    let generated = request.generate(rawr_import_generate::generator()).unwrap();
    let carrier = rawr_import_model::runner::manifest::Carrier::transform(
        &generated.generated_manifest().carrier().unwrap(),
    )
    .unwrap();
    let mut native = account::Native::transform(carrier);
    let plan = facade::Plan::decode(&facade::Plan::encode(&contract).unwrap())
        .unwrap()
        .runner_image()
        .unwrap();
    let mut engine = compiler();
    let mut cache = Cache::new();
    let _definitions =
        runner::install_retained(&mut engine, plan.leak(), &[], &mut native).unwrap();
    let owner = Owner::new(engine, native);
    let before = owners(&owner);
    let mut candidates = Vec::new();
    for text in [original.to_owned(), original.replace("(7)", "(8)")] {
        let Outcome::Compiled(compiled) = owner
            .compile_resident(&snapshot(&text), &mut cache)
            .unwrap()
        else {
            panic!("the checked I32 native instance covers both actual snapshots");
        };
        let (candidate, carrier, coverage) = compiled.into_parts();
        assert_eq!(carrier, *owner.native().carrier().identity());
        assert_ne!(coverage, [0; 32]);
        assert_eq!(candidate.source().entry_source().text(), text);
        candidates.push(candidate);
    }
    assert_ne!(candidates[0].id(), candidates[1].id());
    let retained = owners(&owner);
    assert!(retained > before);
    let changed = original.replace("(7)", "(true)");
    assert!(matches!(
        owner.compile_resident(&snapshot(&changed), &mut cache),
        Err(Error::Source(_))
    ));
    assert_eq!(owners(&owner), retained);
    // A universe runner, which prepares nothing, reports the same use as
    // the program's error where the program makes it (#863).
    let Err(Error::Source(error)) = owner.compile_covered(&snapshot(&changed)) else {
        panic!("a use at types the carrier lacks is a source error");
    };
    let report = error.to_string();
    assert!(
        report.contains("this use of a crate is not available in this prebuilt runner"),
        "{report}"
    );
    assert_eq!(owners(&owner), retained);
    drop(candidates);
    assert_eq!(owners(&owner), before);
}
