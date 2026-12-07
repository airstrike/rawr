use super::{Kept, Lent};
use crate::compile::captured::fixtures::compiler;

/// A package at `/kept`: its entry `main` and its module `model`.
fn package(main: &str, model: &str) -> crate::snapshot::Snapshot {
    let root = std::path::Path::new("/kept");
    let entry = root.join("src/main.rs");
    crate::snapshot::Snapshot::new(
        entry.clone(),
        vec![
            (
                root.join("Cargo.toml"),
                "[package]\nname = \"kept\"\nversion = \"0.1.0\"\nedition = \"2024\"\n".into(),
            ),
            (entry, main.into()),
            (root.join("src/model.rs"), model.into()),
        ],
    )
    .unwrap()
}

const MAIN: &str = "// rawr\nmod model;\nmacro_rules! one { () => { 1 } }\n\
    mod inner {\n    pub fn one() -> i64 { one!() }\n}\n\
    fn main() {\n    println!(\"{}\", model::value() + inner::one());\n}\n";

const MODEL: &str = "// rawr\npub fn value() -> i64 { 41 }\n";

/// A runner's load of `saved` after its load of `started`, through one
/// set of parse cells: the graph, whether the kept load patched it, and
/// how many sources it parsed.
fn reloaded(
    started: &crate::snapshot::Snapshot,
    saved: &crate::snapshot::Snapshot,
) -> (String, bool, usize) {
    let engine = compiler();
    let cells = crate::Cells::in_memory();
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let carried = crate::crate_source::Carried::default();
    let (_, kept) = Kept::load(
        None,
        started,
        Lent {
            engine: &engine,
            cells: &cells,
            answers: &mut answers,
            carried: &carried,
        },
    )
    .unwrap();
    let before = cells.counts().parsed;
    let patched = kept
        .patched(saved, &engine, &crate::Cells::in_memory())
        .is_some();
    let (graph, _) = Kept::load(
        Some(&kept),
        saved,
        Lent {
            engine: &engine,
            cells: &cells,
            answers: &mut answers,
            carried: &carried,
        },
    )
    .unwrap();
    (
        format!("{graph:?}"),
        patched,
        cells.counts().parsed - before,
    )
}

/// The graph a fresh load of `snapshot` makes.
fn fresh(snapshot: &crate::snapshot::Snapshot) -> String {
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let graph = crate::Graph::load_snapshot(&compiler(), snapshot, &mut answers).unwrap();
    format!("{graph:?}")
}

/// A save that changes one module's body patches the kept graph: it
/// parses that file alone and loads the graph a fresh load makes.
#[test]
fn a_save_reparses_only_the_changed_file_and_loads_as_fresh() {
    let saved = package(MAIN, "// rawr\npub fn value() -> i64 {\n    42\n}\n");
    let (graph, patched, parsed) = reloaded(&package(MAIN, MODEL), &saved);
    assert!(patched, "a body edit patches the kept graph");
    assert_eq!(parsed, 1, "the save parses the saved file alone");
    assert_eq!(graph, fresh(&saved));
}

/// A save to a file whose inline module's text moves, a line added above
/// it, patches the file and the inline module from its new place.
#[test]
fn a_save_moving_an_inline_module_patches_it_as_fresh() {
    let main = MAIN.replace("mod model;\n", "mod model;\n\nconst ZERO: i64 = 0;\n");
    let saved = package(&main, MODEL);
    let (graph, patched, _) = reloaded(&package(MAIN, MODEL), &saved);
    assert!(
        patched,
        "an edit that keeps the modules patches the kept graph"
    );
    assert_eq!(graph, fresh(&saved));
}

/// A save that declares another module, or changes a macro a module
/// inherits, loads the snapshot again, as fresh.
#[test]
fn a_save_that_changes_the_modules_loads_again_as_fresh() {
    let declared = package(
        &MAIN.replace(
            "mod model;\n",
            "mod model;\nmod more {\n    pub fn two() -> i64 { 2 }\n}\n",
        ),
        MODEL,
    );
    let inherited = package(&MAIN.replace("{ 1 }", "{ 2 }"), MODEL);
    for saved in [declared, inherited] {
        let (graph, patched, _) = reloaded(&package(MAIN, MODEL), &saved);
        assert!(!patched, "the modules changed");
        assert_eq!(graph, fresh(&saved));
    }
}
