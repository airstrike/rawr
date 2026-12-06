use super::{account, Cache, Error, Outcome, Owner};
use crate::compile::captured::fixtures::{compiler, preview_runtime};
use crate::compile::captured::tests::{native_snapshot, snapshot, source};

fn retained() -> Owner {
    Owner::new(
        compiler(),
        account::Native::transform(account::fixtures::carrier()),
    )
}

/// How many scopes keep the owner's decoded native metadata alive.
fn owners(owner: &Owner) -> usize {
    owner.native().owners()
}

/// Whether `ast`'s support module holds the program's own support
/// functions, not only the `Debug` ops a debugger reads through.
fn has_own_support(ast: &rawr_runtime::AST) -> bool {
    ast.shared_support().iter_fn().any(|(_, metadata)| {
        metadata.name.as_str() != rawr_lower::DEBUG_GENERIC
            && metadata.name.as_str() != rawr_lower::DEBUG_DECLARED
    })
}

#[test]
fn native_miss_and_source_error_release_attempts_without_retry_classification() {
    let owner = retained();
    let mut cache = Cache::new();
    let before = owners(&owner);
    assert!(matches!(
        owner.compile_resident(&snapshot(&source("Foo")), &mut cache),
        Err(Error::Source(_))
    ));
    assert_eq!(owners(&owner), before);
    let invalid = source("Foo").replace("native::echo(7)", "true");
    assert!(matches!(
        owner.compile_resident(&snapshot(&invalid), &mut cache),
        Err(Error::Source(_))
    ));
    assert_eq!(owners(&owner), before);
}

/// A save never prepares (D1152.4, D1157.3): each kind of native miss
/// it makes, a new crate function by its import or its path, a new crate
/// type, a member of a type the build holds and a structural row of one,
/// is refused at its operation with no source form to run, and releases
/// its attempt.
#[test]
fn a_saves_every_native_miss_is_refused_never_prepared() {
    let mut engine = compiler();
    crate::compile::captured::fixtures::structure(&mut engine);
    let owner = Owner::new(
        engine,
        account::Native::transform(account::fixtures::carrier()),
    );
    let mut cache = Cache::new();
    let before = owners(&owner);
    for source in [
        "use native::new_function; pub fn sample() -> i64 { new_function() }",
        "pub fn sample() -> i64 { native::new_function() }",
        "pub fn sample(value: native::NewType) {}",
        "use structure::Cell; pub fn sample(value: Cell) { value.new_method(); }",
        "use structure::Cell; pub fn sample() { Cell::new_associated(); }",
        "use structure::Cell; pub fn sample() -> i64 { let value = Cell(1); value.0 }",
    ] {
        let Err(Error::Source(error)) =
            owner.compile_resident(&native_snapshot(source), &mut cache)
        else {
            panic!("a save's native miss is refused, never prepared: {source}");
        };
        assert!(
            error
                .to_string()
                .contains("the running build holds no native code for"),
            "{source}: {error}"
        );
        assert_eq!(owners(&owner), before);
    }
}

#[test]
fn terminal_native_miss_releases_attempt_and_preserves_source_error_boundary() {
    let owner = retained();
    let mut cache = Cache::new();
    let before = owners(&owner);
    for source in [
        "use native::new_function; pub fn sample() -> i64 { new_function() }",
        "pub fn sample() -> i64 { native::new_function() }",
        "pub fn sample(value: native::NewType) {}",
    ] {
        assert!(matches!(
            owner.compile_resident(&native_snapshot(source), &mut cache),
            Err(Error::Source(_))
        ));
        assert_eq!(owners(&owner), before);
    }
    assert!(matches!(
        owner.compile_resident(
            &native_snapshot("pub fn sample() -> i64 { misspelled() }"),
            &mut cache
        ),
        Err(Error::Source(_))
    ));
    assert_eq!(owners(&owner), before);
}

#[test]
fn resident_receipt_follows_executable_authority_after_generation_metadata_retires() {
    let owner = retained();
    let mut cache = Cache::new();
    let before = owners(&owner);
    let pure =
        snapshot("#[preview] pub fn sample() -> iced::Element<()> { panic!(\"not invoked\") }");
    let Outcome::Compiled(compiled) = owner.compile_resident(&pure, &mut cache).unwrap() else {
        panic!("no native requirement needs preparation");
    };
    let retained = owners(&owner);
    assert!(retained > before);
    let (candidate, carrier, coverage) = compiled.into_parts();
    assert_eq!(carrier, *owner.native().carrier().identity());
    assert_ne!(coverage, [0; 32]);
    let id = candidate.id();
    let bootstrap = std::rc::Rc::new(candidate.bind(owner.engine(), preview_runtime()).unwrap());
    assert_eq!(bootstrap.generation().id(), id);
    let retained_bootstrap = bootstrap.clone();
    drop(bootstrap);
    assert_eq!(owners(&owner), retained);
    drop(retained_bootstrap);
    assert_eq!(owners(&owner), before);
}

#[test]
fn initial_and_ordinary_generations_share_the_resident_account() {
    let owner = retained();
    let mut cache = Cache::new();
    let baseline = owners(&owner);
    let pure =
        snapshot("#[preview] pub fn sample() -> iced::Element<()> { panic!(\"not invoked\") }");
    let (initial, ast) = owner
        .compiler()
        .compile_package_snapshot_generation_with_top_level(&pure, Some(&mut cache))
        .unwrap();
    let live = owners(&owner);
    assert!(live > baseline);
    let ordinary = owner
        .compiler()
        .compile_package_snapshot_generation_with_top_level(&pure, Some(&mut cache))
        .unwrap();
    let overlapping = owners(&owner);
    assert!(overlapping > live);
    drop(ordinary);
    assert_eq!(owners(&owner), live);
    drop(ast);
    drop(initial);
    assert_eq!(owners(&owner), baseline);
}

mod top_level {
    use super::{
        account, compiler, has_own_support, owners, preview_runtime, retained, snapshot, Cache,
        Outcome, Owner,
    };
    use rawr_runtime::{Dynamic, Engine, Shared, AST};

    // The generated helper only needs these two Program fields and `locate`. Include its
    // emitted source unchanged so the lifetime regression exercises shipping code.
    struct Program {
        owner: Owner,
        ast: Option<AST>,
    }

    // No debugger reads these programs.
    const fn locate(_: &Program) {}

    include!("../../../../importer/src/bridge/generate/top_level.rs");

    #[test]
    fn neutral_snapshot_retains_support_until_its_last_ast_copy_retires() {
        let owner = retained();
        let baseline = owners(&owner);
        let ast = owner
            .compiler()
            .compile_package_snapshot(&snapshot(
                "struct State { value: i64 }\n\
             #[preview] pub fn sample() -> iced::Element<()> {\n\
                 let state = State { value: 7 };\n\
                 panic!(\"not invoked\");\n\
             }",
            ))
            .unwrap();
        assert!(has_own_support(&ast));
        let support = Shared::downgrade(ast.shared_support());
        let copy = ast.clone_functions_only();
        let live = owners(&owner);
        assert!(live > baseline);
        let mut program = Program {
            owner,
            ast: Some(ast),
        };
        evaluate_program(&mut program).unwrap();
        assert!(support.upgrade().is_some());
        assert_eq!(owners(&program.owner), live);
        drop(copy);
        assert!(support.upgrade().is_none());
        assert_eq!(owners(&program.owner), baseline);
    }

    #[test]
    fn neutral_reconstruction_keeps_prior_support_alive() {
        let owner = retained();
        let source = snapshot(
            "struct State { value: i64 }\n\
             #[preview] pub fn sample() -> iced::Element<()> {\n\
                 let state = State { value: 7 };\n\
                 panic!(\"not invoked\");\n\
             }\n\
             fn answer() -> i64 { 42 }",
        );
        let ast = owner.compiler().compile_package_snapshot(&source).unwrap();
        let first_support = Shared::downgrade(ast.shared_support());
        assert!(has_own_support(&ast));
        // A live AST copy keeps the first generation's support alive across
        // the reconstruction and the retirement of its owner.
        let first_copy = ast.clone_functions_only();
        let mut program = Program {
            owner: owner.clone(),
            ast: Some(ast),
        };
        evaluate_program(&mut program).unwrap();
        let native = owner
            .native()
            .reconstruct(&account::fixtures::carrier_bytes(&[]))
            .unwrap();
        let replacement = Owner::new(compiler(), native);
        drop(program);
        drop(owner);
        assert!(first_support.upgrade().is_some());
        let reconstructed = owners(&replacement);

        let ast = replacement
            .compiler()
            .compile_package_snapshot(&source)
            .unwrap();
        let second_support = Shared::downgrade(ast.shared_support());
        let second_copy = ast.clone_functions_only();
        let mut program = Program {
            owner: replacement.clone(),
            ast: Some(ast),
        };
        evaluate_program(&mut program).unwrap();
        drop(program);
        assert!(owners(&replacement) > reconstructed);
        assert!(first_support.upgrade().is_some());
        assert!(second_support.upgrade().is_some());
        drop(first_copy);
        drop(second_copy);
        assert!(first_support.upgrade().is_none());
        assert!(second_support.upgrade().is_none());
    }

    #[test]
    fn generated_top_level_retires_initial_support_with_its_last_executable() {
        let owner = retained();
        let mut cache = Cache::new();
        let baseline = owners(&owner);
        let source = "struct State { value: i64 }\n\
            #[preview] pub fn sample() -> iced::Element<()> {\n\
                let state = State { value: 7 };\n\
                panic!(\"not invoked\");\n\
            }";
        let (initial, ast) = owner
            .compiler()
            .compile_package_snapshot_generation_with_top_level(&snapshot(source), Some(&mut cache))
            .unwrap();
        assert!(has_own_support(&ast));
        let support = Shared::downgrade(ast.shared_support());
        let initial_owners = owners(&owner);
        assert!(initial_owners > baseline);
        let initial = std::rc::Rc::new(initial.bind(owner.engine(), preview_runtime()).unwrap());
        let last_good = initial.clone();
        let mut program = Program {
            owner,
            ast: Some(ast),
        };
        evaluate_program(&mut program).unwrap();
        assert!(program.ast.is_none());
        assert!(support.upgrade().is_some());
        assert_eq!(owners(&program.owner), initial_owners);

        let Outcome::Compiled(resident) = program
            .owner
            .compile_resident(&snapshot(&source.replace("7", "8")), &mut cache)
            .unwrap()
        else {
            panic!("the resident edit has no new native requirement");
        };
        let overlapping = owners(&program.owner);
        assert!(overlapping > initial_owners);
        drop(initial);
        assert!(support.upgrade().is_some());
        assert_eq!(owners(&program.owner), overlapping);
        drop(last_good);
        assert!(support.upgrade().is_none());
        assert_eq!(
            owners(&program.owner),
            overlapping - (initial_owners - baseline)
        );
        drop(resident);
        assert_eq!(owners(&program.owner), baseline);
        // The original runner Program remains live after resident replacement.
        assert!(program.ast.is_none());
        assert!(evaluate_program(&mut program)
            .unwrap_err()
            .to_string()
            .contains("already evaluated"));
        assert_eq!(owners(&program.owner), baseline);
    }

    #[test]
    fn generated_top_level_discards_acyclic_function_environments_on_success_and_error() {
        for (source, succeeds) in [
            (
                "fn answer() -> i64 { 42 } let callback = answer; callback",
                true,
            ),
            (
                "fn answer() -> i64 { 42 } let callback = answer; panic!(\"{}\", callback());",
                false,
            ),
        ] {
            let owner = Owner::new(
                Engine::new(),
                account::Native::transform(account::fixtures::carrier()),
            );
            let ast = crate::Compiler::new(owner.engine())
                .compile(source)
                .unwrap();
            let functions = Shared::downgrade(ast.shared_lib());
            let support = Shared::downgrade(ast.shared_support());
            let mut program = Program {
                owner,
                ast: Some(ast),
            };
            let result = evaluate_program(&mut program);
            assert_eq!(result.is_ok(), succeeds, "{result:?}");
            assert!(program.ast.is_none());
            assert!(
                functions.upgrade().is_none(),
                "function library retained: {source}"
            );
            assert!(
                support.upgrade().is_none(),
                "compiler support retained: {source}"
            );
        }
    }

    #[test]
    fn escaped_callback_keeps_support_charged_and_observes_later_constants() {
        let owner = retained();
        let mut cache = Cache::new();
        let baseline = owners(&owner);
        let source = "struct State { value: i64 }\n\
            #[preview] pub fn sample() -> iced::Element<()> {\n\
                let state = State { value: 7 };\n\
                panic!(\"not invoked\");\n\
            }\n\
            const FIRST: i64 = 1;\n\
            fn answer() -> i64 { LATER }\n\
            let callback = answer;\n\
            const LATER: i64 = 42;\n\
            callback";
        let (candidate, ast) = owner
            .compiler()
            .compile_package_snapshot_generation_with_top_level(&snapshot(source), Some(&mut cache))
            .unwrap();
        assert!(has_own_support(&ast));
        // Its placement for a debugger holds the native as well.
        drop(candidate);
        let support = Shared::downgrade(ast.shared_support());
        let callback = owner
            .engine()
            .eval_ast::<rawr_runtime::FnPtr>(&ast)
            .unwrap();
        let live = owners(&owner);
        drop(ast);
        assert!(support.upgrade().is_some());
        assert_eq!(owners(&owner), live);
        assert_eq!(
            callback
                .call::<i64>(owner.engine(), &AST::empty(), ())
                .unwrap(),
            42
        );
        drop(callback);
        assert!(support.upgrade().is_none());
        assert_eq!(owners(&owner), baseline);
    }

    #[test]
    fn copied_support_functions_keep_one_receipt_after_ast_and_module_merges() {
        let owner = retained();
        let mut cache = Cache::new();
        let baseline = owners(&owner);
        let source = "struct State { value: i64 }\n\
            #[preview] pub fn sample() -> iced::Element<()> {\n\
                let state = State { value: 7 };\n\
                panic!(\"not invoked\");\n\
            }";
        let (candidate, ast) = owner
            .compiler()
            .compile_package_snapshot_generation_with_top_level(&snapshot(source), Some(&mut cache))
            .unwrap();
        assert!(has_own_support(&ast));
        // Its placement for a debugger holds the native as well.
        drop(candidate);
        let original = Shared::downgrade(ast.shared_support());
        let live = owners(&owner);
        let functions = ast.clone_functions_only();
        let merged = AST::empty().merge(&functions);
        let mut module = rawr_runtime::Module::new();
        module.merge(merged.shared_support());
        let combined = module.clone();
        module.combine(combined);
        let copied: Vec<_> = module
            .iter_fn()
            .map(|(function, _)| function.clone())
            .collect();
        assert!(!copied.is_empty());
        assert_eq!(owners(&owner), live);
        drop(ast);
        drop(functions);
        drop(merged);
        drop(module);
        assert!(
            original.upgrade().is_none(),
            "the outer support module retired"
        );
        assert_eq!(
            owners(&owner),
            live,
            "copied closures still own their models"
        );
        drop(copied);
        assert_eq!(owners(&owner), baseline);
    }

    #[test]
    fn empty_support_receipt_retires_with_the_executable() {
        let owner = retained();
        let mut cache = Cache::new();
        let baseline = owners(&owner);
        let (candidate, ast) = owner
            .compiler()
            .compile_package_snapshot_generation_with_top_level(
                &snapshot(
                    "#[preview] pub fn sample() -> iced::Element<()> { panic!(\"not invoked\") }",
                ),
                Some(&mut cache),
            )
            .unwrap();
        assert!(!has_own_support(&ast));
        assert!(owners(&owner) > baseline);
        drop(candidate);
        // The `Debug` ops every program carries for a debugger read the
        // models through the program's support, which the AST holds.
        #[cfg(not(feature = "debugging"))]
        assert_eq!(owners(&owner), baseline);
        drop(ast);
        assert_eq!(owners(&owner), baseline);
    }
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
    use crate::import::runner;
    use rawr_import::classify::representability::convert;
    use rawr_import::surface::{facade, instance};

    let limits = rawr_import::cargo::Limits::standard();
    let contract = rawr_import::test_fixture::representability_generic()
        .classify(&rawr_import::classify::Policy::standard(), &limits)
        .unwrap();
    let selected = contract
        .outcomes()
        .find(|outcome| outcome.export().path().eq(["family_2"]))
        .unwrap();
    let original = "pub fn main() -> bool { fixture::family_2(7) }\n\
        #[preview] pub fn sample() -> iced::Element<()> { panic!(\"not invoked\") }";
    let path = "/resident-fixture/main.rs";
    let mut inputs = rawr_import::surface::Snapshot::builder(&limits);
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
    let mut supervisor = rawr_import::supervisor::Owner::new();
    let request = rawr_import::bridge::fixture_generation_from_demand(
        demand.seal().unwrap(),
        rawr_import::profile::Proof::neutral(),
        &root.0,
        supervisor.revision().unwrap(),
        rawr_import::bridge::generate::VERSION,
    )
    .unwrap();
    let generated = request
        .generate(rawr_import::bridge::generate::generator())
        .unwrap();
    let carrier = rawr_import::runner::manifest::Carrier::transform(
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

/// A save that misses a structural row of a type the running build holds
/// natively is refused at that operation, which it names, and never
/// prepares: the program keeps running its previous generation (D1157.3).
#[test]
fn a_save_that_misses_a_resident_row_is_refused_at_its_operation() {
    let mut engine = compiler();
    crate::compile::captured::fixtures::structure(&mut engine);
    let owner = Owner::new(
        engine,
        account::Native::transform(account::fixtures::carrier()),
    );
    let mut cache = Cache::new();
    let source = "use structure::Cell; pub fn sample() -> i64 { let value = Cell(1); value.0 }";
    let Err(Error::Source(error)) = owner.compile_resident(&native_snapshot(source), &mut cache)
    else {
        panic!("a resident miss on a save is refused, never prepared");
    };
    let report = error.to_string();
    assert!(
        report.contains(
            "the running build holds no native code for constructing it of `structure::Cell`"
        ),
        "{report}"
    );
}

#[test]
fn plain_resident_compilation_takes_a_main_with_no_application_semantics() {
    let owner = retained();
    let mut cache = Cache::new();
    let before = owners(&owner);
    let Outcome::Compiled(compiled) = owner
        .compile_resident(&snapshot("fn main() { let value = 1 + 2; }"), &mut cache)
        .unwrap()
    else {
        panic!("a program with no native requirement needs no preparation");
    };
    let (compiled, top_level) = compiled.with_top_level();
    let (candidate, ..) = compiled.into_parts();
    drop((candidate, top_level));
    assert_eq!(owners(&owner), before);
    // A universe runner reports a native miss as the program's error.
    assert!(matches!(
        owner.compile_covered(&native_snapshot(
            "pub fn sample() -> i64 { native::new_function() }"
        )),
        Err(Error::Source(_))
    ));
    // A save's native miss is refused, never prepared (D1157.3), as a
    // source error is the program's own.
    assert!(matches!(
        owner.compile_resident(
            &native_snapshot("pub fn sample() -> i64 { native::new_function() }"),
            &mut cache
        ),
        Err(Error::Source(_))
    ));
    assert!(matches!(
        owner.compile_resident(
            &native_snapshot("pub fn sample() -> i64 { misspelled() }"),
            &mut cache
        ),
        Err(Error::Source(_))
    ));
    assert_eq!(owners(&owner), before);
}

/// A two-source package, its entry `main`.
fn package(main: &str) -> crate::snapshot::Snapshot {
    package_of(main, "// rawr\npub fn value() -> i64 { 41 }\n")
}

/// A two-source package, its entry `main` and its module `model`.
fn package_of(main: &str, model: &str) -> crate::snapshot::Snapshot {
    let root = std::path::Path::new("/evaluated");
    let entry = root.join("src/main.rs");
    crate::snapshot::Snapshot::new(
        entry.clone(),
        vec![
            (
                root.join("Cargo.toml"),
                "[package]\nname = \"evaluated\"\nversion = \"0.1.0\"\nedition = \"2024\"\n".into(),
            ),
            (entry, main.into()),
            (root.join("src/model.rs"), model.into()),
        ],
    )
    .unwrap()
}

/// A save to one file parses that file alone: the inline modules of
/// another file are remembered by their modules, not by the file they
/// share, where each evicted the others' parses and parsed again (#2698).
#[test]
fn a_save_parses_no_inline_module_of_a_file_it_kept() {
    let owner = retained();
    let mut cache = Cache::new();
    let main = "// rawr\nmod model;\nmod inner {\n    pub fn one() -> i64 { 1 }\n}\n\
        mod outer {\n    pub fn two() -> i64 { super::inner::one() + 1 }\n}\n\
        fn main() {\n    println!(\"{}\", model::value() + outer::two());\n}\n";
    let started = package(main);
    let Outcome::Compiled(_) = owner.compile_resident(&started, &mut cache).unwrap() else {
        panic!("a program with no native requirement needs no preparation");
    };
    let before = cache.parsed();
    let saved = package_of(main, "// rawr\npub fn value() -> i64 { 42 }\n");
    let Outcome::Compiled(_) = owner.compile_resident(&saved, &mut cache).unwrap() else {
        panic!("the save compiles");
    };
    assert_eq!(
        cache.parsed() - before,
        1,
        "the save parses the saved file alone"
    );
}

/// Code a debugger evaluates in a paused generation compiles from the
/// generation's parses and keeps nothing in the runner's cache: its
/// compile parses, reveals and lowers nothing into it, and the save after
/// it parses nothing again, as after no evaluation at all.
#[cfg(feature = "debugging")]
#[test]
fn an_evaluation_leaves_the_runner_s_cache_as_the_save_left_it() {
    let owner = retained();
    let mut cache = Cache::new();
    let main = "// rawr\nmod model;\nfn main() {\n    let value = model::value();\n    \
        println!(\"{value}\");\n}\n";
    let saved = package(main);
    let Outcome::Compiled(_) = owner.compile_resident(&saved, &mut cache).unwrap() else {
        panic!("a program with no native requirement needs no preparation");
    };
    let counts = |cache: &Cache| (cache.parsed(), cache.revealed(), cache.lowered());
    let after_save = counts(&cache);
    assert_eq!(after_save.0, 2, "the start parses both sources");
    let parses = cache
        .parses()
        .expect("a runner's cache remembers its parses");
    // The code written before the paused statement, as an evaluation
    // splices it into the paused file.
    let spliced = saved
        .with_text(
            std::path::Path::new("/evaluated/src/main.rs"),
            &main.replace("    println!", "    { let _ = value + 1; }\n    println!"),
        )
        .unwrap();
    owner
        .compiler()
        .compile_package_snapshot_with_positions(&spliced, Some(&parses))
        .unwrap_or_else(|error| panic!("the evaluated code compiles: {error}"));
    assert_eq!(counts(&cache), after_save, "the evaluation keeps nothing");
    let Outcome::Compiled(_) = owner.compile_resident(&saved, &mut cache).unwrap() else {
        panic!("the same save compiles again");
    };
    // A runner's lowering keys read the facades registered in the process,
    // which another test registering its own moves, so only the parses,
    // keyed by text alone, are compared here.
    assert_eq!(
        cache.parsed(),
        after_save.0,
        "the save after the evaluation parses the paused file's text from its parse"
    );
}
