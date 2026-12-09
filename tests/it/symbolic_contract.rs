#![cfg(feature = "rust-import-driver-tests")]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rawr_import::cargo::config::{Dependency, Environment};
use rawr_import::cargo::{Limits, Request};
use rawr_import::extract;
use rawr_import::process::Native;
use rawr_import_model::classify;
use rawr_package::reload;
use rawr_resolve::project;
use rawr_runtime::Engine;

static NEXT: AtomicU64 = AtomicU64::new(1);

#[test]
fn real_extracted_contract_is_snapshot_bound_positioned_and_symbolic() {
    let mut lane = rawr_import::store::test_lane();
    let capture = Fixture::new("");
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let contract = extracted_contract(&mut lane, &capture.root, &native, &limits).expect("the unchanged Rust fixture extracts and classifies");
    let record = contract
        .outcomes()
        .find(|outcome| outcome.export().root_alias() == "fixture" && outcome.export().path().eq(["Record"]))
        .expect("the selected facade retains Record");
    let record_associated = record
        .implementations()
        .flat_map(rawr_import_model::classify::ImplementationOutcome::associated)
        .map(|outcome| (outcome.name(), outcome.representability(), outcome.identity().selector()))
        .collect::<Vec<_>>();
    assert!(
        record_associated
            .iter()
            .any(|(name, representability, selector)| { *name == "shared" && matches!(representability, rawr_import_vocabulary::classify::representability::Representability::Method(_)) && matches!(selector, rawr_identity::Selector::Method { .. }) }),
        "Record associated outcomes: {record_associated:#?}"
    );
    let engine = Engine::new();

    let positive = Fixture::new("use fixture::integer_only; integer_only()\n");
    let demand = rawr_package::Compiler::new(&engine)
        .compile_imported(&contract, snapshot(&engine, &positive.source))
        .expect("the extracted free function type-checks symbolically");
    assert_eq!(demand.entries().len(), 1);
    assert!(matches!(demand.entries().next().map(|entry| entry.identity().selector()), Some(rawr_identity::Selector::Function { .. })));
    assert_eq!(demand.contract_fingerprint(), contract.fingerprint());
    assert!(!demand.canonical_bytes().is_empty());

    let pathless_return = Fixture::new("use fixture::make_record; let value = make_record();\n");
    let pathless_demand = rawr_package::Compiler::new(&engine)
        .compile_imported(&contract, snapshot(&engine, &pathless_return.source))
        .expect("a free return stays semantic when its type has same-facade aliases");
    assert_eq!(pathless_demand.entries().len(), 1);

    // `RecordA` and `RecordB` re-export the one `Record`, so rustc reads the
    // returned value's field without naming any alias.
    let aliased_member = Fixture::new("use fixture::make_record; make_record().left\n");
    rawr_package::Compiler::new(&engine)
        .compile_imported(&contract, snapshot(&engine, &aliased_member.source))
        .expect("a field of a type with same-facade aliases reads as rustc reads it");

    let grammar = Fixture::new(
        r#"
use fixture::{Forms, Record, Tuple, Unit, private_record};
Unit;
let tuple = Tuple(1, 2);
tuple.0;
let record = Record { left: 1, right: 2 };
record.shared();
Forms::Unit;
Forms::Tuple(1, 2);
Forms::Named { left: 1, right: 2 };
let opaque = private_record();
opaque.visible
"#,
    );
    let grammar_demand = rawr_package::Compiler::new(&engine)
        .compile_imported(&contract, snapshot(&engine, &grammar.source))
        .expect("all admitted constructor forms and readable public fields stay symbolic");
    assert!(grammar_demand.entries().len() >= 10);

    for source in [
        "use fixture::Record; Record::new(1, 2).shared()\n",
        "use fixture::Record; let mut value = Record { left: 1, right: 2 }; value.mutable()\n",
        "use fixture::Record; let value = Record { left: 1, right: 2 }; value.owned()\n",
        "use fixture::Record; Record::ONE\n",
    ] {
        let associated = Fixture::new(source);
        rawr_package::Compiler::new(&engine)
            .compile_imported(&contract, snapshot(&engine, &associated.source))
            .expect("associated function, constant, and receiver mode remain symbolic");
    }

    let mut recursive_aliases = Vec::new();
    for root in ["fixture", "fixture_b"] {
        let alias = Fixture::new(&format!("use {root}::Record; let value = Record {{ left: 1, right: 2 }}; value.recursive().left\n"));
        let demand = rawr_package::Compiler::new(&engine)
            .compile_imported(&contract, snapshot(&engine, &alias.source))
            .expect("recursive output remains on its exact selected facade alias");
        recursive_aliases.push(
            demand
                .entries()
                .find(|entry| matches!(entry.identity().selector(), rawr_identity::Selector::Method { .. }))
                .expect("the recursive method is demanded")
                .identity()
                .clone(),
        );
    }
    assert_ne!(recursive_aliases[0], recursive_aliases[1]);

    let duplicate = Fixture::new("use fixture::integer_only; let first = integer_only(); integer_only()\n");
    let duplicated = rawr_package::Compiler::new(&engine)
        .compile_imported(&contract, snapshot(&engine, &duplicate.source))
        .expect("duplicate positioned uses remain valid demand");
    assert_eq!(duplicated.entries().len(), 2);
    let entries = duplicated.entries().collect::<Vec<_>>();
    assert_eq!(entries[0].identity(), entries[1].identity());
    assert_ne!(entries[0].origin(), entries[1].origin());

    let deferred = Fixture::new("use fixture::PrimitiveAlias; PrimitiveAlias\n");
    let error = match rawr_package::Compiler::new(&engine).compile_imported(&contract, snapshot(&engine, &deferred.source)) {
        Ok(_) => panic!("a contract-known deferred import must reject"),
        Err(error) => error,
    };
    let report = error.report().expect("dual-origin evidence is valid");
    assert_eq!(error.category(), rawr_package::Category::Resolution);
    assert_eq!(report.labels().len(), 1);
    assert!(!report.external_labels().is_empty());

    let namespace_collision = Fixture::new("use fixture::ImplSurface; ImplSurface\n");
    let first = rawr_package::Compiler::new(&engine)
        .compile_imported(&contract, snapshot(&engine, &namespace_collision.source))
        .expect("an admitted type sibling resolves without unavailable value evidence");
    let repeated_collision = Fixture::new("use fixture::ImplSurface; ImplSurface\n");
    let second = rawr_package::Compiler::new(&engine)
        .compile_imported(&contract, snapshot(&engine, &repeated_collision.source))
        .expect("the admitted sibling remains deterministic");
    assert_eq!(first.fingerprint(), second.fingerprint());
    assert!(first.entries().all(|entry| { matches!(entry.identity().selector(), rawr_identity::Selector::StructConstructor(_)) }));

    let unknown = Fixture::new("use fixture::missing; missing\n");
    let error = match rawr_package::Compiler::new(&engine).compile_imported(&contract, snapshot(&engine, &unknown.source)) {
        Ok(_) => panic!("a genuinely unknown import must reject"),
        Err(error) => error,
    };
    let report = error.report().expect("unknown import evidence remains valid");
    assert_eq!(error.category(), rawr_package::Category::Resolution);
    assert_eq!(report.labels().len(), 1);
    assert!(report.external_labels().is_empty());

    for source in [
        "use fixture::Record; let value = Record { left: 1, right: 2 }; value.missing\n",
        "use fixture::Tuple; Tuple(1)\n",
        "use fixture::Forms; Forms::Missing\n",
        "use fixture::integer_only; integer_only(1)\n",
        "use fixture::Record; let value = Record { left: 1, right: 2 }; value.mutable()\n",
        "use fixture::private_record; let value = private_record(); value.owned(); value.hidden()\n",
        "use fixture::PrivateRecord; PrivateRecord { visible: 1 }\n",
    ] {
        let invalid = Fixture::new(source);
        let error = match rawr_package::Compiler::new(&engine).compile_imported(&contract, snapshot(&engine, &invalid.source)) {
            Ok(_) => panic!("invalid admitted imported grammar must reject: {source}"),
            Err(error) => error,
        };
        let report = error.report().expect("invalid imported grammar retains diagnostic evidence");
        assert!(matches!(error.category(), rawr_package::Category::Compilation | rawr_package::Category::Resolution), "{source}");
        assert!(!report.labels().is_empty(), "{source}");
        // The crate's place is a label, or the note rustc gives at a moving
        // method's `self`.
        assert!(!report.external_labels().is_empty() || !report.sections().is_empty(), "{source}");
    }

    let stale = Fixture::new("use fixture::integer_only; integer_only()\n");
    let stale_snapshot = snapshot(&engine, &stale.source);
    fs::write(&stale.source, "use fixture::integer_only; integer_only() // changed\n").expect("fixture body changes after snapshot");
    let error = match rawr_package::Compiler::new(&engine).compile_imported(&contract, stale_snapshot) {
        Ok(_) => panic!("stale source cannot mint sealed demand"),
        Err(error) => error,
    };
    assert_eq!(error.category(), rawr_package::Category::Resource);
}

/// A path through a wholesale crate re-export (`pub use inner_api;`)
/// that extraction only named is reported as demand; importing again with it
/// demanded resolves the path and type-checks the call.
#[test]
fn a_path_through_a_reexported_crate_is_demanded_then_resolves() {
    let mut lane = rawr_import::store::test_lane();
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let engine = Engine::new();
    let source = Fixture::new("use outer::inner_api::nested::deeper; let value = deeper();\n");

    let undemanded = reexport_contract(&mut lane, &source.root, &native, &limits, &[]);
    let error = match rawr_package::Compiler::new(&engine).compile_imported(&undemanded, snapshot(&engine, &source.source)) {
        Ok(_) => panic!("an unextracted path through the alias cannot resolve"),
        Err(error) => error,
    };
    assert_eq!(error.rust_demand(), Some("outer::inner_api::nested::deeper"));

    let demanded = reexport_contract(&mut lane, &source.root, &native, &limits, &["outer", "inner_api", "nested", "deeper"]);
    let demand = rawr_package::Compiler::new(&engine)
        .compile_imported(&demanded, snapshot(&engine, &source.source))
        .expect("the demanded path resolves and its call type-checks");
    assert!(demand.entries().any(|entry| matches!(entry.identity().selector(), rawr_identity::Selector::Function { .. })));

    let unrelated = Fixture::new("use outer::missing; missing()\n");
    let error = match rawr_package::Compiler::new(&engine).compile_imported(&undemanded, snapshot(&engine, &unrelated.source)) {
        Ok(_) => panic!("a missing path outside the alias stays unknown"),
        Err(error) => error,
    };
    assert_eq!(error.rust_demand(), None);
}

/// The demand a launch discovers is remembered beside the project
/// cache, so the next preparation starts from it and resolves on its first
/// attempt; a malformed file is an empty set.
#[test]
fn a_remembered_crate_demand_resolves_on_the_first_attempt() {
    let mut lane = rawr_import::store::test_lane();
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let engine = Engine::new();
    let source = Fixture::new("use outer::inner_api::nested::deeper; let value = deeper();\n");
    let path = "outer::inner_api::nested::deeper";

    fs::create_dir_all(source.root.join("target/rawr/cache")).expect("the project cache exists");
    fs::write(source.root.join("target/rawr/cache/demand"), "outer\n").expect("a malformed demand file");
    assert!(rawr_import::crate_demand::load(&source.root).is_empty());

    rawr_import::crate_demand::store(&source.root, &[rawr_import_model::crate_demand::Demanded::selected(path)]);
    let remembered = rawr_import::crate_demand::load(&source.root);
    assert_eq!(remembered, [rawr_import_model::crate_demand::Demanded::selected(path)]);
    let segments = remembered[0].path.split("::").collect::<Vec<_>>();
    let contract = reexport_contract(&mut lane, &source.root, &native, &limits, &segments);
    rawr_package::Compiler::new(&engine)
        .compile_imported(&contract, snapshot(&engine, &source.source))
        .expect("the remembered demand resolves on the first attempt");
}

/// A demanded dependency publishes its complete name index, so a typo
/// is an unresolved import with a suggestion, never demand (no extra probe).
#[test]
fn a_typo_in_a_demanded_path_is_unresolved_without_demand() {
    let mut lane = rawr_import::store::test_lane();
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let engine = Engine::new();
    let source = Fixture::new("use app::widget::buton; buton(1)\n");
    let contract = demand_contract(&mut lane, &source.root, &native, &limits, &["app::widget::Button", "app::widget::buton"]);
    let error = match rawr_package::Compiler::new(&engine).compile_imported(&contract, snapshot(&engine, &source.source)) {
        Ok(_) => panic!("a typo cannot resolve"),
        Err(error) => error,
    };
    assert_eq!(error.rust_miss(), None, "a path the index lacks is never demanded");
    let shown = rawr_runtime::diagnostic::render(&error.report().expect("the miss has a report"));
    assert!(shown.starts_with("error[E0432]: unresolved import `app::widget::buton`\n"), "{shown}");
    assert!(shown.contains("no `buton` in `widget`") && shown.contains("a similar name exists in the module: `button`"), "{shown}");
}

/// A glob import demands every public name of its module, so names it
/// binds (here through the module's own glob re-export) resolve.
#[test]
fn a_glob_import_expands_and_resolves() {
    let mut lane = rawr_import::store::test_lane();
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let engine = Engine::new();
    let source = Fixture::new("use app::widget::*; let value = slider(1); let made = button(2); Button::new(3)\n");
    let contract = demand_contract(&mut lane, &source.root, &native, &limits, &["app::widget::*"]);
    rawr_package::Compiler::new(&engine)
        .compile_imported(&contract, snapshot(&engine, &source.source))
        .expect("the names the glob binds resolve and type-check");
}

/// A path the index holds but extraction did not is demanded once;
/// importing again with it demanded resolves it.
#[test]
fn a_path_the_index_holds_is_demanded_once_then_resolves() {
    let mut lane = rawr_import::store::test_lane();
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let engine = Engine::new();
    let source = Fixture::new("use app::widget::{Button, slider}; let value = slider(1); Button::new(2)\n");
    let first = demand_contract(&mut lane, &source.root, &native, &limits, &["app::widget::Button"]);
    let error = match rawr_package::Compiler::new(&engine).compile_imported(&first, snapshot(&engine, &source.source)) {
        Ok(_) => panic!("an undemanded item is not extracted"),
        Err(error) => error,
    };
    assert_eq!(error.rust_miss(), Some("app::widget::slider"));
    let second = demand_contract(&mut lane, &source.root, &native, &limits, &["app::widget::Button", "app::widget::slider"]);
    rawr_package::Compiler::new(&engine)
        .compile_imported(&second, snapshot(&engine, &source.source))
        .expect("the demanded path resolves");
}

/// One compilation reports everything a body misses, past its first miss,
/// so one more import asks for it all, not one item per attempt (#662).
#[test]
fn every_miss_is_demanded_at_once() {
    let mut lane = rawr_import::store::test_lane();
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let engine = Engine::new();
    let source = Fixture::new("fn first() -> i64 {\n    let label = app::widget::button(2).label;\n    let value = app::widget::slider(1).value();\n    label + value\n}\nfn second() -> i64 { app::widget::slider(3).value() }\nfirst() + second()\n");
    let first = demand_contract(&mut lane, &source.root, &native, &limits, &["app::widget::Button"]);
    let error = match rawr_package::Compiler::new(&engine).compile_imported(&first, snapshot(&engine, &source.source)) {
        Ok(_) => panic!("undemanded items are not extracted"),
        Err(error) => error,
    };
    let missed = error.rust_misses().into_iter().map(|(path, ..)| path).collect::<Vec<_>>();
    assert_eq!(missed.first(), Some(&"app::widget::button"), "the first miss is reported: {missed:?}");
    assert!(missed.contains(&"app::widget::slider"), "a later statement's miss is asked for with it: {missed:?}");
    let all = demand_contract(&mut lane, &source.root, &native, &limits, &["app::widget::Button", "app::widget::slider", "app::widget::button"]);
    rawr_package::Compiler::new(&engine)
        .compile_imported(&all, snapshot(&engine, &source.source))
        .expect("every demanded path resolves");
}

/// One compilation goes on past a `?` whose error conversion it misses
/// and past the `?` of a method it misses, so the members a body's
/// consecutive statements miss are asked for in one round, not one round
/// each, as todo.rs's `DomBackend::new()?`, `on_key_event(..)?` and
/// `draw_web` were (#2733): a cold check takes the minimum, one round
/// that asks and one that passes.
#[test]
fn a_bodys_misses_past_its_question_marks_are_demanded_at_once() {
    let source = Fixture::new(
        "use app::fallible::{Backend, Fault, Listen};\n\
         fn run() -> Result<i64, Fault> {\n    let mut backend = Backend::open(1)?;\n    backend.listen(2)?;\n    Ok(backend.heard())\n}\n\
         match run() { Ok(value) => value, Err(_) => 0 }\n",
    );
    let asked = rounds_to_pass(&source, &["app::fallible::Backend", "app::fallible::Fault", "app::fallible::Listen"]);
    assert_eq!(asked.len(), 1, "one round asks for every member, one passes: {asked:?}");
    for member in ["app::fallible::Fault::from", "app::fallible::Backend::listen", "app::fallible::Backend::heard"] {
        assert!(asked[0].iter().any(|path| path == member), "{member} is asked for in the first round: {asked:?}");
    }
}

/// A reveal round that reveals nothing for a miss still lowers the bodies
/// that read no unrevealed output, so `run`'s misses are asked for with
/// `opened`'s, where they waited a round for the reveal (D1189.2, #2733).
/// The script's statements read `opened`'s output, so they wait: they ask
/// for nothing the revealed program doesn't.
#[test]
fn a_reveal_that_misses_still_asks_for_the_other_bodies_misses() {
    let source = Fixture::new(
        "use app::fallible::{Backend, Fault, Listen};\n\
         fn opened(backend: Backend) -> impl Listen {\n    let _ = backend.heard();\n    backend\n}\n\
         fn run() -> Result<i64, Fault> {\n    let mut backend = Backend::open(1)?;\n    backend.listen(2)?;\n    Ok(1)\n}\n\
         match run() { Ok(value) => value + opened(Backend(3)).heard(), Err(_) => 0 }\n",
    );
    let asked = rounds_to_pass(&source, &["app::fallible::Backend", "app::fallible::Fault", "app::fallible::Listen"]);
    assert_eq!(asked.len(), 1, "one round asks for every member, one passes: {asked:?}");
    for member in ["app::fallible::Fault::from", "app::fallible::Backend::listen", "app::fallible::Backend::heard"] {
        assert!(asked[0].iter().any(|path| path == member), "{member} is asked for in the first round: {asked:?}");
    }
}

/// A pass whose resolution misses a path in one module still lowers the
/// units that resolved, for what they miss, so `run`'s members are asked
/// for with `opener`'s import, where they waited a round for the
/// resolution (D1189.1, #2733).
#[test]
fn a_resolution_that_misses_still_asks_for_the_resolved_units_misses() {
    let source = Fixture::crate_with(
        "// rawr\nmod opener;\n\
         use app::fallible::{Backend, Fault, Listen};\n\
         fn run() -> Result<i64, Fault> {\n    let mut backend = Backend::open(1)?;\n    backend.listen(2)?;\n    Ok(1)\n}\n\
         fn main() {\n    let _ = run();\n}\n",
        ("opener.rs", "// rawr\npub fn size(button: &app::widget::Button) -> i64 {\n    button.label\n}\n"),
    );
    let asked = rounds_to_pass(&source, &["app::fallible::Backend", "app::fallible::Fault", "app::fallible::Listen"]);
    assert_eq!(asked.len(), 1, "one round asks for every path and member, one passes: {asked:?}");
    for path in ["app::widget::Button", "app::fallible::Fault::from", "app::fallible::Backend::listen"] {
        assert!(asked[0].iter().any(|asked| asked == path), "{path} is asked for in the first round: {asked:?}");
    }
}

/// A member missed on a type a bare `use` imports, as `Button::new(4)
/// .label` under `use app::widget::Button;`, is asked for at the type's
/// crate path, never at the name the module writes: `Button::label` names
/// no crate, and the request that demands it fails (#2733).
#[test]
fn a_member_of_a_type_a_use_imports_is_asked_for_at_its_crate_path() {
    let source = Fixture::crate_with(
        "// rawr\nmod opener;\n\nfn main() {\n    let _ = opener::size();\n}\n",
        ("opener.rs", "// rawr\nuse app::widget::Button;\n\npub fn size() -> i64 {\n    Button::new(4).label\n}\n"),
    );
    let asked = rounds_to_pass(&source, &["app::fallible::Backend"]);
    let all = asked.iter().flatten().collect::<Vec<_>>();
    assert!(all.iter().all(|path| path.starts_with("app::")), "every path asked for is a crate's: {asked:?}");
    assert!(all.iter().any(|path| path.starts_with("app::widget::Button")), "the type is asked for: {asked:?}");
}

/// What each failing round of `source`'s check asks for, starting from
/// `demand`: each round demands what the last one missed, as a cold check
/// does, till a compile passes. The check takes one round more than it
/// returns.
fn rounds_to_pass(source: &Fixture, demand: &[&str]) -> Vec<Vec<String>> {
    let mut lane = rawr_import::store::test_lane();
    let limits = Limits::standard();
    let native = Native::pinned().expect("the pinned driver toolchain is installed");
    let engine = Engine::new();
    let mut demand = demand.iter().map(|path| (*path).to_owned()).collect::<Vec<_>>();
    let mut asked = Vec::new();
    for _ in 0..4 {
        let paths = demand.iter().map(String::as_str).collect::<Vec<_>>();
        let contract = demand_contract(&mut lane, &source.root, &native, &limits, &paths);
        match rawr_package::Compiler::new(&engine).compile_imported(&contract, snapshot(&engine, &source.source)) {
            Ok(_) => return asked,
            Err(error) => {
                let missed = error.rust_misses().into_iter().map(|(path, ..)| path.to_owned()).collect::<Vec<_>>();
                assert!(!missed.is_empty(), "a failing round misses something: {error}");
                demand.extend(missed.iter().cloned());
                asked.push(missed);
            }
        }
    }
    panic!("the compile passes within four rounds: {asked:?}");
}

fn demand_contract(lane: &mut rawr_import::cargo::Lane, root: &Path, native: &Native, limits: &Limits, demand: &[&str]) -> rawr_import_model::Contract<rawr_import_model::Classified> {
    let environment = Environment::capture()
        .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
        .expect("the fixture environment is sealable");
    let mut builder = Request::builder(root, &root.join("target/rawr/cache"), limits)
        .expect("the limits-bound request builder seals")
        .environment(environment)
        .policy(extract::Policy::manifest().seal())
        .dependency(
            Dependency::path("app", &rust_fixture("demand-api"))
                .and_then(|dependency| dependency.package("demand-api"))
                .expect("the demand fixture selection is exact"),
        );
    for path in demand {
        builder = builder.demand(path.split("::"), rawr_import_model::crate_demand::Level::Selected);
    }
    builder
        .build()
        .expect("the fixture request seals")
        .resolve(lane, native, limits)
        .and_then(|resolution| extract::from_resolution(resolution, lane, native, limits))
        .expect("the demand fixture extracts")
        .classify(&classify::Policy::standard(), limits)
        .expect("the demand fixture classifies")
        .into_value()
}

fn reexport_contract(lane: &mut rawr_import::cargo::Lane, root: &Path, native: &Native, limits: &Limits, demand: &[&str]) -> rawr_import_model::Contract<rawr_import_model::Classified> {
    let environment = Environment::capture()
        .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
        .expect("the fixture environment is sealable");
    let mut builder = Request::builder(root, &root.join("target/rawr/cache"), limits)
        .expect("the limits-bound request builder seals")
        .environment(environment)
        .policy(extract::Policy::manifest().seal())
        .dependency(
            Dependency::path("outer", &rust_fixture("outer-api"))
                .and_then(|dependency| dependency.package("outer-api"))
                .expect("the re-exporting fixture selection is exact"),
        );
    if !demand.is_empty() {
        builder = builder.demand(demand.iter().copied(), rawr_import_model::crate_demand::Level::Selected);
    }
    builder
        .build()
        .expect("the fixture request seals")
        .resolve(lane, native, limits)
        .and_then(|resolution| extract::from_resolution(resolution, lane, native, limits))
        .expect("the re-export fixture extracts")
        .classify(&classify::Policy::standard(), limits)
        .expect("the re-export fixture classifies")
        .into_value()
}

fn extracted_contract(lane: &mut rawr_import::cargo::Lane, root: &Path, native: &Native, limits: &Limits) -> Result<rawr_import_model::Contract<rawr_import_model::Classified>, String> {
    let extraction_limits = Limits::standard();
    request(root, &extraction_limits)
        .resolve(lane, native, &extraction_limits)
        .and_then(|resolution| extract::from_resolution(resolution, lane, native, &extraction_limits))
        .map_err(|error| error.to_string())
        .and_then(|graph| graph.classify(&classify::Policy::standard(), limits).map_err(|error| error.to_string()))
        .map(rawr_import::api::fresh::Fresh::into_value)
}

fn request(root: &Path, limits: &Limits) -> Request {
    let environment = Environment::capture()
        .and_then(|environment| environment.setting("CARGO_NET_OFFLINE", "true"))
        .expect("the fixture environment is sealable");
    Request::builder(root, &root.join("target/rawr/cache"), limits)
        .expect("the limits-bound request builder seals")
        .environment(environment)
        .policy(extract::Policy::manifest().seal())
        .dependency(
            Dependency::path("fixture", &rust_fixture("symbolic-api"))
                .and_then(|dependency| dependency.package("symbolic-api"))
                .expect("the real Rust fixture selection is exact"),
        )
        .dependency(
            Dependency::path("fixture_b", &rust_fixture("symbolic-api"))
                .and_then(|dependency| dependency.package("symbolic-api"))
                .expect("the second Rust fixture alias is exact"),
        )
        .build()
        .expect("the fixture request seals")
}

fn snapshot(engine: &Engine, source: &Path) -> reload::source::Snapshot {
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let target = project::Target::discover(source, &mut answers).expect("fixture target discovers");
    let graph = rawr_package::Graph::load(engine, &target, &mut answers).expect("fixture package graph loads");
    let source = reload::source::Graph::from_package(&graph);
    reload::source::Snapshot::from_graph(&source)
}

fn rust_fixture(name: &str) -> PathBuf {
    fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("importer/tests/fixtures").join(name)).expect("the immutable Rust fixture exists")
}

struct Fixture {
    root: PathBuf,
    source: PathBuf,
}

impl Fixture {
    fn new(source: &str) -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("rawr-p2-symbolic-{}-{id}", std::process::id()));
        fs::create_dir_all(&root).expect("fixture directory creates");
        let root = fs::canonicalize(root).expect("fixture directory is canonical");
        let source_path = root.join("fixture.rs");
        fs::write(&source_path, source).expect("fixture source writes");
        Self { root, source: source_path }
    }

    /// A Cargo crate whose `src/main.rs` is `main` and whose module file
    /// `module.0` beside it is `module.1`, depending on the demand fixture
    /// as `app`.
    fn crate_with(main: &str, (name, module): (&str, &str)) -> Self {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("rawr-p2-symbolic-{}-{id}", std::process::id()));
        fs::create_dir_all(root.join("src")).expect("fixture directory creates");
        let root = fs::canonicalize(root).expect("fixture directory is canonical");
        let manifest = format!(
            "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\napp = {{ package = \"demand-api\", path = {:?} }}\n",
            rust_fixture("demand-api").display().to_string()
        );
        fs::write(root.join("Cargo.toml"), manifest).expect("fixture manifest writes");
        fs::write(root.join("src").join(name), module).expect("fixture module writes");
        let source = root.join("src/main.rs");
        fs::write(&source, main).expect("fixture source writes");
        Self { root, source }
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}
