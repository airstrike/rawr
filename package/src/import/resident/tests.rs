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
/// its attempt. A path nothing resolves is refused as rustc's own error
/// (D1157.4).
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
    let missing = "is not compiled into the running build";
    for (source, expected) in [
        (
            "use native::new_function; pub fn sample() -> i64 { new_function() }",
            "unresolved import `native::new_function`",
        ),
        ("pub fn sample() -> i64 { native::new_function() }", missing),
        ("pub fn sample(value: native::NewType) {}", missing),
        (
            "use structure::Cell; pub fn sample(value: Cell) { value.new_method(); }",
            missing,
        ),
        (
            "use structure::Cell; pub fn sample() { Cell::new_associated(); }",
            missing,
        ),
        (
            "use structure::Cell; pub fn sample() -> i64 { let value = Cell(1); value.0 }",
            missing,
        ),
    ] {
        let Err(Error::Source(error)) =
            owner.compile_resident(&native_snapshot(source), &mut cache)
        else {
            panic!("a save's native miss is refused, never prepared: {source}");
        };
        assert!(error.to_string().contains(expected), "{source}: {error}");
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

    include!("../../../../importer/generate/src/top_level.rs");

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
            "constructing it of `structure::Cell` is not compiled into the running build"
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

/// A path-crate workspace on disk for a runner's growth rounds (#2698):
/// the program `main`, a crate `parts` whose generic `shapes::twice`
/// calls `more::once`, and the crate `more`. The engine holds a facade of
/// each crate with no native code for either function, so each runs from
/// source once a round grows it.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct Growing {
    pub(crate) root: std::path::PathBuf,
}

#[cfg(not(target_arch = "wasm32"))]
impl Growing {
    pub(crate) fn new(name: &str, main: &str) -> Self {
        Self::with_twice(name, main, "(value.clone(), value)")
    }

    /// [`Self::new`], `twice`'s body returning `body`, which may call
    /// `more::inner::once`.
    pub(crate) fn with_twice(name: &str, main: &str, body: &str) -> Self {
        let twice = format!("pub fn twice<T: Clone>(value: T) -> (T, T) {{ {body} }}\n");
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/tmp")
            .join(format!("rawr-growing-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let files = [
            (
                "Cargo.toml",
                "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                 [dependencies]\nparts = { path = \"parts\" }\nmore = { path = \"more\" }\n\n\
                 [workspace]\n",
            ),
            ("src/main.rs", main),
            (
                "parts/Cargo.toml",
                "[package]\nname = \"parts\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                 [dependencies]\nmore = { path = \"../more\" }\n",
            ),
            ("parts/src/lib.rs", "pub mod boxes;\npub mod shapes;\n"),
            ("parts/src/boxes.rs", BOXED),
            ("parts/src/shapes.rs", twice.as_str()),
            (
                "more/Cargo.toml",
                "[package]\nname = \"more\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            ),
            ("more/src/lib.rs", "pub mod inner;\n"),
            (
                "more/src/inner.rs",
                "pub fn once<T>(value: T) -> T { value }\n",
            ),
        ];
        for (path, text) in files {
            let file = root.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        Self {
            root: std::fs::canonicalize(root).unwrap(),
        }
    }

    /// The program's snapshot, with the records file when a round kept one.
    pub(crate) fn snapshot(&self) -> crate::snapshot::Snapshot {
        let entry = self.root.join("src/main.rs");
        let mut files = vec![
            (
                self.root.join("Cargo.toml"),
                std::fs::read_to_string(self.root.join("Cargo.toml"))
                    .unwrap()
                    .into_boxed_str(),
            ),
            (
                entry.clone(),
                std::fs::read_to_string(&entry).unwrap().into_boxed_str(),
            ),
        ];
        let rawr = rawr_location::rawr_directory_here(&self.root);
        let records = crate::crate_source::records_path(&rawr);
        if let Ok(text) = std::fs::read_to_string(&records) {
            files.push((records, text.into_boxed_str()));
        }
        crate::snapshot::Snapshot::new(entry, files).unwrap()
    }

    /// The engine: the fixture compiler with a facade of each crate that
    /// holds no native code for its functions.
    pub(crate) fn engine() -> rawr_runtime::Engine {
        Self::engine_with_macros(&[])
    }

    /// [`Self::engine`], `parts`'s facade holding each `macro_rules!` of
    /// `macros` too, by its path in the crate and its source, as a
    /// runner's facade holds a crate's exported macros.
    pub(crate) fn engine_with_macros(macros: &[(&str, &str)]) -> rawr_runtime::Engine {
        Self::engine_holding(macros, &[])
    }

    /// [`Self::engine_with_macros`], `parts`'s facade holding native code
    /// for each function of `held` too, by its path in the crate, each
    /// `fn<T>(T) -> T`, as a runner's build holds a resident generic.
    pub(crate) fn engine_holding(macros: &[(&str, &str)], held: &[&str]) -> rawr_runtime::Engine {
        Self::engine_of(macros, held, Resident::None)
    }

    /// [`Self::engine`], `more`'s facade holding the resident type
    /// `inner::Mark<T>` too, and `inner::marked`, generic over the `T` its
    /// signature names inside it, as a runner's build holds a crate type
    /// and a template's item.
    pub(crate) fn engine_marking() -> rawr_runtime::Engine {
        Self::engine_of(&[], &[], Resident::Mark)
    }

    /// [`Self::engine`], `parts`'s facade holding the resident generic type
    /// `boxes::Boxed<T>` too, with its members `Boxed::new` and
    /// `Boxed::get` by their identities, as a runner's build holds a crate
    /// type for a stand-in's crossing.
    pub(crate) fn engine_boxing() -> rawr_runtime::Engine {
        Self::engine_of(&[], &[], Resident::Boxed)
    }

    /// [`Self::engine_boxing`], `parts`'s facade holding the generic
    /// `shapes::shown<S>(S) -> i64` too, by its identity, as a runner's
    /// build holds a crate function it calls a trait's members through.
    pub(crate) fn engine_showing() -> rawr_runtime::Engine {
        Self::engine_of(&[], &[], Resident::Shown)
    }

    /// [`Self::engine_holding`] with no macros, `parts`'s facade holding
    /// the resident type `shapes::Holder` too, with its generic method
    /// `keep<T>(&self, T) -> T` and its maker `shapes::holder() -> Holder`,
    /// as a runner's build holds a resident type and a generic member of
    /// its impls.
    pub(crate) fn engine_holding_holder(held: &[&str]) -> rawr_runtime::Engine {
        Self::engine_of(&[], held, Resident::Holder)
    }

    /// [`Self::engine`], `parts`'s facade holding `shapes::applied(i64,
    /// impl FnOnce(i64) -> i64) -> i64` too, by its identity, as a
    /// runner's facade holds iced's `container::layout`.
    pub(crate) fn engine_applying() -> rawr_runtime::Engine {
        Self::engine_of(&[], &[], Resident::Applied)
    }

    /// [`Self::engine`], `parts`'s facade holding `shapes::twice` and
    /// `boxes::again` too, each `fn<T>(T) -> T` by its identity
    /// ([`chain_selector`]), as a runner's build holds a crate generic at
    /// the instances its carrier lists.
    pub(crate) fn engine_chaining() -> rawr_runtime::Engine {
        Self::engine_of(&[], &[], Resident::Chain)
    }

    fn engine_of(
        macros: &[(&str, &str)],
        held: &[&str],
        resident: Resident,
    ) -> rawr_runtime::Engine {
        let mut engine = compiler();
        for (name, modules) in [
            ("parts", &["boxes", "shapes"][..]),
            ("more", &["inner"][..]),
        ] {
            let mut facade = rawr_runtime::host::facade::Builder::new(
                name,
                rawr_runtime::host::facade::Abi::new(1).unwrap(),
            )
            .unwrap();
            for module in modules {
                facade.module(*module).unwrap();
            }
            if name == "parts" {
                for path in held {
                    let mut function = rawr_runtime::host::signature::Builder::new();
                    function.type_parameter("T", &[]).unwrap();
                    function.parameter(rawr_runtime::host::type_ref::Type::parameter("T").unwrap());
                    function.output(rawr_runtime::host::type_ref::Type::parameter("T").unwrap());
                    facade
                        .item(
                            rawr_runtime::host::item::Definition::function(
                                *path,
                                function.finish(),
                            )
                            .unwrap(),
                        )
                        .unwrap();
                }
                if resident == Resident::Holder {
                    use rawr_runtime::host::{item, signature, type_ref};
                    facade.type_::<()>("shapes::Holder", &[], &[]).unwrap();
                    let mut keep = signature::Builder::new();
                    keep.type_parameter("T", &[]).unwrap();
                    keep.parameter(type_ref::Type::parameter("T").unwrap());
                    keep.output(type_ref::Type::parameter("T").unwrap());
                    facade
                        .item(
                            item::Definition::method(
                                "shapes::Holder::keep",
                                rawr_runtime::receiver::Mode::Shared,
                                keep.finish(),
                            )
                            .unwrap(),
                        )
                        .unwrap();
                    let mut make = signature::Builder::new();
                    make.output(type_ref::Type::registered("shapes::Holder").unwrap());
                    facade
                        .item(item::Definition::function("shapes::holder", make.finish()).unwrap())
                        .unwrap();
                }
                if resident == Resident::Shown {
                    use rawr_runtime::host::{item, signature, type_ref};
                    let mut shown = signature::Builder::new();
                    shown.type_parameter("S", &[]).unwrap();
                    shown.parameter(type_ref::Type::parameter("S").unwrap());
                    shown.output(type_ref::Type::builtin(type_ref::Builtin::I64));
                    facade
                        .item(
                            item::Definition::function("shapes::shown", shown.finish())
                                .unwrap()
                                .imported(shown_selector()),
                        )
                        .unwrap();
                }
                if matches!(resident, Resident::Boxed | Resident::Shown) {
                    use rawr_runtime::host::{item, signature, type_ref};
                    struct Boxed;
                    if resident == Resident::Shown {
                        // By its identity, which a use's types name it by.
                        facade
                            .imported_type(
                                "boxes::Boxed",
                                rawr_runtime::host::type_def::import::Identity::new(BOXED_TYPE),
                                &[rawr_runtime::capability::Kind::Clone],
                                Box::new(["T".into()]),
                                Box::new([None]),
                                rawr_runtime::Shared::new(
                                    rawr_runtime::host::type_def::Shape::Struct {
                                        form: rawr_runtime::host::type_def::Form::Record,
                                        constructor: None,
                                        fields: Box::default(),
                                        constructible: false,
                                        unsupported: None,
                                        layout: None,
                                        places: Default::default(),
                                    },
                                ),
                                &mut rawr_runtime::host::TestImportAllocation::default(),
                            )
                            .unwrap();
                    } else {
                        facade.type_::<Boxed>("boxes::Boxed", &["T"], &[]).unwrap();
                    }
                    let boxed = || {
                        type_ref::Type::applied(
                            "boxes::Boxed",
                            [type_ref::Type::parameter("T").unwrap()],
                        )
                        .unwrap()
                    };
                    let mut new = signature::Builder::new();
                    new.type_parameter("T", &[]).unwrap();
                    new.parameter(type_ref::Type::parameter("T").unwrap());
                    new.output(boxed());
                    facade
                        .item(
                            item::Definition::associated_function(
                                "boxes::Boxed::new",
                                new.finish(),
                            )
                            .unwrap()
                            .imported(
                                rawr_identity::Selector::AssociatedFunction {
                                    item: rawr_identity::Definition::authenticated([0x62; 32]),
                                },
                            ),
                        )
                        .unwrap();
                    if resident == Resident::Shown {
                        // `boxes::wrap<T>(T) -> Boxed<T>` and its like
                        // `shapes::wrapped` of another module, each by its
                        // identity.
                        for (path, identity) in [("boxes::wrap", 0x77), ("shapes::wrapped", 0x78)] {
                            let mut wrap = signature::Builder::new();
                            wrap.type_parameter("T", &[]).unwrap();
                            wrap.parameter(type_ref::Type::parameter("T").unwrap());
                            wrap.output(boxed());
                            facade
                                .item(
                                    item::Definition::function(path, wrap.finish())
                                        .unwrap()
                                        .imported(rawr_identity::Selector::Function {
                                            item: rawr_identity::Definition::authenticated(
                                                [identity; 32],
                                            ),
                                        }),
                                )
                                .unwrap();
                        }
                    }
                    let mut get = signature::Builder::new();
                    get.type_parameter("T", &[]).unwrap();
                    get.output(type_ref::Type::parameter("T").unwrap());
                    facade
                        .item(
                            item::Definition::method(
                                "boxes::Boxed::get",
                                rawr_runtime::receiver::Mode::Owned,
                                get.finish(),
                            )
                            .unwrap()
                            .imported(
                                rawr_identity::Selector::Method {
                                    item: rawr_identity::Definition::authenticated([0x67; 32]),
                                    receiver: rawr_identity::ownership::Receiver::Owned,
                                },
                            ),
                        )
                        .unwrap();
                }
                if resident == Resident::Applied {
                    use rawr_runtime::host::{item, signature, type_ref};
                    let i64 = || type_ref::Type::builtin(type_ref::Builtin::I64);
                    let mut applied = signature::Builder::new();
                    applied.parameter(i64());
                    applied.parameter(type_ref::Type::callable(i64(), i64()));
                    applied.output(i64());
                    facade
                        .item(
                            item::Definition::function("shapes::applied", applied.finish())
                                .unwrap()
                                .imported(rawr_identity::Selector::Function {
                                    item: rawr_identity::Definition::authenticated([0x41; 32]),
                                }),
                        )
                        .unwrap();
                }
                if resident == Resident::Chain {
                    use rawr_runtime::host::{item, signature, type_ref};
                    for path in ["shapes::twice", "boxes::again"] {
                        let mut function = signature::Builder::new();
                        function.type_parameter("T", &[]).unwrap();
                        function.parameter(type_ref::Type::parameter("T").unwrap());
                        function.output(type_ref::Type::parameter("T").unwrap());
                        facade
                            .item(
                                item::Definition::function(path, function.finish())
                                    .unwrap()
                                    .imported(chain_selector(path)),
                            )
                            .unwrap();
                    }
                }
                for (path, source) in macros {
                    facade
                        .item(
                            rawr_runtime::host::item::Definition::macro_rules(
                                *path, *source, "parts",
                            )
                            .unwrap(),
                        )
                        .unwrap();
                }
            }
            // The resident `more::inner::Mark<T>`, and `inner::marked<T>(T,
            // Option<Mark<T>>) -> T`, whose signature names its parameter
            // inside it, so it is compiled per instance (D629).
            if name == "more" && resident == Resident::Mark {
                use rawr_runtime::host::{item, signature, type_ref};
                facade.type_::<()>("inner::Mark", &["T"], &[]).unwrap();
                let mut marked = signature::Builder::new();
                marked.type_parameter("T", &[]).unwrap();
                marked.parameter(type_ref::Type::parameter("T").unwrap());
                marked.parameter(type_ref::Type::option(
                    type_ref::Type::applied(
                        "inner::Mark",
                        [type_ref::Type::parameter("T").unwrap()],
                    )
                    .unwrap(),
                ));
                marked.output(type_ref::Type::parameter("T").unwrap());
                facade
                    .item(
                        item::Definition::function("inner::marked", marked.finish())
                            .unwrap()
                            .imported(rawr_identity::Selector::Function {
                                item: rawr_identity::Definition::authenticated(MARKED),
                            }),
                    )
                    .unwrap();
                // The resident `inner::Marker`, with the generic method
                // `marked<T>(&self, T, Option<Mark<T>>) -> T` of its
                // inherent impl and its maker `inner::marker() -> Marker`.
                struct Marker;
                facade.type_::<Marker>("inner::Marker", &[], &[]).unwrap();
                let mut method = signature::Builder::new();
                method.type_parameter("T", &[]).unwrap();
                method.parameter(type_ref::Type::parameter("T").unwrap());
                method.parameter(type_ref::Type::option(
                    type_ref::Type::applied(
                        "inner::Mark",
                        [type_ref::Type::parameter("T").unwrap()],
                    )
                    .unwrap(),
                ));
                method.output(type_ref::Type::parameter("T").unwrap());
                facade
                    .item(
                        item::Definition::method(
                            "inner::Marker::marked",
                            rawr_runtime::receiver::Mode::Shared,
                            method.finish(),
                        )
                        .unwrap()
                        .imported(marker_marked()),
                    )
                    .unwrap();
                let mut associated = signature::Builder::new();
                associated.type_parameter("T", &[]).unwrap();
                associated.parameter(type_ref::Type::parameter("T").unwrap());
                associated.parameter(type_ref::Type::option(
                    type_ref::Type::applied(
                        "inner::Mark",
                        [type_ref::Type::parameter("T").unwrap()],
                    )
                    .unwrap(),
                ));
                associated.output(type_ref::Type::parameter("T").unwrap());
                facade
                    .item(
                        item::Definition::associated_function(
                            "inner::Marker::make",
                            associated.finish(),
                        )
                        .unwrap()
                        .imported(marker_make()),
                    )
                    .unwrap();
                let mut make = signature::Builder::new();
                make.output(type_ref::Type::registered("inner::Marker").unwrap());
                facade
                    .item(item::Definition::function("inner::marker", make.finish()).unwrap())
                    .unwrap();
            }
            // `more::inner::once<T>`, which the build holds at no instance.
            if name == "more" {
                let mut once = rawr_runtime::host::signature::Builder::new();
                once.type_parameter("T", &[]).unwrap();
                once.parameter(rawr_runtime::host::type_ref::Type::parameter("T").unwrap());
                once.output(rawr_runtime::host::type_ref::Type::parameter("T").unwrap());
                facade
                    .item(
                        rawr_runtime::host::item::Definition::function(
                            "inner::once",
                            once.finish(),
                        )
                        .unwrap()
                        .imported(rawr_identity::Selector::Function {
                            item: rawr_identity::Definition::authenticated([0x47; 32]),
                        }),
                    )
                    .unwrap();
            }
            engine
                .register_host_facade(facade.finish().unwrap())
                .unwrap();
        }
        engine
    }
}

/// The resident type a [`Growing`] engine's facades hold beside the
/// crates' functions.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, PartialEq, Eq)]
enum Resident {
    None,
    /// `parts::shapes::Holder`, with its generic method and its maker.
    Holder,
    /// `parts::boxes::Boxed<T>`, with its members.
    Boxed,
    /// [`Self::Boxed`], with `parts::shapes::shown<S>`.
    Shown,
    /// `more::inner::Mark<T>`, with the generic function `marked`.
    Mark,
    /// `parts::shapes::twice<T>` and `parts::boxes::again<T>`.
    Chain,
    /// `parts::shapes::applied`, generic over the closure it takes alone.
    Applied,
}

/// The selector of the fixture's `parts::shapes::twice` or
/// `parts::boxes::again` where an engine holds them by their identities
/// ([`Growing::engine_chaining`]).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn chain_selector(path: &str) -> rawr_identity::Selector {
    let identity = if path == "shapes::twice" { 0x74 } else { 0x61 };
    rawr_identity::Selector::Function {
        item: rawr_identity::Definition::authenticated([identity; 32]),
    }
}

/// The identity of the fixture's resident `parts::boxes::Boxed` where an
/// engine holds it by one ([`Growing::engine_showing`]).
#[cfg(not(target_arch = "wasm32"))]
const BOXED_TYPE: [u8; 32] = [0x42; 32];

/// The identity of the trait whose stand-in the fixture's build holds
/// `shown` at.
#[cfg(not(target_arch = "wasm32"))]
const SHOW_TRAIT: [u8; 32] = [0x53; 32];

/// The selector of the fixture's `parts::shapes::shown`.
#[cfg(not(target_arch = "wasm32"))]
fn shown_selector() -> rawr_identity::Selector {
    rawr_identity::Selector::Function {
        item: rawr_identity::Definition::authenticated([0x73; 32]),
    }
}

/// The identity of the fixture's `more::inner::marked`.
#[cfg(not(target_arch = "wasm32"))]
const MARKED: [u8; 32] = [0x4d; 32];

/// The selector of the fixture's `more::inner::Marker::make`.
#[cfg(not(target_arch = "wasm32"))]
fn marker_make() -> rawr_identity::Selector {
    rawr_identity::Selector::AssociatedFunction {
        item: rawr_identity::Definition::authenticated([0x6e; 32]),
    }
}

/// The selector of the fixture's `more::inner::Marker::marked`.
#[cfg(not(target_arch = "wasm32"))]
fn marker_marked() -> rawr_identity::Selector {
    rawr_identity::Selector::Method {
        item: rawr_identity::Definition::authenticated([0x6d; 32]),
        receiver: rawr_identity::ownership::Receiver::Shared,
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for Growing {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// A body of the fixture's `shapes` module that builds `Pair`, a type of
/// its own module the build doesn't hold: no piece declares a type, so the
/// load of a compile whose program calls a function with such a body opens
/// the module for it (D1187.5).
#[cfg(not(target_arch = "wasm32"))]
const PAIRED: &str =
    "{ let pair = Pair { first: value.clone(), second: value }; (pair.first, pair.second) }";

/// The fixture's `Pair`, which [`PAIRED`] builds.
#[cfg(not(target_arch = "wasm32"))]
const PAIR: &str = "pub struct Pair<T> { pub first: T, pub second: T }\n";

/// The fixture's `boxes` module: `Boxed<T>`, a generic type no facade
/// holds, with an inherent impl that makes and opens one.
#[cfg(not(target_arch = "wasm32"))]
const BOXED: &str = "pub struct Boxed<T> { value: T }\n\
    impl<T> Boxed<T> {\n    pub fn new(value: T) -> Self { Self { value } }\n    \
    pub fn get(self) -> T { self.value }\n}\n";

/// The program `growing` holds, compiled by `owner` lent `cache` in a
/// runner's rounds, written out with the records its rounds kept.
#[cfg(not(target_arch = "wasm32"))]
fn grown(owner: &Owner, cache: &mut Cache, growing: &Growing) -> (String, String) {
    let Outcome::Compiled(compiled) = owner
        .compile_resident(&growing.snapshot(), cache)
        .unwrap_or_else(|error| panic!("the program compiles: {error}"))
    else {
        panic!("a save never prepares");
    };
    let (candidate, ..) = compiled.into_parts();
    let (_, ast) = candidate.with_top_level();
    let rawr = rawr_location::rawr_directory_here(&growing.root);
    let records =
        std::fs::read_to_string(crate::crate_source::records_path(&rawr)).unwrap_or_default();
    (format!("{ast:?}"), records)
}

/// A use that needs two growths (#2698): `twice`, which the build holds
/// no native code for, runs from source by the round its import fails
/// in, and `more::inner::once` at `i64`, which the build holds at no
/// instance, by the next, whose lowering finds the use once the import
/// resolves. The runner's rounds end at the program a fresh runner
/// compiles from the records they kept, in one round.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_use_that_needs_two_growths_ends_as_a_fresh_compile_of_the_final_records() {
    let growing = Growing::new(
        "two",
        "// rawr\nuse parts::shapes::twice;\n\
         fn main() { let _ = twice(1i64); let _ = more::inner::once(2i64); }\n",
    );
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (grown_program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(
        records, "",
        "each runs from source in the first compile (D1187.3)"
    );
    let (fresh_program, fresh_records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh_records, records, "a fresh compile grows nothing more");
    assert_eq!(fresh_program, grown_program);
}

/// A body a round runs from source calls another crate's function the
/// build holds at no instance (#2698): the next round runs the callee
/// from source, kept by the caller's module, and the caller's call
/// reaches that from-source callee, never the native path again. The
/// rounds end as a fresh compile of the records they kept.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_from_source_bodys_call_of_another_crate_reaches_its_grown_callee() {
    let growing = Growing::with_twice(
        "cross",
        "// rawr\nuse parts::shapes::twice;\nfn main() { let _ = twice(1i64); }\n",
        "(more::inner::once(value.clone()), value)",
    );
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (grown_program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(
        records, "",
        "each runs from source in the first compile (D1187.3)"
    );
    let (fresh_program, fresh_records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh_records, records, "a fresh compile grows nothing more");
    assert_eq!(fresh_program, grown_program);
}

/// A runner's load of `snapshot` after `previous`, through `parses`: the
/// graph, by its `Debug`, and the load kept for the next.
#[cfg(not(target_arch = "wasm32"))]
fn kept_load(
    previous: Option<&crate::graph::kept::Kept>,
    snapshot: &crate::snapshot::Snapshot,
    parses: &crate::Cells,
) -> (String, crate::graph::kept::Kept) {
    let engine = Growing::engine();
    let (graph, kept) = crate::graph::kept::Kept::load(
        previous,
        snapshot,
        crate::graph::kept::Lent {
            engine: &engine,
            cells: parses,
            answers: &mut rawr_resolve::project::cargo::Answers::new(),
            carried: &crate::crate_source::Carried::default(),
            carrier: None,
        },
    )
    .unwrap();
    assert!(
        !graph.entry_package().crate_sources().is_empty(),
        "the load opens `shapes`"
    );
    (format!("{graph:?}"), kept)
}

/// A save that changes only a program body reuses the crate modules the
/// load before it opened, as they were found, and loads the graph a fresh
/// load makes; a save whose records seed another module finds them again
/// (D1152.1, D1167.2, #2698).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_kept_load_reuses_its_opened_modules_while_their_inputs_hold() {
    use crate::crate_source::{keep_in, program_item, program_items, Cause};
    use crate::graph::kept::found_count;
    use rawr_runtime::ImmutableString;

    let main = "// rawr\nuse parts::shapes::twice;\n\
                fn helper() -> (i64, i64) { twice(1i64) }\n\
                fn main() { let _ = helper(); }\n";
    let growing = Growing::new("listed", main);
    let entry = growing.root.join("src/main.rs");
    let rawr = rawr_location::rawr_directory_here(&growing.root);
    let keep = |text: &str, at: &str, module: [&str; 2], seed: &str| {
        let item = program_item(&entry, text, text.find(at).unwrap()).unwrap();
        assert!(keep_in(
            &rawr,
            &program_items([(entry.as_path(), text)].into_iter()),
            &Cause::Item(item),
            &[(module.map(ImmutableString::from).into(), seed.to_owned())],
        ));
    };
    // A check found that `helper`'s call runs `twice` from source.
    keep(
        main,
        "twice(1i64)",
        ["parts", "shapes"],
        "parts|shapes|twice",
    );
    let parses = crate::Cells::in_memory();
    let (_, started) = kept_load(None, &growing.snapshot(), &parses);
    let edited = main.replace("let _ = helper();", "let _ = helper();\n    let _ = 2;");
    std::fs::write(&entry, &edited).unwrap();
    let saved = growing.snapshot();
    let found = found_count();
    let (graph, kept) = kept_load(Some(&started), &saved, &parses);
    assert_eq!(found_count(), found, "the save reuses the opened modules");
    let (fresh, _) = kept_load(None, &saved, &parses);
    assert_eq!(found_count(), found + 1, "a fresh load finds them");
    assert_eq!(graph, fresh, "the reused list loads as a fresh one");
    // The records now seed `more::inner` too, which the save's load opens.
    keep(&edited, "helper()", ["more", "inner"], "more|inner|once");
    let seeded = growing.snapshot();
    let (graph, _) = kept_load(Some(&kept), &seeded, &parses);
    assert_eq!(found_count(), found + 2, "changed seeds find them again");
    let (fresh, _) = kept_load(None, &seeded, &parses);
    assert_eq!(graph, fresh);
}

/// A growth round's load keeps the program's sources the round before it
/// loaded, and what the round's records run from source joins them
/// (D1152.1, #2698): once the rounds end, the kept load of the final
/// records patches the program and makes the graph a fresh load of them
/// makes.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_growth_rounds_kept_graph_loads_as_a_fresh_load_of_the_final_records() {
    let growing = Growing::new(
        "kept",
        "// rawr\nuse parts::shapes::twice;\n\
         fn main() { let _ = twice(1i64); let _ = more::inner::once(2i64); }\n",
    );
    let owner = Owner::new(
        Growing::engine(),
        account::Native::transform(account::fixtures::carrier()),
    );
    let mut cache = Cache::new();
    let _ = grown(&owner, &mut cache, &growing);
    let snapshot = growing.snapshot();
    let engine = owner.engine();
    assert!(
        cache
            .graph
            .as_ref()
            .is_some_and(|kept| kept.patches(&snapshot, engine)),
        "the rounds' records change no program source"
    );
    let kept = cache.load_snapshot(engine, &snapshot).unwrap();
    let (fresh, _) = crate::graph::kept::Kept::load(
        None,
        &snapshot,
        crate::graph::kept::Lent {
            engine,
            cells: &crate::Cells::in_memory(),
            answers: &mut rawr_resolve::project::cargo::Answers::new(),
            carried: &cache.carried,
            carrier: None,
        },
    )
    .unwrap();
    assert_eq!(format!("{kept:?}"), format!("{fresh:?}"));
}

/// A save whose load opens more of a module the save before it opened, so
/// the module's text changes, while every other unit keeps its declaring
/// (D1152.2, #2698): `twice` and `thrice` each build the module's `Pair`,
/// which no piece declares, so the load opens the module with each the
/// program calls (D1187.5). The runner ends at the program a fresh runner
/// compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_growth_that_changes_an_opened_modules_text_ends_as_a_fresh_compile() {
    let growing = Growing::new(
        "changed",
        "// rawr\nuse parts::shapes::twice;\nfn main() { let _ = twice(1i64); }\n",
    );
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        format!(
            "pub fn twice<T: Clone>(value: T) -> (T, T) {PAIRED}\n\
             pub fn thrice<T: Clone>(value: T) -> (T, T) {PAIRED}\n{PAIR}"
        ),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let runner = owner();
    let mut cache = Cache::new();
    let (_, records) = grown(&runner, &mut cache, &growing);
    assert_eq!(records, "", "no round grew (D1187.5)");
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nuse parts::shapes::{thrice, twice};\n\
         fn main() { let _ = twice(1i64); let _ = thrice(2i64); }\n",
    )
    .unwrap();
    let (saved, records) = grown(&runner, &mut cache, &growing);
    assert_eq!(records, "", "no round grew (D1187.5)");
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, saved);
}

/// A save whose load makes an opened module with one more item keeps what
/// each of its other items' readings, demand reads and body lowerings
/// read: each reads its own item's text and what its own names reach, not
/// the module's whole text (#2698). `twice` and `thrice` each build the
/// module's `Pair`, which no piece declares, so the load opens the module
/// with each the program calls (D1187.5). The runner ends at the program a fresh runner
/// compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_growth_that_adds_an_item_to_an_opened_module_keeps_what_its_other_items_read() {
    let growing = Growing::new(
        "items",
        "// rawr\nuse parts::shapes::twice;\nfn main() { let _ = twice(1i64); }\n",
    );
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        format!(
            "pub fn thrice<T: Clone>(value: T) -> (T, T) {PAIRED}\n\
             pub fn twice<T: Clone>(value: T) -> (T, T) {PAIRED}\n{PAIR}"
        ),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let runner = owner();
    let mut cache = Cache::new();
    let (_, records) = grown(&runner, &mut cache, &growing);
    assert_eq!(records, "", "no round grew (D1187.5)");
    let item_keys = |cache: &Cache| {
        cache
            .lowerings
            .item_keys()
            .expect("the save's reveal read its program")
            .clone()
    };
    let before = item_keys(&cache);
    assert!(
        before.read().any(|item| item.contains("name: \"twice")),
        "twice is an item of its opened module: {:?}",
        before.read().collect::<Vec<_>>()
    );
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nuse parts::shapes::{thrice, twice};\n\
         fn main() { let _ = twice(1i64); let _ = thrice(2i64); }\n",
    )
    .unwrap();
    let (saved, records) = grown(&runner, &mut cache, &growing);
    assert_eq!(records, "", "no round grew (D1187.5)");
    let changed = before
        .changed(&item_keys(&cache))
        .into_iter()
        .filter(|(item, _)| item.contains("name: \"twice"))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert!(changed.is_empty(), "{changed:#?}");
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, saved);
}

/// A runner's start keeps what a save reuses (#2698): its compile keeps
/// each unit's resolution in the runner's cache, and the save thread's
/// first compile reuses them, and the crate modules the start made on
/// its own thread, which that compile makes none of again. It compiles
/// the program a fresh runner's save compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_save_on_another_thread_reuses_what_the_start_kept() {
    const MARK: &str = "StartMark";
    let growing = Growing::with_twice(
        "start",
        "// rawr\nuse parts::shapes::twice;\ntype Size = i64;\n\
         fn main() { let size: Size = 1; let _ = twice(size); let _ = more::inner::once(2i64); }\n",
        PAIRED,
    );
    // `twice` builds its module's `Pair`, which no piece declares, so the
    // start's load opens the module (D1187.5).
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(&shapes, format!("{twice}{PAIR}")).unwrap();
    let owner = Owner::new(
        Growing::engine(),
        account::Native::transform(account::fixtures::carrier()),
    );
    // The check's rounds, which keep the records the runner starts from.
    let (fresh, _) = grown(&owner, &mut Cache::new(), &growing);
    let mut cache = Cache::new();
    owner
        .compiler()
        .compile_package_snapshot_generation_with_top_level(&growing.snapshot(), Some(&mut cache))
        .unwrap_or_else(|error| panic!("the start compiles: {error}"));
    assert!(
        cache.resolutions.kept() > 0,
        "the start keeps its resolutions"
    );
    let marked = cache.resolutions.mark(MARK);
    assert!(marked > 0, "the root's resolution binds an alias");
    let saved = owner.clone();
    let (program, made, given) = std::thread::scope(|scope| {
        scope
            .spawn(|| {
                // What the save's load gives this thread first.
                if let Some(held) = cache.held.take() {
                    held.give();
                }
                let given = crate::graph::made::made_count();
                let (program, _) = grown(&saved, &mut cache, &growing);
                let made = crate::graph::made::made_count();
                (program, made, given)
            })
            .join()
            .unwrap()
    });
    assert!(
        given > 0,
        "the save thread holds the modules the start made"
    );
    assert_eq!(made, given, "the save makes no crate module again");
    assert_eq!(
        cache.resolutions.marked(MARK),
        marked,
        "the save reuses each resolution the start kept"
    );
    assert_eq!(program, fresh);
}

/// A later runner, of fresh process state but the same disk, reuses what
/// an earlier runner read of a crate-source module (#2698): `twice` builds
/// its module's `Pair`, which no piece declares, so the load opens the
/// module (D1187.5). The later runner reads no body again, each key's file
/// read the first time it looks the key up, and it compiles the program
/// the earlier runner compiled.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_later_runner_reuses_the_reads_an_earlier_runner_s_growth_rounds_made() {
    let growing = Growing::with_twice(
        "runners",
        "// rawr\nuse parts::shapes::twice;\n\
         fn main() { let _ = twice(1i64); let _ = more::inner::once(2i64); }\n",
        PAIRED,
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(&shapes, format!("{twice}{PAIR}")).unwrap();
    let directory = growing.root.join("target/rawr");
    // One engine for both runners: a runner's keys read the facades
    // registered in its process, which a second engine's moves.
    let owner = Owner::new(
        Growing::engine(),
        account::Native::transform(account::fixtures::carrier()),
    );
    // Each runner on a thread of its own, whose crate modules none made.
    let run = |owner: &Owner| {
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let mut cache = Cache::in_directory(&directory);
                    let (program, records) = grown(owner, &mut cache, &growing);
                    (program, records, cache.revealed())
                })
                .join()
                .unwrap()
        })
    };
    let (earlier, records, read) = run(&owner);
    assert_eq!(records, "", "no round grew (D1187.5)");
    assert!(read > 0, "the earlier runner reads the bodies afresh");
    let (later, _, read) = run(&owner);
    assert_eq!(read, 0, "the later runner reads no body again");
    assert_eq!(later, earlier);
}

/// A crate module run from source that declares a function `twice` beside
/// the crate's exported macro `twice!`, as iced_widget's `column` and
/// `column!` (#2698): the module opens for `thrice`, whose body calls
/// `twice`, a callee the build doesn't hold, so `twice` runs from source
/// with it (D1152.4). A save that then calls `twice(..)` too binds both of
/// `twice`'s namespaces through `use parts::shapes::{thrice, twice}`, as
/// rustc's import does, so `twice(..)` calls the from-source function and
/// `twice![..]` expands the macro the facade holds. The runner ends at the
/// program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_import_of_a_from_source_function_beside_a_crate_macro_binds_both() {
    let growing = Growing::new(
        "namespaces",
        "// rawr\nuse parts::shapes::{thrice, twice};\n\
         fn main() { let _ = thrice(1i64); let _ = twice![2i64]; }\n",
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!(
            "{twice}pub fn thrice<T: Clone>(value: T) -> (T, T, T) \
             {{ let (first, second) = twice(value.clone()); (first, second, value) }}\n"
        ),
    )
    .unwrap();
    let macros = [(
        "shapes::twice",
        "macro_rules! twice { ($value:expr) => { ($value, $value) }; }",
    )];
    let owner = || {
        Owner::new(
            Growing::engine_with_macros(&macros),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let runner = owner();
    let mut cache = Cache::new();
    let (_, records) = grown(&runner, &mut cache, &growing);
    assert_eq!(
        records, "",
        "each runs from source in the first compile (D1187.3)"
    );
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nuse parts::shapes::{thrice, twice};\n\
         fn main() { let _ = thrice(1i64); let _ = twice![2i64]; let _ = twice(3i64); }\n",
    )
    .unwrap();
    let (saved, after) = grown(&runner, &mut cache, &growing);
    assert_eq!(after, records, "the save grows nothing more");
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, saved);
}

/// A crate macro whose expansion calls a native function and two
/// functions that run from source, as log's `trace!` calls the native
/// `max_level()` and the from-source `__private_api::log(..)`: every
/// token of the expansion stands at the macro's place, so each call is
/// told apart by the item it names. The native call stays the native
/// item, never a from-source declaration kept at that place (it took
/// `log`'s and was refused, E0061), and each from-source call keeps its
/// own declaration there.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_macros_native_call_beside_a_from_source_call_stays_native() {
    let growing = Growing::new(
        "macro-calls",
        "// rawr\nfn main() { let pair: (i64, i64) = parts::shapes::thrice(1i64); let _ = pair; }\n",
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!(
            "{twice}pub fn stay<T>(value: T) -> T {{ value }}\n\
             pub fn once<T>(value: T) -> T {{ value }}\n\
             #[macro_export]\n\
             macro_rules! traced {{ ($value:expr) => {{ $crate::shapes::twice($crate::shapes::once($crate::shapes::stay($value))) }}; }}\n\
             pub fn thrice<T: Clone>(value: T) -> (T, T) {{ traced!(value) }}\n"
        ),
    )
    .unwrap();
    let macros = [(
        "shapes::traced",
        "macro_rules! traced { ($value:expr) => { $crate::shapes::twice($crate::shapes::once($crate::shapes::stay($value))) }; }",
    )];
    let owner = || {
        Owner::new(
            Growing::engine_holding(&macros, &["shapes::stay"]),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1186.2)");
    assert!(
        program.contains("rawr.intrinsic.parts::shapes::stay"),
        "`stay` is the native item: {program}"
    );
    assert!(
        program.contains("__rawr_crate__parts__shapes::twice")
            && program.contains("__rawr_crate__parts__shapes::once"),
        "`twice` and `once` each run from source: {program}"
    );
}

/// A crate function that runs from source, bounded by a trait of a
/// private module whose only impl is for `()`, called through a crate
/// macro a save first calls, as log's `trace!` calls
/// `__private_api::log<K: KVs>` with `()`: the floor can't name the
/// trait, so it runs from source, its module's piece reading the parent's
/// alias through `super::`, with the module's impl of it (D1197.2). The
/// save compiles, and the program is the one a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_from_source_function_bounded_by_a_private_modules_trait_runs_with_its_impls() {
    let growing = Growing::new(
        "private-trait",
        "// rawr\nfn main() { let _ = parts::shapes::twice(1i64); }\n",
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!(
            "{twice}use self::hidden::Kv;\n\
             pub type Small = u8;\n\
             mod hidden {{ pub trait Kv {{ fn into_kv(self) -> Option<super::Small>; }} }}\n\
             impl Kv for () {{ fn into_kv(self) -> Option<Small> {{ None }} }}\n\
             pub fn logged<K: Kv>(kvs: K) -> u8 {{ match kvs.into_kv() {{ Some(n) => n, None => 7 }} }}\n\
             #[macro_export]\n\
             macro_rules! logs {{ () => {{ $crate::shapes::logged(()) }}; }}\n\
             pub fn noted<T: Clone>(value: T) -> (T, u8) {{ (value, logs!()) }}\n"
        ),
    )
    .unwrap();
    let macros = [(
        "shapes::logs",
        "macro_rules! logs { () => { $crate::shapes::logged(()) }; }",
    )];
    let owner = || {
        Owner::new(
            Growing::engine_with_macros(&macros),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let runner = owner();
    let mut cache = Cache::new();
    let _ = grown(&runner, &mut cache, &growing);
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nfn main() { let _ = parts::shapes::twice(1i64); let _ = parts::shapes::noted(2i64); }\n",
    )
    .unwrap();
    let (saved, records) = grown(&runner, &mut cache, &growing);
    assert_eq!(records, "", "the save grows nothing (D1187.3)");
    assert!(
        saved.contains("__rawr_crate__parts__shapes::logged") && saved.contains("into_kv"),
        "`logged` and the trait's impl run from source: {saved}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, saved);
}

/// A save that imports a crate's generic function the base never named,
/// beside a module of its name the build's facade holds, as M1's edit1
/// imports `iced::widget::container` (iced_widget's module `container`
/// and `helpers`'s function `container`) on a base that never imported
/// it (#2698). The import binds the module and the function: the save's
/// call runs the function from source in its first compile, and the
/// program is the one a fresh runner compiles (D1186.1, D1186.2).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_import_of_an_unheld_crate_generic_beside_a_held_module_of_its_name_binds_both() {
    let growing = Growing::new(
        "beside",
        "// rawr\nfn main() { let _ = parts::shapes::twice(1i64); }\n",
    );
    std::fs::write(
        growing.root.join("parts/src/lib.rs"),
        "pub mod boxes;\npub mod shapes;\npub fn shapes<T>(value: T) -> T { value }\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let runner = owner();
    let mut cache = Cache::new();
    let _ = grown(&runner, &mut cache, &growing);
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nuse parts::shapes;\n\
         fn main() { let _ = shapes::twice(1i64); let _ = shapes(2i64); }\n",
    )
    .unwrap();
    let (saved, records) = grown(&runner, &mut cache, &growing);
    assert_eq!(records, "", "the save grows nothing (D1187.3)");
    assert!(
        saved.contains("rawr.function.app::__rawr_crate__parts::shapes"),
        "the call runs the function's piece: {saved}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, saved);
}

/// A generic of a crate module the running build holds natively stays
/// native once the module opens from source for another of its items
/// (D1156.1, D1136.2, #2698), reached by name or as a method:
/// `parts::shapes::stay`, which the facade holds, is no seed's, so the
/// module's text leaves it out and its use reaches the native item through
/// the module's glob; and `Holder::keep`, a generic method of the resident
/// type `Holder`, stays the native type's method, while `twice`, a miss,
/// runs from source. The rounds end at the program a fresh runner
/// compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_native_generic_stays_native_once_its_module_opens_for_another_item() {
    let growing = Growing::new(
        "resident",
        "// rawr\nuse parts::shapes::{holder, stay, twice};\n\
         fn main() { let _ = twice(1i64); let _ = stay(2i64); let _ = holder().keep(3i64); }\n",
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!(
            "{twice}pub fn stay<T>(value: T) -> T {{ value }}\n\
             pub struct Holder;\n\
             impl Holder {{ pub fn keep<T>(&self, value: T) -> T {{ value }} }}\n\
             pub fn holder() -> Holder {{ Holder }}\n"
        ),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_holding_holder(&["shapes::stay"]),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (grown_program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(
        records, "",
        "each runs from source in the first compile (D1187.3)"
    );
    for native in ["stay", "keep", "holder", "Holder"] {
        assert!(
            !records.contains(&format!("|shapes|{native}")),
            "{native} stays native: {records}"
        );
    }
    assert!(
        grown_program.contains("rawr.intrinsic.parts::shapes::stay")
            && !grown_program.contains("__rawr_crate__parts__shapes::stay"),
        "`stay` calls the native item: {grown_program}"
    );
    assert!(
        !grown_program.contains("__rawr_inherent__Holder"),
        "`keep` is the native type's method: {grown_program}"
    );
    let (fresh_program, fresh_records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh_records, records, "a fresh compile grows nothing more");
    assert_eq!(fresh_program, grown_program);
}

/// A private item of a module run from source that no use reaches and
/// that can't resolve, as one naming a path its crate doesn't hold, fails
/// nothing (D1152.4, #2698): the module declares it with its other items,
/// the round keeps its failure as its own, and the save compiles as a
/// fresh runner compiles it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_unreached_item_that_cannot_resolve_fails_no_save() {
    let growing = Growing::new(
        "unreached",
        "// rawr\nuse parts::shapes::twice;\nfn main() { let _ = twice(1i64); }\n",
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!("{twice}fn broken<T>(value: T) -> T {{ nowhere::to_be_found(value) }}\n"),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (grown_program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(
        records, "",
        "each runs from source in the first compile (D1187.3)"
    );
    let (fresh_program, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh_program, grown_program);
}

/// A `use` whose group names two crate functions the build holds no
/// native code for, `twice` and `thrice` (#2698): the reveal appends a
/// piece for each member in the compile that first calls it (D1187.3), so
/// no round grows either, and the save compiles the program a fresh
/// runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn each_member_of_one_use_that_names_a_missing_function_runs_in_one_compile() {
    let growing = Growing::new(
        "members",
        "// rawr\nuse parts::shapes::{thrice, twice};\n\
         fn main() { let _ = twice(1i64); let _ = thrice(2i64); }\n",
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!("{twice}pub fn thrice<T: Clone>(value: T) -> (T, T, T) {{ (value.clone(), value.clone(), value) }}\n"),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (grown_program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew");
    for declared in ["twice", "thrice"] {
        assert!(
            grown_program.contains(&format!(
                "rawr.function.app::__rawr_crate__parts__shapes::{declared}"
            )),
            "`{declared}` runs its piece's declaration: {grown_program}"
        );
    }
    let (fresh_program, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh_program, grown_program);
}

/// A runner whose build holds `more::inner::marked` at `i32` alone: a
/// carrier with one adapter row for that use.
#[cfg(not(target_arch = "wasm32"))]
fn holding_marked_at_i32() -> rawr_import_model::runner::manifest::Carrier {
    holding_at_i32(
        "more::inner::marked",
        &rawr_identity::Selector::Function {
            item: rawr_identity::Definition::authenticated(MARKED),
        },
    )
}

/// A runner whose build holds the crate generic at `path`, selected by
/// `selector`, at `i32` alone: a carrier with one adapter row for that
/// use.
#[cfg(not(target_arch = "wasm32"))]
fn holding_at_i32(
    path: &str,
    selector: &rawr_identity::Selector,
) -> rawr_import_model::runner::manifest::Carrier {
    use rawr_import_model::runner::manifest;
    use rawr_import_vocabulary::classify::representability::convert::{Builtin, Type};
    let types = [Type::Builtin(Builtin::I32)];
    let held = manifest::coverage::Use {
        path,
        definition: None,
        selector,
        endpoint: None,
        types: &types,
        constants: &[],
        slots: &[],
        impls: &[],
    };
    manifest::Carrier::transform(&manifest::carrier_fixture_covering(
        &[([1; 32], [0; 32], 0)],
        &[(0, held)],
    ))
    .expect("the fixture carrier reads")
}

/// A crate template held natively at one instance and not another
/// (D1186.2, #2698): `marked<T>`, whose signature names `T` inside the
/// crate type `Mark<T>`, is compiled per instance (D629), and the build
/// holds it at `i32` alone. The program's path to it resolves to the
/// crate's function whatever runs it, so once a round runs `marked` from
/// source for `3u8`, `marked(2i32, None)` still lowers to the native call,
/// and only the `u8` call lowers to the declaration's instance. The rounds
/// end at the program a fresh runner compiles, and a save of the same
/// program reads no body again: `main`'s reading with its call run from
/// source is kept by that call.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_held_instance_stays_native_once_its_template_runs_from_source() {
    let growing = Growing::new(
        "held",
        "// rawr\nfn main() {\n    let _ = more::inner::marked(2i32, None);\n    \
         let _ = more::inner::marked(3u8, None);\n}\n",
    );
    std::fs::write(
        growing.root.join("more/src/inner.rs"),
        "pub fn once<T>(value: T) -> T { value }\n\
         pub struct Mark<T>(pub T);\n\
         pub fn marked<T>(value: T, _mark: Option<Mark<T>>) -> T { value }\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_marking(),
            account::Native::transform(holding_marked_at_i32()),
        )
    };
    let runner = owner();
    let mut cache = Cache::new();
    let (grown_program, records) = grown(&runner, &mut cache, &growing);
    assert_eq!(
        records, "",
        "each runs from source in the first compile (D1187.3)"
    );
    let read = cache.revealed();
    let (saved, _) = grown(&runner, &mut cache, &growing);
    assert_eq!(cache.revealed(), read, "the save reads no body again");
    assert_eq!(saved, grown_program);
    assert!(
        grown_program.contains("rawr.intrinsic.more::inner::marked."),
        "`marked(2i32, None)` calls the native item: {grown_program}"
    );
    // The `u8` instance's declaration and its one call: the `i32` call
    // has no instance.
    assert_eq!(
        grown_program
            .matches("rawr.function.app::__rawr_crate__more__inner::marked#")
            .count(),
        2,
        "`marked(3u8, None)` calls the declaration's instance: {grown_program}"
    );
    let (fresh_program, fresh_records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh_records, records, "a fresh compile grows nothing more");
    assert_eq!(fresh_program, grown_program);
}

/// A from-source body's bare call of its module's own generic, which the
/// build holds at the call's types, stays native once a round runs the
/// generic from source for another instance (D1186.2, D1156.1, #2698):
/// the generic `relay`, which the build holds no native code for, calls
/// `marked` by its bare name at `i32`, which the build holds, while the
/// program's `marked(3u8, None)` runs `marked` from source. The bare call
/// is the crate function's, so the verdict keeps it native, and only the
/// `u8` call lowers to the declaration's instance. The rounds end at the
/// program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_bare_call_of_a_modules_own_held_generic_stays_native() {
    let growing = Growing::new(
        "bare",
        "// rawr\nuse more::inner::relay;\nfn main() {\n    let _ = relay(1i64);\n    \
         let _ = more::inner::marked(3u8, None);\n}\n",
    );
    std::fs::write(
        growing.root.join("more/src/inner.rs"),
        "pub fn once<T>(value: T) -> T { value }\n\
         pub struct Mark<T>(pub T);\n\
         pub fn marked<T>(value: T, _mark: Option<Mark<T>>) -> T { value }\n\
         pub fn relay<T>(value: T) -> T { let _ = marked(2i32, None); value }\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_marking(),
            account::Native::transform(holding_marked_at_i32()),
        )
    };
    let (grown_program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(
        records, "",
        "each runs from source in the first compile (D1187.3)"
    );
    assert!(
        grown_program.contains("rawr.intrinsic.more::inner::marked."),
        "`relay`'s `marked(2i32, None)` calls the native item: {grown_program}"
    );
    // The `u8` instance's declaration and its one call: the `i32` call
    // has no instance.
    assert_eq!(
        grown_program
            .matches("rawr.function.app::__rawr_crate__more__inner::marked#")
            .count(),
        2,
        "`marked(3u8, None)` calls the declaration's instance: {grown_program}"
    );
    let (fresh_program, fresh_records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh_records, records, "a fresh compile grows nothing more");
    assert_eq!(fresh_program, grown_program);
}

/// A generic inherent method of a resident type held natively at one
/// instance and not another (D1187.1, #2698): `Marker::marked<T>`, whose
/// signature names `T` inside the crate type `Mark<T>`, is compiled per
/// instance (D629), and the build holds it at `i32` alone. The verdict
/// runs the `3u8` call from source, so the reveal appends a piece that
/// declares the method as a function over `Marker` (D1187.3), and only
/// the `u8` call lowers to that function's instance: method lookup still
/// finds the native method, so `marker.marked(2i32, None)` stays the
/// native call. No round grows, and the save compiles the program a fresh
/// runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_held_method_instance_stays_native_once_its_method_runs_from_source() {
    let growing = Growing::new(
        "method",
        "// rawr\nfn main() {\n    let marker = more::inner::marker();\n    \
         let _ = marker.marked(2i32, None);\n    let _ = marker.marked(3u8, None);\n}\n",
    );
    std::fs::write(
        growing.root.join("more/src/inner.rs"),
        "pub fn once<T>(value: T) -> T { value }\n\
         pub struct Mark<T>(pub T);\n\
         pub struct Marker;\n\
         impl Marker {\n    \
         pub fn marked<T>(&self, value: T, _mark: Option<Mark<T>>) -> T { value }\n}\n\
         pub fn marker() -> Marker { Marker }\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_marking(),
            account::Native::transform(holding_at_i32(
                "more::inner::Marker::marked",
                &marker_marked(),
            )),
        )
    };
    let (grown_program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1187.3)");
    assert!(
        grown_program.contains("rawr.intrinsic.more::inner::Marker::marked."),
        "`marker.marked(2i32, None)` calls the native method: {grown_program}"
    );
    // The `u8` instance's declaration and its one call: the `i32` call
    // has no instance.
    assert_eq!(
        grown_program
            .matches("::__rawr_member__Marker__marked#")
            .count(),
        2,
        "`marker.marked(3u8, None)` calls the piece's function's instance: {grown_program}"
    );
    let (fresh_program, fresh_records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh_records, records, "a fresh compile grows nothing more");
    assert_eq!(fresh_program, grown_program);
}

/// A member two uses run from source at two instances (D1187.3, #2762):
/// `marker.marked(3u8, None)` and `marker.marked(4u16, None)` are two
/// needs of the round, each of `Marker::marked`, and the piece the first
/// joins declares its function, so the second writes no piece that would
/// declare it again. Each call lowers to its instance of the one function.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_member_two_uses_run_from_source_is_declared_once() {
    let growing = Growing::new(
        "twice",
        "// rawr\nfn main() {\n    let marker = more::inner::marker();\n    \
         let _ = marker.marked(3u8, None);\n    let _ = marker.marked(4u16, None);\n}\n",
    );
    std::fs::write(
        growing.root.join("more/src/inner.rs"),
        "pub fn once<T>(value: T) -> T { value }\n\
         pub struct Mark<T>(pub T);\n\
         pub struct Marker;\n\
         impl Marker {\n    \
         pub fn marked<T>(&self, value: T, _mark: Option<Mark<T>>) -> T { value }\n}\n\
         pub fn marker() -> Marker { Marker }\n",
    )
    .unwrap();
    let owner = Owner::new(
        Growing::engine_marking(),
        account::Native::transform(holding_at_i32(
            "more::inner::Marker::marked",
            &marker_marked(),
        )),
    );
    crate::crate_source::template::tests::pieces_written();
    let (program, records) = grown(&owner, &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1187.3)");
    let written = crate::crate_source::template::tests::pieces_written();
    assert_eq!(
        written
            .iter()
            .filter(|root| root.ends_with("::__rawr_member__Marker__marked"))
            .count(),
        1,
        "one piece declares the member: {written:?}"
    );
    // Each call's instance and its declaration.
    assert_eq!(
        program.matches("::__rawr_member__Marker__marked#").count(),
        4,
        "each call lowers to its instance of the one function: {program}"
    );
}

/// A generic associated function of a resident type held natively at one
/// instance and not another (D1187.1, #2698): `Marker::make<T>`, whose
/// signature names `T` inside `Mark<T>`, is held at `i32` alone. The
/// reveal appends a piece that declares it as a function for the `3u8`
/// call the verdict runs from source (D1187.3), and only that call lowers
/// to the function's instance, while `Marker::make(2i32, None)` stays the
/// native call. No round grows, and the save compiles the program a fresh
/// runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_held_associated_function_instance_stays_native_once_it_runs_from_source() {
    let growing = Growing::new(
        "associated",
        "// rawr\nuse more::inner::Marker;\nfn main() {\n    \
         let _ = Marker::make(2i32, None);\n    let _ = Marker::make(3u8, None);\n}\n",
    );
    std::fs::write(
        growing.root.join("more/src/inner.rs"),
        "pub fn once<T>(value: T) -> T { value }\n\
         pub struct Mark<T>(pub T);\n\
         pub struct Marker;\n\
         impl Marker {\n    \
         pub fn make<T>(value: T, _mark: Option<Mark<T>>) -> T { value }\n}\n\
         pub fn marker() -> Marker { Marker }\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_marking(),
            account::Native::transform(holding_at_i32("more::inner::Marker::make", &marker_make())),
        )
    };
    let (grown_program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1187.3)");
    assert!(
        grown_program.contains("rawr.intrinsic.more::inner::Marker::make."),
        "`Marker::make(2i32, None)` calls the native function: {grown_program}"
    );
    assert_eq!(
        grown_program
            .matches("::__rawr_member__Marker__make#")
            .count(),
        2,
        "`Marker::make(3u8, None)` calls the piece's function's instance: {grown_program}"
    );
    let (fresh_program, fresh_records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh_records, records, "a fresh compile grows nothing more");
    assert_eq!(fresh_program, grown_program);
}

/// A save's first call of a crate function whose result is a generic type
/// of another of its crate's modules that no facade holds, as iced's
/// `container(..)` gives a `Container` (D1187.5, #2698): `shapes::make`
/// returns `boxes::Boxed<T>` and makes it by `Boxed::new`. The compile's
/// load finds `Boxed` first used from `make`'s signature and opens it, so
/// `make`'s piece resolves `Boxed::new` to the program's type: the save
/// completes in its first compile, keeps no record, and compiles the
/// program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_first_used_type_of_another_module_a_call_returns_opens_in_one_compile() {
    let growing = Growing::new(
        "boxed",
        "// rawr\nuse parts::shapes::make;\nfn main() { let _ = make(1i64).get(); }\n",
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!(
            "{twice}use crate::boxes::Boxed;\n\
             pub fn make<T>(value: T) -> Boxed<T> {{ Boxed::new(value) }}\n"
        ),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1187.5)");
    assert!(
        program.contains("__rawr_crate__parts__boxes"),
        "`Boxed` is the program's: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A save's first call of a crate function whose result is a resident
/// generic type whose members the running build's carrier holds at no
/// instance, as iced's `container(..)` gives a `Container` the base never
/// made (D1187.5, D1156.2, #2698): the build holds `boxes::Boxed<T>` for a
/// stand-in's crossing, and no native code of `Boxed::new` or `Boxed::get`
/// at any instance, so no value of it can be native. The compile's load
/// finds it first used from `make`'s signature against the carrier and
/// opens its module, as the round that opens it would: the save completes
/// in its first compile, keeps no record, and compiles the program a fresh
/// runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_resident_type_whose_members_no_instance_holds_opens_in_one_compile() {
    let growing = Growing::new(
        "resident-boxed",
        "// rawr\nuse parts::shapes::make;\nfn main() { let _ = make(1i64).get(); }\n",
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!(
            "{twice}use crate::boxes::Boxed;\n\
             pub fn make<T>(value: T) -> Boxed<T> {{ Boxed::new(value) }}\n"
        ),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_boxing(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1187.5)");
    assert!(
        program.contains("__rawr_crate__parts__boxes"),
        "`Boxed` runs from source: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A save's first call of a crate function whose body builds a type of its
/// own module that no facade holds, as `twice` builds `Pair` (D1187.5,
/// #2698): the compile's load finds `Pair` from `twice`'s body, which the
/// compile runs from source, and opens it, so `twice`'s piece builds the
/// program's `Pair`. The save completes in its first compile, keeps no
/// record, and compiles the program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_type_a_first_used_body_builds_opens_in_one_compile() {
    let growing = Growing::with_twice(
        "paired",
        "// rawr\nuse parts::shapes::twice;\nfn main() { let _ = twice(1i64); }\n",
        PAIRED,
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(&shapes, format!("{twice}{PAIR}")).unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1187.5)");
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A save's first use of crate generics the running build holds no native
/// code for, which no round declared (D1187.3, #2698): `more::inner::once`
/// at `i64`, which the build's facade declares and its carrier holds at no
/// instance, and `parts::shapes::twice`, which no facade holds. The reveal
/// appends a piece of each one's crate module that declares it, so the
/// save completes in its first compile: it keeps no record, and its
/// program is the one a fresh runner compiles. `broken`, beside `once` in
/// its module, can't resolve, and no piece holds it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_first_use_of_an_unheld_crate_generic_completes_in_one_compile() {
    let growing = Growing::new(
        "piece",
        "// rawr\nuse parts::shapes::twice;\n\
         fn main() { let _ = twice(1i64); let _ = more::inner::once(2i64); }\n",
    );
    std::fs::write(
        growing.root.join("more/src/inner.rs"),
        "pub fn once<T>(value: T) -> T { value }\n\
         pub fn broken<T>(value: T) -> T { nowhere::to_be_found(value) }\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "the first compile grew nothing");
    for declared in [
        "rawr.function.app::__rawr_crate__parts__shapes::twice",
        "rawr.function.app::__rawr_crate__more__inner::once",
    ] {
        assert!(
            program.matches(declared).count() >= 2,
            "the call runs its piece's declaration: {program}"
        );
    }
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
    // The models a round extends with its pieces, by key, are those a build
    // of the program it appended to reads.
    let (rebuilt, _) =
        rawr_lower::fixtures::rebuilt(|| grown(&owner(), &mut Cache::new(), &growing));
    assert_eq!(rebuilt, program);
}

/// The fixture's `inner` module for a reveal's purposes (#2698): the
/// program builds `Shown<u8>`, which the build doesn't hold, so the load
/// opens the module (D1187.5). `Shown<T = i64>`'s inherent impl writes `T` where
/// `Shown` declares its default, so the native build's plan reads `shown`
/// at `i64` ahead of any call, for `marked`, which the build holds.
#[cfg(not(target_arch = "wasm32"))]
fn reading_ahead(name: &str) -> (Growing, impl Fn() -> Owner) {
    let growing = Growing::new(
        name,
        "// rawr\nuse more::inner::Shown;\nfn main() { let _ = Shown(2u8); }\n",
    );
    std::fs::write(
        growing.root.join("more/src/inner.rs"),
        "pub fn once<T>(value: T) -> T { value }\n\
         pub struct Mark<T>(pub T);\n\
         pub fn marked<T>(value: T, _mark: Option<Mark<T>>) -> T { value }\n\
         pub struct Shown<T = i64>(pub T);\n\
         impl<T: Clone> Shown<T> {\n    \
         pub fn shown(&self) -> T { marked(self.0.clone(), None) }\n}\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_marking(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    (growing, owner)
}

/// A save's reveal reads nothing ahead for the native build's plan, and
/// the executable it lowers is the one a reveal that reads ahead lowers,
/// as before it skipped that walk (#2698): the walk's uses are the plan's
/// alone, and the save collects its own.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_save_s_executable_is_the_one_a_reveal_that_reads_ahead_lowers() {
    let (growing, owner) = reading_ahead("ahead-save");
    let (saved, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "the load opens inner, no round (D1187.5)");
    let (ahead, _) =
        rawr_lower::fixtures::reading_ahead(|| grown(&owner(), &mut Cache::new(), &growing));
    assert_eq!(saved, ahead);
}

/// The native build's planner reads what it read before a save's reveal
/// skipped the walk ahead (#2698): the use `shown` makes of `marked` at
/// `i64`, which it prepares. The save's reveal reads none of them, and lowers the
/// executable the plan's reveal does, and a planner lent the lowerings a
/// save kept first reads what a fresh one does.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_native_planner_reads_ahead_what_a_save_s_reveal_skips() {
    let (growing, owner) = reading_ahead("ahead-plan");
    let (_, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "the load opens inner, no round (D1187.5)");
    let engine = Growing::engine_marking();
    let snapshot = growing.snapshot();
    let program = || {
        let mut allocation = rawr_runtime::host::TestImportAllocation::default();
        let graph = crate::Graph::load_snapshot(
            &engine,
            &snapshot,
            &mut rawr_resolve::project::cargo::Answers::new(),
        )
        .unwrap();
        let native = graph.native_capture(&mut allocation).unwrap();
        crate::resolution::resolve_captured(graph, engine.host_registry(), native).unwrap()
    };
    let purposes = rawr_lower::fixtures::purposes(&engine, program);
    assert!(
        purposes
            .prepared
            .iter()
            .any(|path| path.ends_with("marked")),
        "the plan reads `shown` ahead: {:?}",
        purposes.prepared
    );
    assert!(
        !purposes.ahead.iter().any(|path| path.ends_with("marked")),
        "the save reads nothing ahead: {:?}",
        purposes.ahead
    );
    assert_eq!(purposes.executables[0], purposes.executables[1]);
    assert_eq!(purposes.planned[0], purposes.planned[1]);
}

/// A save's first call of a crate function whose piece writes paths from
/// its crate's root and its parent into a module the compile doesn't open
/// (D1186.2, #2698): `twice`, in `shapes`, calls `crate::boxes::again` and
/// `super::boxes::again`, which no facade holds. The piece resolves both in
/// its crate's scope, and `again` joins as a piece of `boxes`, so the save
/// completes in its first compile, keeps no record, and compiles the
/// program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_piece_s_crate_paths_resolve_with_no_module_open() {
    let growing = Growing::with_twice(
        "crate-paths",
        "// rawr\nuse parts::shapes::twice;\nfn main() { let _ = twice(1i64); }\n",
        "(crate::boxes::again(value.clone()), super::boxes::again(value))",
    );
    let boxes = growing.root.join("parts/src/boxes.rs");
    std::fs::write(
        &boxes,
        format!("{BOXED}pub fn again<T>(value: T) -> T {{ value }}\n"),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1186.2)");
    assert!(
        program.contains("__rawr_crate__parts__boxes::again"),
        "`again` runs its piece's declaration: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A crate path through a module a program module stands for names what
/// that program module binds itself, and any other item of the module is
/// the crate's own, whether or not a load opened the module (D1186.2,
/// #2698): the compile opens `shapes` for `Pair`, which `twice`'s body
/// builds, and appends `again`'s piece of `boxes`. The piece's
/// `crate::shapes::Pair` is the declaration the opened module holds, and
/// its `crate::shapes::stay`, which the opened module doesn't declare and
/// the build holds, is the native function. The save completes in its
/// first compile and compiles the program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_piece_s_crate_path_binds_an_opened_module_s_declaration_and_its_other_items_native() {
    let growing = Growing::with_twice(
        "opened-identity",
        "// rawr\nuse parts::boxes::again;\nuse parts::shapes::twice;\n\
         fn main() { let _ = twice(1i64); let _ = again(2i64); }\n",
        PAIRED,
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!("{twice}{PAIR}pub fn stay<T>(value: T) -> T {{ value }}\n"),
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/boxes.rs"),
        format!(
            "{BOXED}pub fn again<T: Clone>(value: T) -> T {{\n    \
             let pair = crate::shapes::Pair {{ first: value.clone(), second: value }};\n    \
             let _ = crate::shapes::stay(3i64);\n    \
             pair.second\n}}\n"
        ),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_holding(&[], &["shapes::stay"]),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1186.2)");
    assert!(
        program.contains("__rawr_crate__parts__boxes::again"),
        "`again` runs its piece's declaration: {program}"
    );
    assert!(
        program.contains("__rawr_crate__parts__shapes::Pair"),
        "the piece builds the opened module's `Pair`: {program}"
    );
    assert!(
        program.contains("rawr.intrinsic.parts::shapes::stay")
            && !program.contains("__rawr_crate__parts__shapes::stay"),
        "the piece calls the native `stay`: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A save's first call of a crate function whose body calls a function of
/// another module that builds a type of its own module no facade holds
/// (D1186.3, #2698): `twice` calls `crate::boxes::wrap`, which builds
/// `Boxed`. Only `wrap`'s module reaches `Boxed`, and the compile opens it
/// with `wrap`'s piece, so the save completes in its first compile, keeps
/// no record, and compiles the program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_type_only_another_module_s_body_builds_opens_in_one_compile() {
    let growing = Growing::with_twice(
        "wrapped",
        "// rawr\nuse parts::shapes::twice;\nfn main() { let _ = twice(1i64); }\n",
        "(crate::boxes::wrap(value.clone()).get(), value)",
    );
    let boxes = growing.root.join("parts/src/boxes.rs");
    std::fs::write(
        &boxes,
        format!("{BOXED}pub fn wrap<T>(value: T) -> Boxed<T> {{ Boxed {{ value }} }}\n"),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1186.3)");
    assert!(
        program.contains("__rawr_crate__parts__boxes"),
        "`Boxed` is the program's: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// [`Growing::engine`] with a facade of `deep`, a crate the program reaches
/// only through `parts`, at the program's hidden dependency on it
/// (`__rawr_source_deep`), holding the resident generic type
/// `cells::Cell<T>` and its member `Cell::new` by its identity, as a
/// runner's build holds a transitive crate's type.
#[cfg(not(target_arch = "wasm32"))]
fn engine_deep() -> rawr_runtime::Engine {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut engine = Growing::engine();
    let mut deep =
        facade::Builder::new("__rawr_source_deep", facade::Abi::new(1).unwrap()).unwrap();
    deep.module("cells").unwrap();
    struct Cell;
    deep.type_::<Cell>("cells::Cell", &["T"], &[]).unwrap();
    let mut new = signature::Builder::new();
    new.type_parameter("T", &[]).unwrap();
    new.parameter(type_ref::Type::parameter("T").unwrap());
    new.output(
        type_ref::Type::applied("cells::Cell", [type_ref::Type::parameter("T").unwrap()]).unwrap(),
    );
    deep.item(
        item::Definition::associated_function("cells::Cell::new", new.finish())
            .unwrap()
            .imported(cell_new()),
    )
    .unwrap();
    engine.register_host_facade(deep.finish().unwrap()).unwrap();
    engine
}

/// The selector of the fixture's `deep::cells::Cell::new`.
#[cfg(not(target_arch = "wasm32"))]
fn cell_new() -> rawr_identity::Selector {
    rawr_identity::Selector::AssociatedFunction {
        item: rawr_identity::Definition::authenticated([0x43; 32]),
    }
}

/// A save's first call of a crate function whose result is a resident
/// type of a crate the program reaches only through another, which the
/// running build holds at the program's instance (D1156.1, D1187.5,
/// #2698): `parts::shapes::make` returns `deep::cells::Cell<T>`, the build
/// binds `deep` at the program's hidden dependency on it, and its carrier
/// holds `Cell::new` at `i32`. The type is found by its canonical path in
/// `deep`, which the build holds at `__rawr_source_deep::cells::Cell`, so
/// it is resident and held, and no load opens its module: the call stays
/// native, and the save compiles as a fresh runner does. A carrier that
/// holds `Cell::new` at no instance opens it, as no value of it can be
/// native.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_held_transitive_resident_type_stays_native() {
    let growing = Growing::new(
        "deep",
        "// rawr\nuse parts::shapes::make;\nfn main() { let _ = make(1i32); }\n",
    );
    for (path, text) in [
        (
            "parts/Cargo.toml",
            "[package]\nname = \"parts\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nmore = { path = \"../more\" }\ndeep = { path = \"../deep\" }\n",
        ),
        (
            "deep/Cargo.toml",
            "[package]\nname = \"deep\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("deep/src/lib.rs", "pub mod cells;\n"),
        (
            "deep/src/cells.rs",
            "pub struct Cell<T> { value: T }\n\
             impl<T> Cell<T> {\n    pub fn new(value: T) -> Self { Self { value } }\n}\n",
        ),
    ] {
        let file = growing.root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!(
            "{twice}pub fn make<T>(value: T) -> deep::cells::Cell<T> {{ \
             deep::cells::Cell::new(value) }}\n"
        ),
    )
    .unwrap();
    let engine = engine_deep();
    let carrier = holding_at_i32("__rawr_source_deep::cells::Cell::new", &cell_new());
    let graph = crate::Graph::load_snapshot(
        &engine,
        &growing.snapshot(),
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let crates = crate::crate_source::interpreted::Program::of(&graph).unwrap();
    let called = [vec![
        "parts".to_owned(),
        "shapes".to_owned(),
        "make".to_owned(),
    ]];
    let first = |carrier| {
        crate::crate_source::interpreted::first_used_types_sourced(
            &crates,
            &called,
            engine.host_registry(),
            Some(carrier),
            || None,
        )
        .0
    };
    let held = first(&carrier);
    assert!(held.is_empty(), "`Cell` stays the build's: {held:?}");
    // A runner whose carrier holds `Cell::new` at no instance opens it.
    let unheld = first(&account::fixtures::carrier());
    assert!(
        unheld.iter().any(|(seed, _)| seed.ends_with("|cells|Cell")),
        "no value of `Cell` can be native: {unheld:?}"
    );
    let owner = || {
        Owner::new(
            engine_deep(),
            account::Native::transform(holding_at_i32(
                "__rawr_source_deep::cells::Cell::new",
                &cell_new(),
            )),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew");
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A resident type a runner's compile runs from source, as no member of it
/// is held at any instance, is recorded by its native type's identity with
/// the program's path to the from-source type (D1143.1, D1152.5): a program
/// path that names the native type by any path, as M1's
/// `combo_box::State<String>` through `use iced::widget::combo_box;`,
/// names the from-source one.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_resident_type_run_from_source_is_recorded_by_its_native_identity() {
    let growing = Growing::new(
        "sourced-identity",
        "// rawr\nuse parts::shapes::make;\nfn main() { let _ = make(1i32); }\n",
    );
    for (path, text) in [
        ("parts/src/lib.rs", "pub mod boxes;\npub mod shapes;\n"),
        (
            "parts/src/boxes.rs",
            "pub struct Boxed<T> { pub(crate) value: T }\n\
             impl<T> Boxed<T> {\n    pub fn new(value: T) -> Self { Self { value } }\n}\n",
        ),
    ] {
        std::fs::write(growing.root.join(path), text).unwrap();
    }
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!(
            "{twice}use crate::boxes::Boxed;\n\
             pub fn make<T>(value: T) -> Boxed<T> {{ Boxed::new(value) }}\n"
        ),
    )
    .unwrap();
    let engine = Growing::engine_boxing();
    let graph = crate::Graph::load_snapshot(
        &engine,
        &growing.snapshot(),
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let crates = crate::crate_source::interpreted::Program::of(&graph).unwrap();
    let called = [vec![
        "parts".to_owned(),
        "shapes".to_owned(),
        "make".to_owned(),
    ]];
    let none = account::fixtures::carrier();
    let (seeds, sourced) = crate::crate_source::interpreted::first_used_types_sourced(
        &crates,
        &called,
        engine.host_registry(),
        Some(&none),
        || None,
    );
    assert!(
        seeds.iter().any(|(seed, _)| seed.ends_with("|boxes|Boxed")),
        "no value of `Boxed` can be native: {seeds:?}"
    );
    let native = engine
        .host_registry()
        .type_("parts::boxes::Boxed")
        .expect("the build holds `Boxed`")
        .identity()
        .clone();
    assert!(
        sourced
            .iter()
            .any(|(identity, at)| *identity == native && &**at == "parts::boxes::Boxed"),
        "{sourced:?}"
    );
}

/// A resident generic type whose inherent impls are in two of its crate's
/// files (D1187.5, #2698): `boxes.rs` defines `Boxed<T>` and its `new`,
/// and `access.rs` gives it `get`. A carrier that holds `get` at an
/// instance holds a value of `Boxed`, so `make`'s first use keeps it the
/// build's; one that holds neither opens it, as no value of it can be
/// native.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_resident_type_held_through_another_file_s_impl_stays_native() {
    let growing = Growing::new(
        "split-members",
        "// rawr\nuse parts::shapes::make;\nfn main() { let _ = make(1i32); }\n",
    );
    for (path, text) in [
        (
            "parts/src/lib.rs",
            "pub mod access;\npub mod boxes;\npub mod shapes;\n",
        ),
        (
            "parts/src/boxes.rs",
            "pub struct Boxed<T> { pub(crate) value: T }\n\
             impl<T> Boxed<T> {\n    pub fn new(value: T) -> Self { Self { value } }\n}\n",
        ),
        (
            "parts/src/access.rs",
            "impl<T> crate::boxes::Boxed<T> {\n    pub fn get(self) -> T { self.value }\n}\n",
        ),
    ] {
        std::fs::write(growing.root.join(path), text).unwrap();
    }
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!(
            "{twice}use crate::boxes::Boxed;\n\
             pub fn make<T>(value: T) -> Boxed<T> {{ Boxed::new(value) }}\n"
        ),
    )
    .unwrap();
    let engine = Growing::engine_boxing();
    let graph = crate::Graph::load_snapshot(
        &engine,
        &growing.snapshot(),
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let crates = crate::crate_source::interpreted::Program::of(&graph).unwrap();
    let called = [vec![
        "parts".to_owned(),
        "shapes".to_owned(),
        "make".to_owned(),
    ]];
    let first = |carrier| {
        crate::crate_source::interpreted::first_used_types_sourced(
            &crates,
            &called,
            engine.host_registry(),
            Some(carrier),
            || None,
        )
        .0
    };
    let get = rawr_identity::Selector::Method {
        item: rawr_identity::Definition::authenticated([0x67; 32]),
        receiver: rawr_identity::ownership::Receiver::Owned,
    };
    let holding = holding_at_i32("parts::boxes::Boxed::get", &get);
    let held = first(&holding);
    assert!(held.is_empty(), "`get` holds `Boxed`'s values: {held:?}");
    let none = account::fixtures::carrier();
    let unheld = first(&none);
    assert!(
        unheld
            .iter()
            .any(|(seed, _)| seed.ends_with("|boxes|Boxed")),
        "no value of `Boxed` can be native: {unheld:?}"
    );
}

/// A Growing workspace whose `parts` depends on `deep`, a crate the
/// program reaches only through `parts`, or names by a dependency of its
/// own `renamed` when `renamed` is set. `deep::cells` defines the resident
/// `Tree` with the generic inherent `adopt` and `of`, which the build holds
/// no native code for, and `parts::shapes::relay`, which no facade holds,
/// calls both, as a from-source `Container::diff` calls iced_core's
/// `Tree::diff_children`.
#[cfg(not(target_arch = "wasm32"))]
fn transitive_tree(name: &str, renamed: bool) -> Growing {
    let growing = Growing::new(
        name,
        "// rawr\nuse parts::shapes::relay;\nfn main() { let _ = relay(3u8); }\n",
    );
    let app = if renamed {
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
         [dependencies]\nparts = { path = \"parts\" }\nmore = { path = \"more\" }\n\
         renamed = { package = \"deep\", path = \"deep\" }\n\n[workspace]\n"
    } else {
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
         [dependencies]\nparts = { path = \"parts\" }\nmore = { path = \"more\" }\n\n\
         [workspace]\n"
    };
    for (path, text) in [
        ("Cargo.toml", app),
        (
            "parts/Cargo.toml",
            "[package]\nname = \"parts\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
             [dependencies]\nmore = { path = \"../more\" }\ndeep = { path = \"../deep\" }\n",
        ),
        (
            "parts/src/shapes.rs",
            "use deep::cells::Tree;\n\
             pub fn twice<T: Clone>(value: T) -> (T, T) { (value.clone(), value) }\n\
             pub fn relay<T>(value: T) -> T {\n    let mut tree = deep::cells::tree();\n    \
             let value = Tree::of(value);\n    tree.adopt(value)\n}\n",
        ),
        (
            "deep/Cargo.toml",
            "[package]\nname = \"deep\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        ),
        ("deep/src/lib.rs", "pub mod cells;\n"),
        (
            "deep/src/cells.rs",
            "pub struct Tree;\n\
             impl Tree {\n    pub fn adopt<T>(&mut self, value: T) -> T { value }\n    \
             pub fn of<T>(value: T) -> T { value }\n}\n\
             pub fn tree() -> Tree { Tree }\n",
        ),
    ] {
        let file = growing.root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    growing
}

/// [`Growing::engine`] with a facade of `deep` named `facade`, the name the
/// build links it by, holding the resident `cells::Tree`, which declares
/// `adopt` and `of` inherently with no native code for either, and its
/// maker `cells::tree`.
#[cfg(not(target_arch = "wasm32"))]
fn engine_tree(facade: &str) -> rawr_runtime::Engine {
    use rawr_runtime::host::{facade, item, signature, type_ref};
    let mut engine = Growing::engine();
    let mut deep = facade::Builder::new(facade, facade::Abi::new(1).unwrap()).unwrap();
    deep.module("cells").unwrap();
    struct Tree;
    deep.type_::<Tree>("cells::Tree", &[], &[]).unwrap();
    deep.inherent("cells::Tree", &["adopt", "of"]);
    let mut make = signature::Builder::new();
    make.output(type_ref::Type::registered("cells::Tree").unwrap());
    deep.item(item::Definition::function("cells::tree", make.finish()).unwrap())
        .unwrap();
    engine.register_host_facade(deep.finish().unwrap()).unwrap();
    engine
}

/// A from-source body's calls of generic inherent members of a resident
/// type of a crate the program reaches only through another, which the
/// build holds no native code for (D1186.2, D1187.3, #2698): `relay`'s
/// `tree.adopt(value)` and `Tree::of(value)`. Each is kept for the reveal
/// by the type the build binds and the member, so the reveal appends a
/// piece of `deep::cells`'s program module, named as a load that opens it
/// names it, under the program's hidden dependency on `deep`, and each
/// call lowers to the function over `Tree` the piece declares. No round
/// grows, and the save compiles the program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_transitive_resident_type_s_unheld_members_join_as_pieces_in_one_compile() {
    for (name, renamed, facade, module) in [
        (
            "tree-hidden",
            false,
            "__rawr_source_deep",
            "__rawr_crate____rawr_source_deep__cells",
        ),
        (
            "tree-renamed",
            true,
            "renamed",
            "__rawr_crate__renamed__cells",
        ),
    ] {
        let growing = transitive_tree(name, renamed);
        let owner = || {
            Owner::new(
                engine_tree(facade),
                account::Native::transform(account::fixtures::carrier()),
            )
        };
        let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
        assert_eq!(records, "", "{name}: no round grew (D1187.3)");
        for member in ["__rawr_member__Tree__adopt", "__rawr_member__Tree__of"] {
            assert!(
                program.contains(&format!("{module}::{member}")),
                "{name}: `{member}` joins `{module}`: {program}"
            );
        }
        let (fresh, fresh_records) = grown(&owner(), &mut Cache::new(), &growing);
        assert_eq!(
            fresh_records, records,
            "{name}: a fresh compile grows nothing"
        );
        assert_eq!(fresh, program, "{name}");
    }
}

/// A from-source body's call of a resident type's generic inherent member
/// with a turbofish, lending its one element through `slice::from_mut`,
/// as a from-source `Framer::diff` calls iced_core's
/// `tree.diff_children::<Message, Theme, Renderer>(std::slice::from_mut(..))`
/// (#2698): the turbofish names the member's own parameters, so the call
/// is kept for the reveal as one without it is, the member joins as a
/// piece, and its argument lends the place to the function over `Tree`.
/// No round grows, and the save compiles the program a fresh runner
/// compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_resident_type_s_unheld_member_called_with_a_turbofish_joins_as_a_piece() {
    let growing = transitive_tree("tree-turbofish", false);
    std::fs::write(
        growing.root.join("deep/src/cells.rs"),
        "pub struct Tree;\n\
         impl Tree {\n    pub fn adopt<T>(&mut self, values: &mut [T]) -> usize { values.len() }\n    \
         pub fn of<T>(value: T) -> T { value }\n}\n\
         pub fn tree() -> Tree { Tree }\n",
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "pub fn twice<T: Clone>(value: T) -> (T, T) { (value.clone(), value) }\n\
         pub fn relay<T>(value: T) -> T {\n    let mut tree = deep::cells::tree();\n    \
         let mut value = value;\n    \
         let _ = tree.adopt::<T>(std::slice::from_mut(&mut value));\n    value\n}\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            engine_tree("__rawr_source_deep"),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (#2698)");
    assert!(
        program.contains("__rawr_crate____rawr_source_deep__cells::__rawr_member__Tree__adopt"),
        "`adopt` joins as a piece: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A from-source body's call of a resident type's unheld `&mut self`
/// member on a field of a resident struct it holds through `&mut`, as a
/// from-source `Button::update` calls `tree.state.downcast_mut::<State>()`
/// of iced_core's `Tree` (#2747): the field is lent mutably where it is,
/// and the function over `Tree` the piece declares takes it there, as
/// rustc's autoref of the place does. The save compiles, where it failed
/// with E0308 before.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_mut_member_run_from_source_on_a_lent_crate_field_compiles() {
    use rawr_runtime::host::{facade, item, signature, structural, type_ref};
    let growing = transitive_tree("tree-field", false);
    std::fs::write(
        growing.root.join("deep/src/cells.rs"),
        "pub struct Tree;\n\
         impl Tree {\n    pub fn adopt<T>(&mut self, value: T) -> T { value }\n}\n\
         pub struct Holder { pub tree: Tree }\n\
         pub fn holder() -> Holder { Holder { tree: Tree } }\n",
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "use deep::cells::Holder;\n\
         pub fn lend<T>(holder: &mut Holder, value: T) -> T {\n    \
         holder.tree.adopt::<T>(value)\n}\n\
         pub fn relay<T>(value: T) -> T {\n    \
         let mut holder = deep::cells::holder();\n    lend(&mut holder, value)\n}\n",
    )
    .unwrap();
    let field: rawr_identity::Selector =
        serde_json::from_str(r#"{"StructField":{"index":0,"name":"tree"}}"#).unwrap();
    let engine = || {
        let mut engine = Growing::engine();
        let mut deep =
            facade::Builder::new("__rawr_source_deep", facade::Abi::new(1).unwrap()).unwrap();
        deep.module("cells").unwrap();
        let record = |fields| {
            rawr_runtime::Shared::new(rawr_runtime::host::type_def::Shape::Struct {
                form: rawr_runtime::host::type_def::Form::Record,
                constructor: None,
                fields,
                constructible: false,
                unsupported: None,
                layout: None,
                places: Default::default(),
            })
        };
        let tree = rawr_runtime::host::type_def::import::Identity::new([0x47; 32]);
        let holder = rawr_runtime::host::type_def::import::Identity::new([0x48; 32]);
        for (path, identity, fields) in [
            ("cells::Tree", tree, Box::default()),
            (
                "cells::Holder",
                holder,
                Box::from([rawr_runtime::host::type_def::Field::new(
                    "tree".into(),
                    type_ref::Type::imported(tree, []),
                    field.clone(),
                )]),
            ),
        ] {
            deep.imported_type(
                path,
                identity,
                &[],
                Box::default(),
                Box::default(),
                record(fields),
                &mut rawr_runtime::host::TestImportAllocation::default(),
            )
            .unwrap();
        }
        deep.inherent("cells::Tree", &["adopt"]);
        let mut make = signature::Builder::new();
        make.output(type_ref::Type::imported(holder, []));
        deep.item(item::Definition::function("cells::holder", make.finish()).unwrap())
            .unwrap();
        engine.register_host_facade(deep.finish().unwrap()).unwrap();
        let lend = structural::Definition::new(
            engine
                .host_registry()
                .type_owner("__rawr_source_deep::cells::Holder")
                .unwrap()
                .clone(),
            "__rawr_source_deep::cells::Holder".into(),
            field.fingerprint(),
            [0x49; 32],
            [0x4a; 32],
            1,
            [0x4b; 32],
            structural::Kind::LendMut,
        );
        engine
            .host_registry_mut()
            .admit_structural(
                lend,
                &mut rawr_runtime::host::TestImportAllocation::default(),
            )
            .unwrap();
        engine
    };
    // The build holds `Holder`'s field lender, as a runner whose crate
    // code names the field does, found by `Holder`'s definition (#2810).
    let lent = rawr_import_model::runner::manifest::coverage::Use {
        path: "__rawr_source_deep::cells::Holder",
        definition: Some(&[0x48; 32]),
        selector: &field,
        endpoint: None,
        types: &[],
        constants: &[],
        slots: &[],
        impls: &[],
    };
    let carrier = rawr_import_model::runner::manifest::Carrier::transform(
        &rawr_import_model::runner::manifest::carrier_fixture_covering(
            &[([0x49; 32], [0x4a; 32], 1)],
            &[(0, lent)],
        ),
    )
    .expect("the fixture carrier reads");
    let owner = Owner::new(engine(), account::Native::transform(carrier));
    let (program, records) = grown(&owner, &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew");
    assert!(
        program.contains("__rawr_crate____rawr_source_deep__cells::__rawr_member__Tree__adopt"),
        "`adopt` joins as a piece: {program}"
    );
}

#[cfg(not(target_arch = "wasm32"))]
mod templates;

/// `Boxed<T>`'s impl of the std trait `Clone`, which a value crossing at
/// a stand-in carries with it.
#[cfg(not(target_arch = "wasm32"))]
const SHOWN: &str = "impl<T: Clone> Clone for Boxed<T> {\n    \
    fn clone(&self) -> Self { Self { value: self.value.clone() } }\n}\n";

/// A build that holds each use `held`'s program makes, and `shown` at
/// `Show`'s stand-in, as a runner's floor holds a boxing generic at its
/// trait's stand-in beside the instances it made (D1156.3).
#[cfg(not(target_arch = "wasm32"))]
fn holding_shown(growing: &Growing, held: &str) -> Vec<u8> {
    use rawr_import_model::runner::manifest;
    use rawr_import_vocabulary::classify::representability::{convert::Type, object};
    std::fs::write(growing.root.join("src/main.rs"), held).unwrap();
    let output = crate::compile::captured::Output::transform_plain(
        crate::Compiler::new(&Growing::engine_showing()),
        &growing.snapshot(),
        &mut rawr_runtime::host::TestImportAllocation::default(),
        None,
    )
    .unwrap_or_else(|error| panic!("the held program compiles: {error:?}"));
    let imported = &output.imported;
    let mut uses = imported
        .uses
        .iter()
        .map(|used| {
            let path = rawr_runtime::host::path::public(&used.path).into_owned();
            let impls = crate::import::crossing_impls(
                &used.types,
                &imported.impls,
                imported.programs.source(used.source),
            );
            (used.clone(), path, impls)
        })
        .collect::<Vec<_>>();
    let shown = uses
        .iter()
        .find(|(used, ..)| used.selector == shown_selector())
        .cloned()
        .expect("the held program calls `shown`");
    let mut standing = shown.0.clone();
    standing.types = Box::new([Type::Object(Box::new(object::Object::new(
        rawr_identity::object::Pointer::StandIn,
        rawr_identity::Definition::authenticated(SHOW_TRAIT),
        Box::default(),
        Vec::new(),
    )))]);
    uses.push((standing, shown.1, shown.2));
    let entries = (1..=uses.len())
        .map(|row| ([row as u8; 32], [0; 32], 0))
        .collect::<Vec<_>>();
    let covered = uses
        .iter()
        .enumerate()
        .map(|(row, (used, path, impls))| {
            (row, crate::crate_source::verdict::facts(used, path, impls))
        })
        .collect::<Vec<_>>();
    manifest::carrier_fixture_covering(&entries, &covered)
}

/// The project `name` whose save builds the resident `Boxed` at the
/// instance the running build holds and at one it doesn't, and hands each
/// to `shown`, which the build holds at `i64` and at `Show`'s stand-in, and
/// the owner whose build that is: `Boxed<u8>` joins the save's compile as a
/// type piece with its impls (D1186 (d)).
#[cfg(not(target_arch = "wasm32"))]
fn standing_boxed(name: &str) -> (Growing, impl Fn() -> Owner) {
    let growing = Growing::with_twice(name, "// rawr\nfn main() {}\n", "(value.clone(), value)");
    let boxes = growing.root.join("parts/src/boxes.rs");
    std::fs::write(&boxes, format!("{BOXED}{SHOWN}")).unwrap();
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "pub fn shown<S: Clone>(shape: S) -> i64 { let _ = shape.clone(); 7 }\n",
    )
    .unwrap();
    let held = "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::shown;\n\
                fn kept<T: Clone>(value: T) -> T { value }\n\
                fn main() { let boxed: Boxed<i64> = Boxed::new(1i64); let _ = shown(kept(boxed)); }\n";
    let carrier = holding_shown(&growing, held);
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::shown;\n\
         fn kept<T: Clone>(value: T) -> T { value }\n\
         fn main() {\n    let boxed: Boxed<i64> = Boxed::new(1i64);\n    \
         let _ = shown(kept(boxed));\n    \
         let _ = shown(Boxed::new(2u8));\n}\n",
    )
    .unwrap();
    let owner = move || {
        Owner::new(
            Growing::engine_showing(),
            account::Native::transform(
                rawr_import_model::runner::manifest::Carrier::transform(&carrier)
                    .expect("the fixture carrier reads"),
            ),
        )
    };
    (growing, owner)
}

/// A save that builds a resident generic type at the instance the running
/// build holds and at one it doesn't, and hands each to a crate generic
/// that calls the trait's member (D1186 (d), D1152.5, #2698): the build
/// holds `Boxed::new` and `shown` at `i64` and `shown` at `Show`'s
/// stand-in. `Boxed<u8>` is first used there, so it joins the compile with
/// its impls, `Show`'s among them, and crosses as the stand-in, while
/// `Boxed<i64>` and its call stay native. The save completes in its first
/// compile, keeps no record, and compiles the program a fresh runner
/// compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_type_first_used_at_a_stand_in_joins_its_first_compile_beside_its_held_instance() {
    let (growing, owner) = standing_boxed("shown");
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1186 (d))");
    assert!(
        program.contains("__rawr_crate__parts__boxes::Boxed"),
        "`Boxed<u8>` runs from source: {program}"
    );
    assert!(
        program.contains("rawr.intrinsic.parts::shapes::shown"),
        "each `shown` is the native call: {program}"
    );
    assert!(
        program.contains("rawr.intrinsic.parts::boxes::Boxed::new"),
        "`Boxed::new(1i64)` stays native beside the program's `Boxed<u8>`: {program}"
    );
    assert!(
        program.contains("__rawr_crate__parts__boxes::Boxed::new"),
        "`Boxed::new(2u8)` is the joined type's own: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A type piece's struct, impls and methods join the compile's models by
/// key (#2698): the round after `Boxed<u8>` joins extends the models it
/// built rather than reading the program again, and every extension holds
/// what models built again from the program hold. The compile is the one
/// whose models are built again at each round.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_type_piece_joins_the_compile_s_models_by_key() {
    let (growing, owner) = standing_boxed("keyed");
    let ((program, _), read_again) =
        rawr_lower::fixtures::checked(|| grown(&owner(), &mut Cache::new(), &growing));
    assert!(
        program.contains("__rawr_crate__parts__boxes::Boxed"),
        "`Boxed<u8>` joins as a piece: {program}"
    );
    assert_eq!(read_again, 0, "no extension reads the program again");
    let (rebuilt, _) =
        rawr_lower::fixtures::rebuilt(|| grown(&owner(), &mut Cache::new(), &growing));
    assert_eq!(rebuilt, program);
}

/// A later runner whose first save joins the piece an earlier runner's
/// save joined reuses each of that save's readings (#2698): the rounds
/// before and after `Boxed<u8>` joins read `main` under one key, and the
/// later round reaches the piece's declarations, which the earlier didn't.
/// Each round's reading is kept beside the other's, so neither runner's
/// later round replaces what its earlier round reads again.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_later_runner_whose_save_joins_a_piece_reuses_each_round_s_readings() {
    let (growing, owner) = standing_boxed("joined-runners");
    let directory = growing.root.join("target/rawr");
    // One engine for both runners: a runner's keys read the facades
    // registered in its process, which a second engine's moves.
    let owner = owner();
    // Each runner on a thread of its own, of fresh process state but the
    // same disk.
    let run = || {
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let mut cache = Cache::in_directory(&directory);
                    let (program, _) = grown(&owner, &mut cache, &growing);
                    (program, cache.revealed())
                })
                .join()
                .unwrap()
        })
    };
    let (earlier, read) = run();
    assert!(
        earlier.contains("__rawr_crate__parts__boxes::Boxed"),
        "`Boxed<u8>` joins as a piece: {earlier}"
    );
    assert!(read > 0, "the earlier runner reads the bodies afresh");
    let (later, read) = run();
    assert_eq!(read, 0, "the later runner reads no body again");
    assert_eq!(later, earlier);
}

/// A runner's parts are kept one file per key (#2698): a save that joins
/// `Boxed<u8>` keeps its parts, a later runner's other save, `Boxed<u16>`,
/// keeps the joined piece's part at another key beside it, and a third
/// runner whose save is the first's again lowers no part, reusing each
/// part whole as the first runner kept it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_later_runner_reuses_the_parts_of_an_earlier_save_after_another_save_kept_its_own() {
    let (growing, owner) = standing_boxed("parts-runners");
    let directory = growing.root.join("target/rawr");
    let owner = owner();
    let main = growing.root.join("src/main.rs");
    let first = std::fs::read_to_string(&main).unwrap();
    let run = || {
        std::thread::scope(|scope| {
            scope
                .spawn(|| {
                    let mut cache = Cache::in_directory(&directory);
                    let (program, _) = grown(&owner, &mut cache, &growing);
                    (program, cache.lowered(), cache.bodies_lowered())
                })
                .join()
                .unwrap()
        })
    };
    let (earlier, lowered, _) = run();
    assert!(lowered > 0, "the first runner lowers its parts");
    std::fs::write(&main, first.replace("Boxed::new(2u8)", "Boxed::new(2u16)")).unwrap();
    let (other, ..) = run();
    assert!(
        other.contains("__rawr_crate__parts__boxes::Boxed") && other != earlier,
        "the other save joins `Boxed` at another type: {other}"
    );
    std::fs::write(&main, &first).unwrap();
    let (later, lowered, bodies) = run();
    assert_eq!(
        (lowered, bodies),
        (0, 0),
        "the third runner lowers no part and no body again"
    );
    assert_eq!(later, earlier);
}

/// A crate function that builds a type first used at a stand-in joins the
/// same compile as a piece of its own beside the type's (#2698): the build
/// holds `wrap`, which builds `Boxed { value }`, at `i64` alone, so
/// `wrap(2u8)` runs from source, and `shown` holds its `Boxed<u8>` at
/// `Show`'s stand-in, both read in one round, as M1's `container(..)` and
/// its coercion are. The function's piece reads the module's scope across
/// its pieces, where the joined `Boxed` shadows its glob's resident one,
/// whose fields are private, so its literal builds the joined type. The
/// save completes in its first compile and compiles the program a fresh
/// runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_function_piece_names_the_type_another_piece_of_its_module_joined() {
    let growing = Growing::with_twice(
        "wrapped",
        "// rawr\nfn main() {}\n",
        "(value.clone(), value)",
    );
    let boxes = growing.root.join("parts/src/boxes.rs");
    std::fs::write(
        &boxes,
        format!("{BOXED}{SHOWN}pub fn wrap<T>(value: T) -> Boxed<T> {{ Boxed {{ value }} }}\n"),
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "pub fn shown<S: Clone>(shape: S) -> i64 { let _ = shape.clone(); 7 }\n",
    )
    .unwrap();
    let held = "// rawr\nuse parts::boxes::{wrap, Boxed};\nuse parts::shapes::shown;\n\
                fn kept<T: Clone>(value: T) -> T { value }\n\
                fn main() { let boxed: Boxed<i64> = Boxed::new(1i64); let _ = shown(kept(boxed)); \
                let _ = wrap(1i64); }\n";
    let carrier = holding_shown(&growing, held);
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nuse parts::boxes::{wrap, Boxed};\nuse parts::shapes::shown;\n\
         fn kept<T: Clone>(value: T) -> T { value }\n\
         fn main() {\n    let boxed: Boxed<i64> = Boxed::new(1i64);\n    \
         let _ = shown(kept(boxed));\n    \
         let _ = wrap(1i64);\n    \
         let _ = shown(wrap(2u8));\n}\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_showing(),
            account::Native::transform(
                rawr_import_model::runner::manifest::Carrier::transform(&carrier)
                    .expect("the fixture carrier reads"),
            ),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (#2698)");
    assert!(
        program.contains("__rawr_crate__parts__boxes::wrap"),
        "`wrap` runs its piece's declaration: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A type first used at a stand-in joins as a piece of a module the load
/// already opened (#2698): `Plain(3u8)` opens `boxes` at load, with its
/// `pub use`, and `Boxed<u8>` then joins the same compile as a piece of
/// `boxes`. The piece reads the module's `use`s again at their places in
/// its file, and the resolver takes its `pub use` as the one the module
/// holds, never declaring `forms` a second time, so the save completes in
/// its first compile and compiles the program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_type_piece_of_a_module_the_load_opened_declares_its_reexport_once() {
    let growing = Growing::with_twice(
        "opened-uses",
        "// rawr\nfn main() {}\n",
        "(value.clone(), value)",
    );
    let boxes = growing.root.join("parts/src/boxes.rs");
    std::fs::write(
        &boxes,
        format!("pub use crate::shapes as forms;\n{BOXED}{SHOWN}pub struct Plain<T>(pub T);\n"),
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "pub fn shown<S: Clone>(shape: S) -> i64 { let _ = shape.clone(); 7 }\n",
    )
    .unwrap();
    let held = "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::shown;\n\
                fn kept<T: Clone>(value: T) -> T { value }\n\
                fn main() { let boxed: Boxed<i64> = Boxed::new(1i64); let _ = shown(kept(boxed)); }\n";
    let carrier = holding_shown(&growing, held);
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nuse parts::boxes::{Boxed, Plain};\nuse parts::shapes::shown;\n\
         fn kept<T: Clone>(value: T) -> T { value }\n\
         fn main() {\n    let boxed: Boxed<i64> = Boxed::new(1i64);\n    \
         let _ = shown(kept(boxed));\n    \
         let _ = Plain(3u8);\n    \
         let _ = shown(Boxed::new(2u8));\n}\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_showing(),
            account::Native::transform(
                rawr_import_model::runner::manifest::Carrier::transform(&carrier)
                    .expect("the fixture carrier reads"),
            ),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (#2698)");
    assert!(
        program.contains("__rawr_crate__parts__boxes::Plain"),
        "the load opened `boxes` with `Plain`: {program}"
    );
    assert!(
        program.contains("__rawr_crate__parts__boxes::Boxed::new"),
        "`Boxed::new(2u8)` is the joined type's own: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A save's first call of a crate generic whose bound names a std trait
/// the program never names, as events' `outline::tint(tint: impl
/// Into<Tint>)`, joins as a piece that declares the trait (#2698): the
/// program meets `i64: Into<i64>` through std's blanket impl, as rustc
/// does, never "the trait bound `i64: Into<i64>` is not satisfied". The
/// save completes in its first compile, and the models a round extends
/// with the piece are those a build of the program reads.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_piece_whose_bound_names_a_std_trait_the_program_never_names_declares_it() {
    let growing = Growing::new(
        "piece-into",
        "// rawr\nuse parts::shapes::twice;\nfn main() { let _ = twice(1i64); }\n",
    );
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "pub fn twice(value: impl Into<i64>) -> (i64, i64) {\n    \
         let value = value.into();\n    (value, value)\n}\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "the first compile grew nothing");
    assert!(
        program.contains("__rawr_crate__parts__shapes::twice"),
        "the call runs its piece's declaration: {program}"
    );
    let (rebuilt, _) =
        rawr_lower::fixtures::rebuilt(|| grown(&owner(), &mut Cache::new(), &growing));
    assert_eq!(rebuilt, program);
}

/// A type first used at a stand-in joins with an inherent member whose
/// `where` clause and body name `Shower`, a public alias of a boxed
/// closure its module declares after the impl (#2698), as iced's
/// `Container::style` names `StyleFn`. The type's piece declares the alias
/// and resolves its target before the bound reads it, so the save
/// completes in its first compile and compiles the program a fresh runner
/// compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_type_piece_resolves_the_alias_its_members_name() {
    let growing = Growing::with_twice(
        "aliased",
        "// rawr\nfn main() {}\n",
        "(value.clone(), value)",
    );
    let boxes = growing.root.join("parts/src/boxes.rs");
    std::fs::write(
        &boxes,
        format!(
            "{BOXED}{SHOWN}impl<T> Boxed<T> {{\n    \
             pub fn shower<'a>(&'a self) -> i64\n    where\n        \
             T: From<Shower<'a, T>> + 'a,\n    {{\n        \
             let shower: Shower<'a, T> = Box::new(|_| 7);\n        \
             shower(&self.value)\n    }}\n}}\n\
             pub type Shower<'a, T> = Box<dyn Fn(&T) -> i64 + 'a>;\n"
        ),
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "pub fn shown<S: Clone>(shape: S) -> i64 { let _ = shape.clone(); 7 }\n",
    )
    .unwrap();
    let held = "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::shown;\n\
                fn kept<T: Clone>(value: T) -> T { value }\n\
                fn main() { let boxed: Boxed<i64> = Boxed::new(1i64); let _ = shown(kept(boxed)); }\n";
    let carrier = holding_shown(&growing, held);
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::shown;\n\
         fn kept<T: Clone>(value: T) -> T { value }\n\
         fn main() {\n    let boxed: Boxed<i64> = Boxed::new(1i64);\n    \
         let _ = shown(kept(boxed));\n    \
         let _ = shown(Boxed::new(2u8));\n}\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_showing(),
            account::Native::transform(
                rawr_import_model::runner::manifest::Carrier::transform(&carrier)
                    .expect("the fixture carrier reads"),
            ),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (#2698)");
    assert!(
        program.contains("__rawr_crate__parts__boxes::Boxed::new"),
        "`Boxed::new(2u8)` is the joined type's own: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A piece of a module the load opened, which re-exports a function the
/// build holds no code for, as iced's `helpers` has `pub use
/// crate::component::component;` (#2698): the load's form of the module
/// leaves that `use` out and binds `twice` through its glob of the native
/// module, so the piece leaves it out too and reads that binding, never
/// "duplicate item `twice`" nor an import of a function no seed includes.
/// The save completes in its first compile and compiles the program a
/// fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_piece_leaves_out_the_reexport_its_loaded_modules_glob_binds() {
    let growing = Growing::new(
        "loaded-glob",
        "// rawr\nuse parts::boxes::{again, Plain};\n\
         fn main() { let _ = Plain(3u8); let _ = again(1i64); }\n",
    );
    std::fs::write(
        growing.root.join("parts/src/boxes.rs"),
        "pub use crate::shapes::twice;\npub struct Plain<T>(pub T);\n\
         pub fn again<T>(value: T) -> T { value }\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_holding(&[], &["boxes::twice"]),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "the first compile grew nothing");
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A crate function of another module than a type first used at a
/// stand-in, which builds the type by its inherent `new` and names it by a
/// `use`, as iced's `helpers::container` returns `Container::new(content)`
/// through `use crate::container::Container;` (#2698). The build holds
/// `wrapped` at `i64` alone, so `wrapped(2u8)` runs from source as a piece
/// of `shapes` beside `Boxed`'s piece of `boxes`, and its `use` names the
/// joined `Boxed`, the type its body's `Boxed::new` builds. The save
/// completes in its first compile and compiles the program a fresh runner
/// compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_function_piece_names_by_its_use_the_type_another_modules_piece_joined() {
    let growing = Growing::with_twice(
        "wrapped-elsewhere",
        "// rawr\nfn main() {}\n",
        "(value.clone(), value)",
    );
    std::fs::write(
        growing.root.join("parts/src/boxes.rs"),
        format!("{BOXED}{SHOWN}"),
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "use crate::boxes::Boxed;\n\
         pub fn shown<S: Clone>(shape: S) -> i64 { let _ = shape.clone(); 7 }\n\
         pub fn wrapped<T>(value: T) -> Boxed<T> { Boxed::new(value) }\n",
    )
    .unwrap();
    let held = "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::{shown, wrapped};\n\
                fn kept<T: Clone>(value: T) -> T { value }\n\
                fn main() { let boxed: Boxed<i64> = Boxed::new(1i64); let _ = shown(kept(boxed)); \
                let _ = wrapped(1i64); }\n";
    let carrier = holding_shown(&growing, held);
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::{shown, wrapped};\n\
         fn kept<T: Clone>(value: T) -> T { value }\n\
         fn main() {\n    let boxed: Boxed<i64> = Boxed::new(1i64);\n    \
         let _ = shown(kept(boxed));\n    \
         let _ = wrapped(1i64);\n    \
         let _ = shown(wrapped(2u8));\n}\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_showing(),
            account::Native::transform(
                rawr_import_model::runner::manifest::Carrier::transform(&carrier)
                    .expect("the fixture carrier reads"),
            ),
        )
    };
    // The piece of `shapes` imports the program's `Boxed`, which the
    // models take by key (#2698).
    let ((program, records), read_again) =
        rawr_lower::fixtures::checked(|| grown(&owner(), &mut Cache::new(), &growing));
    assert_eq!(read_again, 0, "no extension reads the program again");
    assert_eq!(records, "", "no round grew (#2698)");
    assert!(
        program.contains("__rawr_crate__parts__shapes::wrapped"),
        "`wrapped` runs its piece's declaration: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A crate function no facade holds whose result is a type the build holds
/// at another instance, as iced's `helpers::container` on a base that never
/// named it returns `Container<'a, W, Theme>` (#2698): `framed(2u8)` runs
/// from source and `shown` holds its `Boxed<u8>` at `Show`'s stand-in.
/// The round that appends `framed`'s piece appends `Boxed`'s before it,
/// so the piece's signature and its body's `Boxed::new` both name the
/// joined `Boxed`. Before, `Boxed` joined a round later and the signature
/// still named the resident one. The save completes in its first compile
/// and compiles the program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_function_no_facade_holds_joins_after_the_type_its_result_first_uses() {
    let growing = Growing::with_twice(
        "framed-unheld",
        "// rawr\nfn main() {}\n",
        "(value.clone(), value)",
    );
    std::fs::write(
        growing.root.join("parts/src/boxes.rs"),
        format!("{BOXED}{SHOWN}"),
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "use crate::boxes::Boxed;\n\
         pub fn shown<S: Clone>(shape: S) -> i64 { let _ = shape.clone(); 7 }\n\
         pub fn framed<T>(value: T) -> Boxed<T> { Boxed::new(value) }\n",
    )
    .unwrap();
    let held = "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::shown;\n\
                fn kept<T: Clone>(value: T) -> T { value }\n\
                fn main() { let boxed: Boxed<i64> = Boxed::new(1i64); let _ = shown(kept(boxed)); }\n";
    let carrier = holding_shown(&growing, held);
    std::fs::write(
        growing.root.join("src/main.rs"),
        "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::{framed, shown};\n\
         fn kept<T: Clone>(value: T) -> T { value }\n\
         fn main() {\n    let boxed: Boxed<i64> = Boxed::new(1i64);\n    \
         let _ = shown(kept(boxed));\n    \
         let _ = shown(framed(2u8));\n}\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_showing(),
            account::Native::transform(
                rawr_import_model::runner::manifest::Carrier::transform(&carrier)
                    .expect("the fixture carrier reads"),
            ),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (#2698)");
    assert!(
        program.contains("__rawr_crate__parts__shapes::framed"),
        "`framed` runs its piece's declaration: {program}"
    );
    assert!(
        program.contains("__rawr_crate__parts__boxes::Boxed::new"),
        "`framed`'s `Boxed::new(value)` is the joined type's own: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A crate function run from source that names a resident type's generic
/// method as a value, as iced's `tree::diff_children` hands `Tree::diff`
/// to `diff_children_custom` (#2698): the build holds `Marker::marked` at
/// `i32` alone, so `apply(&marker, 3u8)` runs from source and its
/// `Marker::marked` is the closure that calls the function a piece
/// declares for the method, at the instance its use gives it, as a call
/// written there is. No round grows, and the save compiles the program a
/// fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_piece_names_a_resident_method_that_runs_from_source_as_a_value() {
    let growing = Growing::new(
        "method-value",
        "// rawr\nfn main() {\n    let marker = more::inner::marker();\n    \
         let _ = marker.marked(2i32, None);\n    let _ = more::inner::apply(&marker, 3u8);\n}\n",
    );
    std::fs::write(
        growing.root.join("more/src/inner.rs"),
        "pub fn once<T>(value: T) -> T { value }\n\
         pub struct Mark<T>(pub T);\n\
         pub struct Marker;\n\
         impl Marker {\n    \
         pub fn marked<T>(&self, value: T, _mark: Option<Mark<T>>) -> T { value }\n}\n\
         pub fn marker() -> Marker { Marker }\n\
         pub fn apply<T>(marker: &Marker, value: T) -> T { call(marker, value, Marker::marked) }\n\
         fn call<T>(marker: &Marker, value: T, marked: impl Fn(&Marker, T, Option<Mark<T>>) -> T) -> T {\n    \
         marked(marker, value, None)\n}\n",
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_marking(),
            account::Native::transform(holding_at_i32(
                "more::inner::Marker::marked",
                &marker_marked(),
            )),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1187.3)");
    assert!(
        program.contains("::__rawr_member__Marker__marked#"),
        "`Marker::marked` as a value calls the piece's function's instance: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A crate function generic over the closure it takes alone, which the
/// build holds at no closure, as iced's `container::layout(.., |tree,
/// limits| ..)` that a save's first `Container` calls (#2698): its use
/// has no types, yet the function has a source form, so it runs from
/// source with the program's closure rather than being refused. No round
/// grows, and the save compiles the program a fresh runner compiles.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_function_generic_over_its_closure_alone_runs_from_source_when_unheld() {
    let growing = Growing::new(
        "applied",
        "// rawr\nuse parts::shapes::applied;\n\
         fn main() { let _ = applied(2, |value| value + 1); }\n",
    );
    let shapes = growing.root.join("parts/src/shapes.rs");
    let twice = std::fs::read_to_string(&shapes).unwrap();
    std::fs::write(
        &shapes,
        format!("{twice}pub fn applied(value: i64, with: impl FnOnce(i64) -> i64) -> i64 {{ with(value) }}\n"),
    )
    .unwrap();
    let owner = || {
        Owner::new(
            Growing::engine_applying(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1187.3)");
    assert!(
        program.contains("__rawr_crate__parts__shapes::applied"),
        "`applied` runs its piece's declaration: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}

/// A crate type a piece joined a runner's compile with stays in the
/// runner's later generations (D1165.1, #2698): `Boxed<u8>` joins at
/// `Show`'s stand-in, as M1's `Container` does, and a later save that
/// stops naming it still declares it, as a live value of it, which
/// iced's retained widget tree holds, needs. The runner carries the
/// type's seed, so the save's load opens its module for it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_type_a_piece_joined_stays_in_the_runner_s_later_generations() {
    let growing = Growing::with_twice(
        "carried-piece",
        "// rawr\nfn main() {}\n",
        "(value.clone(), value)",
    );
    std::fs::write(
        growing.root.join("parts/src/boxes.rs"),
        format!("{BOXED}{SHOWN}"),
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "pub fn shown<S: Clone>(shape: S) -> i64 { let _ = shape.clone(); 7 }\n",
    )
    .unwrap();
    let held = "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::shown;\n\
                fn kept<T: Clone>(value: T) -> T { value }\n\
                fn main() { let boxed: Boxed<i64> = Boxed::new(1i64); let _ = shown(kept(boxed)); }\n";
    let carrier = holding_shown(&growing, held);
    let joined = "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::shown;\n\
                  fn kept<T: Clone>(value: T) -> T { value }\n\
                  fn main() {\n    let boxed: Boxed<i64> = Boxed::new(1i64);\n    \
                  let _ = shown(kept(boxed));\n    \
                  let _ = shown(Boxed::new(2u8));\n}\n";
    std::fs::write(growing.root.join("src/main.rs"), joined).unwrap();
    let owner = Owner::new(
        Growing::engine_showing(),
        account::Native::transform(
            rawr_import_model::runner::manifest::Carrier::transform(&carrier)
                .expect("the fixture carrier reads"),
        ),
    );
    let mut cache = Cache::new();
    let (first, _) = grown(&owner, &mut cache, &growing);
    assert!(
        first.contains("__rawr_crate__parts__boxes::Boxed"),
        "`Boxed<u8>` joins as a piece: {first}"
    );
    std::fs::write(growing.root.join("src/main.rs"), held).unwrap();
    let (saved, _) = grown(&owner, &mut cache, &growing);
    assert!(
        saved.contains("__rawr_crate__parts__boxes::Boxed"),
        "the runner carries the joined `Boxed`: {saved}"
    );
}

/// A save after one whose piece joined a crate type compiles with the
/// piece already in its program (D1165.1, D1165.4, #2698): the piece's
/// source is where the first save's reveal appended it and holds what it
/// held then, so the second save joins nothing, compiles what the first
/// did, and a same-length body edit after it replays its reveal.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_save_after_a_join_starts_with_the_joined_piece_and_replays_a_body_edit() {
    let growing = Growing::with_twice(
        "carried-start",
        "// rawr\nfn main() {}\n",
        "(value.clone(), value)",
    );
    std::fs::write(
        growing.root.join("parts/src/boxes.rs"),
        format!("{BOXED}{SHOWN}"),
    )
    .unwrap();
    std::fs::write(
        growing.root.join("parts/src/shapes.rs"),
        "pub fn shown<S: Clone>(shape: S) -> i64 { let _ = shape.clone(); 7 }\n",
    )
    .unwrap();
    let held = "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::shown;\n\
                fn kept<T: Clone>(value: T) -> T { value }\n\
                fn main() { let boxed: Boxed<i64> = Boxed::new(1i64); let _ = shown(kept(boxed)); }\n";
    let carrier = holding_shown(&growing, held);
    let joined = |count: u8| {
        format!(
            "// rawr\nuse parts::boxes::Boxed;\nuse parts::shapes::shown;\n\
             fn kept<T: Clone>(value: T) -> T {{ value }}\n\
             fn main() {{\n    let boxed: Boxed<i64> = Boxed::new(1i64);\n    \
             let _ = shown(kept(boxed));\n    \
             let _ = shown(Boxed::new({count}u8));\n}}\n"
        )
    };
    std::fs::write(growing.root.join("src/main.rs"), joined(2)).unwrap();
    let owner = Owner::new(
        Growing::engine_showing(),
        account::Native::transform(
            rawr_import_model::runner::manifest::Carrier::transform(&carrier)
                .expect("the fixture carrier reads"),
        ),
    );
    let mut cache = Cache::new();
    let (first, _) = grown(&owner, &mut cache, &growing);
    assert!(
        first.contains("__rawr_crate__parts__boxes::Boxed"),
        "`Boxed<u8>` joins as a piece: {first}"
    );
    assert!(!cache.pieces().is_empty(), "the runner carries the piece");
    let (again, _) = grown(&owner, &mut cache, &growing);
    assert!(
        cache.joined_pieces().is_empty(),
        "the second save's program holds the piece from its start: it joins nothing"
    );
    assert_eq!(again, first, "the piece keeps the form and place it ran in");
    std::fs::write(growing.root.join("src/main.rs"), joined(3)).unwrap();
    let _ = grown(&owner, &mut cache, &growing);
    assert_eq!(
        cache.lowerings().revealing(),
        Some(&rawr_lower::Revealing::Replayed),
        "a same-length body edit replays the second save's reveal"
    );
}

/// A from-source body's call of a generic inherent member of a resident
/// type the build holds where its crate's root re-exports it from a
/// private module, as iced_core holds `Size` at its root through `pub use
/// size::Size;` while a from-source `layout` calls `Size::expand`
/// (#2698): the member's signature names its own type, which the build
/// holds, so its piece declares the member over the native type and never
/// the type again (D1156.1), and the call lowers to it in one compile.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_member_naming_its_resident_type_re_exported_from_a_private_module_joins_as_a_piece() {
    let growing = transitive_tree("tree-private", false);
    for (path, text) in [
        ("deep/src/lib.rs", "mod cells;\npub use cells::{Tree, tree};\n"),
        (
            "deep/src/cells.rs",
            "pub struct Tree;\n\
             impl Tree {\n    pub fn adopt<T>(&mut self, value: T, _beside: &Tree) -> T { value }\n}\n\
             pub fn tree() -> Tree { Tree }\n",
        ),
        (
            "parts/src/shapes.rs",
            "pub fn twice<T: Clone>(value: T) -> (T, T) { (value.clone(), value) }\n\
             pub fn relay<T>(value: T) -> T {\n    let mut tree = deep::tree();\n    \
             let beside = deep::tree();\n    tree.adopt(value, &beside)\n}\n",
        ),
    ] {
        std::fs::write(growing.root.join(path), text).unwrap();
    }
    let engine = || {
        use rawr_runtime::host::{facade, item, signature, type_ref};
        let mut engine = Growing::engine();
        let mut deep =
            facade::Builder::new("__rawr_source_deep", facade::Abi::new(1).unwrap()).unwrap();
        struct Tree;
        deep.type_::<Tree>("Tree", &[], &[]).unwrap();
        deep.inherent("Tree", &["adopt"]);
        let mut make = signature::Builder::new();
        make.output(type_ref::Type::registered("Tree").unwrap());
        deep.item(item::Definition::function("tree", make.finish()).unwrap())
            .unwrap();
        engine.register_host_facade(deep.finish().unwrap()).unwrap();
        engine
    };
    let owner = || {
        Owner::new(
            engine(),
            account::Native::transform(account::fixtures::carrier()),
        )
    };
    let (program, records) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(records, "", "no round grew (D1187.3)");
    assert!(
        program.contains("::__rawr_member__Tree__adopt"),
        "`adopt` joins as a piece over the native `Tree`: {program}"
    );
    let (fresh, _) = grown(&owner(), &mut Cache::new(), &growing);
    assert_eq!(fresh, program);
}
