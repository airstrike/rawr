//! A runner's reveal reuses what an earlier reveal read of each body whose
//! text and reads are as they were (#1755): what it reuses is what a fresh
//! reveal reads.

use crate::compile::captured::fixtures::compiler;
use rawr_runtime::{host, Engine};

/// The package: a screen whose struct has a private field, a widget
/// module that names a `State` of its own, as an iced app's modules do,
/// and a reader module whose function takes the screen's `State`, which
/// its lowering checks against the struct's schema where the call enters
/// (`validate_parameters`), and which it clones, formats, passes to native
/// code and binds in a pattern, each of which holds the schema too.
fn snapshot(screen: &str) -> crate::snapshot::Snapshot {
    package(screen, None)
}

/// The package of `snapshot`, with one more module, `added`, declared
/// first in the root when there is one, which the loader places before
/// the others.
fn package(screen: &str, added: Option<&str>) -> crate::snapshot::Snapshot {
    let root = std::path::Path::new("/reveal-fixture");
    let entry = root.join("src/main.rs");
    let widget = "// rawr\npub struct State { pub count: i64 }\n\
        pub fn shown<T: Clone>(value: T) -> T { native::echo(value) }\n\
        pub fn count(state: &State) -> i64 { shown(state.count) }\n";
    let reader = "// rawr\nuse crate::screen;\n\
        pub fn read(state: &screen::State) -> i64 {\n\
        let seen = native::echo(state.clone());\n\
        let text = format!(\"{seen:?}\");\n\
        match Some(seen) { Some(held) => held.ticks() + state.count + text.len() as i64, None => 0 }\n\
        }\n";
    let main = "// rawr\nmod reader;\nmod screen;\nmod widget;\n\
        pub fn main() { let mut state = screen::State::new(); state.tick(); \
        reader::read(&state); widget::count(&widget::State { count: 1 }); }\n";
    let main = match added {
        Some(_) => main.replacen("mod reader;", "mod added;\nmod reader;", 1),
        None => main.to_owned(),
    };
    let added = added.map(|text| (root.join("src/added.rs"), text.into()));
    crate::snapshot::Snapshot::new(
        entry.clone(),
        added
            .into_iter()
            .chain([
            (
                root.join("Cargo.toml"),
                "[package]\nname = \"reveal\"\n[dependencies]\nnative = { path = \"native\" }\n"
                    .into(),
            ),
            (entry, main.into()),
            (root.join("src/screen.rs"), screen.into()),
            (root.join("src/widget.rs"), widget.into()),
            (root.join("src/reader.rs"), reader.into()),
            ])
            .collect(),
    )
    .unwrap()
}

const SCREEN: &str =
    "// rawr\n#[derive(Clone, Debug)]\npub struct State { pub count: i64, ticks: i64 }\n\
    impl State {\n\
    pub fn new() -> Self { Self { count: 0, ticks: 0 } }\n\
    pub fn tick(&mut self) { self.ticks = crate::widget::shown(self.ticks + 1); }\n\
    pub fn ticks(&self) -> i64 { self.ticks }\n\
    }\n";

/// What `engine`'s reveal of `snapshot`'s program finds, lent `kept`: the
/// instances and the items and methods it gives the program.
fn revealed(
    engine: &Engine,
    kept: Option<&mut rawr_lower::Lowerings>,
    snapshot: &crate::snapshot::Snapshot,
) -> String {
    let mut allocation = host::TestImportAllocation::default();
    let graph = crate::Graph::load_snapshot(
        engine,
        snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let native = graph.native_capture(&mut allocation).unwrap();
    let program =
        crate::resolution::resolve_captured(graph, engine.host_registry(), native).unwrap();
    rawr_lower::fixtures::revealed(engine, program, &mut allocation, kept)
}

/// A save that adds a private field to the screen's `State` and edits one
/// body: the keeping compiler's reveal, which reuses what it read of the
/// widget's bodies, finds what a fresh compiler's finds.
#[test]
fn a_reveal_that_reuses_unchanged_bodies_finds_what_a_fresh_one_does() {
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    assert_eq!(
        revealed(&engine, Some(&mut kept), &snapshot(SCREEN)),
        revealed(&compiler(), None, &snapshot(SCREEN))
    );
    let saved = SCREEN
        .replace("ticks: i64 }", "ticks: i64, held: u32 }")
        .replace("ticks: 0 }", "ticks: 0, held: 0 }")
        .replace("self.ticks + 1", "self.ticks + 2");
    assert_eq!(
        revealed(&engine, Some(&mut kept), &snapshot(&saved)),
        revealed(&compiler(), None, &snapshot(&saved))
    );
    // And back, as a restore saves the text it had.
    assert_eq!(
        revealed(&engine, Some(&mut kept), &snapshot(SCREEN)),
        revealed(&compiler(), None, &snapshot(SCREEN))
    );
}

/// A save that edits one body of the screen, growing it by a line, keeps
/// the readings of the screen's other bodies, read where they now are: the
/// keeping compiler's reveal finds what a fresh compiler's finds (D1167.2,
/// Phase 15, #2698).
#[test]
fn a_reveal_after_an_edit_to_one_item_finds_what_a_fresh_one_does() {
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    assert_eq!(
        revealed(&engine, Some(&mut kept), &snapshot(SCREEN)),
        revealed(&compiler(), None, &snapshot(SCREEN))
    );
    let saved = SCREEN.replace(
        "pub fn new() -> Self { Self { count: 0, ticks: 0 } }",
        "pub fn new() -> Self {\n    let ticks = 0;\n    Self { count: 0, ticks }\n}",
    );
    assert_eq!(
        revealed(&engine, Some(&mut kept), &snapshot(&saved)),
        revealed(&compiler(), None, &snapshot(&saved))
    );
}

/// The screen of `SCREEN`, whose `show` passes `value` to the widget's
/// generic `shown`, compiled per instance.
fn showing(value: &str) -> String {
    SCREEN.replace(
        "pub fn ticks(&self)",
        &format!(
            "pub fn show(&self) -> i64 {{ crate::widget::shown({value}); 0 }}\npub fn ticks(&self)"
        ),
    )
}

/// A save that changes only a literal in one body replays the last
/// reveal: the body's reading finds the calls, the instances and the
/// native uses it found, so no other body is read (#2698). It finds what
/// a fresh compiler's reveal finds, and a save back replays too.
#[test]
fn a_save_that_changes_a_literal_in_one_body_replays_the_last_reveal() {
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    assert_eq!(
        revealed(&engine, Some(&mut kept), &snapshot(SCREEN)),
        revealed(&compiler(), None, &snapshot(SCREEN))
    );
    assert_eq!(
        kept.revealing(),
        Some(&rawr_lower::Revealing::Read {
            first: "nothing kept of an earlier reveal"
        })
    );
    let saved = SCREEN.replace("self.ticks + 1", "self.ticks + 2");
    assert_eq!(
        revealed(&engine, Some(&mut kept), &snapshot(&saved)),
        revealed(&compiler(), None, &snapshot(&saved))
    );
    assert_eq!(kept.revealing(), Some(&rawr_lower::Revealing::Replayed));
    assert_eq!(
        revealed(&engine, Some(&mut kept), &snapshot(SCREEN)),
        revealed(&compiler(), None, &snapshot(SCREEN))
    );
    assert_eq!(kept.revealing(), Some(&rawr_lower::Revealing::Replayed));
}

/// A save whose edit to one body changes the type a call gives a generic
/// compiled per instance reads its bodies again, from that reading: it
/// finds what a fresh compiler's reveal finds, the new instance with it
/// (#2698).
#[test]
fn a_save_that_changes_a_calls_type_argument_reveals_again() {
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    let first = snapshot(&showing("1i64"));
    assert_eq!(
        revealed(&engine, Some(&mut kept), &first),
        revealed(&compiler(), None, &first)
    );
    let saved = snapshot(&showing("1u32"));
    let fresh = revealed(&compiler(), None, &saved);
    assert!(fresh.contains("u32"), "{fresh}");
    assert_eq!(revealed(&engine, Some(&mut kept), &saved), fresh);
    assert_eq!(
        kept.revealing(),
        Some(&rawr_lower::Revealing::Read {
            first: "an edited body's reading"
        })
    );
}

/// What the lowering of the source whose path ends with `file` and its
/// bodies' reveal read of `snapshot`'s program.
fn reads(snapshot: &crate::snapshot::Snapshot, file: &str) -> ([u8; 32], [u8; 32]) {
    let engine = compiler();
    let mut allocation = host::TestImportAllocation::default();
    let graph = crate::Graph::load_snapshot(
        &engine,
        snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let native = graph.native_capture(&mut allocation).unwrap();
    let program =
        crate::resolution::resolve_captured(graph, engine.host_registry(), native).unwrap();
    rawr_lower::fixtures::reads(&engine, &program, file)
}

/// The widget names a `State` of its own, alone, so it never reaches the
/// screen's (#1886): a field the screen's `State` gains, private or
/// public, keeps what the widget's lowering and its bodies' reveal read.
/// The root names the screen's through `screen::`, and the reader through
/// its import, and neither sees its private fields: a private field of a
/// plain type keeps what each lowering reads, which renews the struct's
/// schema where it holds it (#1885), and a public one changes it.
#[test]
fn a_field_of_another_module_s_state_keeps_what_a_module_with_its_own_reads() {
    let private = SCREEN
        .replace("ticks: i64 }", "ticks: i64, held: u32 }")
        .replace("ticks: 0 }", "ticks: 0, held: 0 }");
    let public = SCREEN
        .replace("ticks: i64 }", "ticks: i64, pub held: u32 }")
        .replace("ticks: 0 }", "ticks: 0, held: 0 }");
    let widget = reads(&snapshot(SCREEN), "widget.rs");
    assert_eq!(reads(&snapshot(&private), "widget.rs"), widget);
    assert_eq!(reads(&snapshot(&public), "widget.rs"), widget);
    for file in ["main.rs", "reader.rs"] {
        let read = reads(&snapshot(SCREEN), file);
        assert_eq!(reads(&snapshot(&private), file), read, "{file}");
        assert_ne!(reads(&snapshot(&public), file).0, read.0, "{file}");
    }
}

/// A private field whose type a lowering asks about, a cell's, which makes
/// the struct hold one, or a reference's, which a borrow's check reads,
/// changes what another module's lowering reads (#1885).
#[test]
fn a_private_field_a_lowering_asks_about_changes_what_another_module_reads() {
    let reader = reads(&snapshot(SCREEN), "reader.rs").0;
    let cell = SCREEN
        .replace("ticks: i64 }", "ticks: i64, held: std::cell::Cell<u32> }")
        .replace("ticks: 0 }", "ticks: 0, held: std::cell::Cell::new(0) }");
    assert_ne!(reads(&snapshot(&cell), "reader.rs").0, reader);
    let referent = SCREEN
        .replace("ticks: i64 }", "ticks: i64, held: &'static str }")
        .replace("ticks: 0 }", "ticks: 0, held: \"\" }");
    assert_ne!(reads(&snapshot(&referent), "reader.rs").0, reader);
}

/// A program whose module `w` calls `row` of another, `v`, through a path
/// from `crate`, and whose root declares a `row` of its own, `root`, and
/// the type `Message`. `demand_reads` holds `v` and `w` as crate-source
/// modules, as the program holds a crate's modules of generic items.
fn opened_snapshot(root: &str) -> crate::snapshot::Snapshot {
    let directory = std::path::Path::new("/opened-fixture");
    let entry = directory.join("src/main.rs");
    let main = format!(
        "// rawr\nmod v;\nmod w;\n#[derive(Clone)] pub struct Message;\n{root}\n\
         pub fn main() {{ let _ = w::shown(Message); let _ = row(); }}\n"
    );
    crate::snapshot::Snapshot::new(
        entry.clone(),
        vec![
            (
                directory.join("Cargo.toml"),
                "[package]\nname = \"opened\"\n".into(),
            ),
            (entry, main.into()),
            (
                directory.join("src/v.rs"),
                "// rawr\npub fn row() -> i64 { 2 }\n".into(),
            ),
            (
                directory.join("src/w.rs"),
                "// rawr\npub fn shown<T: Clone>(value: T) -> i64 \
                 { let _ = value.clone(); crate::v::row() }\n"
                    .into(),
            ),
        ],
    )
    .unwrap()
}

/// What `w`'s results read of `snapshot`'s program, its modules `v` and
/// `w` held as crate-source modules.
fn demand_reads(snapshot: &crate::snapshot::Snapshot) -> rawr_lower::fixtures::Reads {
    let engine = compiler();
    let mut allocation = host::TestImportAllocation::default();
    let graph = crate::Graph::load_snapshot(
        &engine,
        snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let native = graph.native_capture(&mut allocation).unwrap();
    let program =
        crate::resolution::resolve_captured(graph, engine.host_registry(), native).unwrap();
    rawr_lower::fixtures::demand_reads(&engine, program)
}

/// A save that changes a declaration of the program's own, a `row` as a
/// `use` of iced's `row` is, keeps what a crate-source module's demand
/// reads, its bodies' reveal and its lowering read, though the module's
/// path from `crate` may lead to the program's `row` too: a crate's text
/// names its own modules alone (D1166.3, D1167.2, #2698). What a demand
/// read reads of the program's `Message`, among its fixed types, is kept
/// too, and a change to `Message` changes it.
#[test]
fn a_demand_read_keeps_what_it_reads_across_a_save_to_the_programs_other_declarations() {
    let first = demand_reads(&opened_snapshot("pub fn row() -> i64 { 1 }"));
    assert!(first.message.is_some(), "Message is a program type");
    let saved = demand_reads(&opened_snapshot("pub fn row() -> i32 { 1 }"));
    assert_eq!(saved, first);
    let message = demand_reads(&opened_snapshot(
        "pub fn row() -> i64 { 1 }\nimpl Message { pub fn new() -> Self { Self } }",
    ));
    assert_ne!(
        message.message, first.message,
        "an impl of Message changes what it reads of it"
    );
}

/// A save that edits the program's `use` of a name a crate-source
/// module's text names too, `row`, as row's `use iced::widget::{row}`
/// does, keeps what the module's readings, demand reads and lowering read
/// (D1167.2, #2698).
#[test]
fn a_crate_source_reading_keeps_what_it_reads_across_a_save_to_a_use_of_its_name() {
    let first = demand_reads(&opened_snapshot("use v::row;"));
    let saved = demand_reads(&opened_snapshot("use crate::v::{row};"));
    assert_eq!(saved, first);
}

/// What `engine` lowers `snapshot`'s program to, lent `cache`.
fn lowered(
    engine: &Engine,
    cache: Option<&mut crate::import::resident::Cache>,
    snapshot: &crate::snapshot::Snapshot,
) -> String {
    let output = crate::compile::captured::Output::transform_plain(
        crate::Compiler::new(engine),
        snapshot,
        &mut host::TestImportAllocation::default(),
        cache,
    )
    .unwrap_or_else(|_| panic!("the fixture compiles"));
    let (_, mut ast) = output.candidate.with_top_level();
    let lowered = format!("{ast:?}");
    // The schemas a body's patterns check, which their `Debug` leaves out.
    let mut schemas = Vec::new();
    ast.for_each_fn_def_mut(|function| {
        schemas.push(rawr_runtime::program::schema::symbol_id(&function.body));
    });
    format!("{lowered}\n{schemas:?}")
}

/// A save that adds a private field to the screen's `State`, which the
/// widget's own `State` shares a name with: the keeping compiler, which
/// reuses the widget's lowering and the reader's, each op and pattern of
/// the reader's renewed with the struct's new schema (#1885), lowers the
/// program to what a fresh compiler does, and so after a save back. A
/// reader lowering reused with the old schema would name its check, its
/// clone, its native call and its pattern by it.
#[test]
fn a_compile_that_reuses_another_state_s_module_lowers_what_a_fresh_one_does() {
    let engine = compiler();
    let mut cache = crate::import::resident::Cache::new();
    assert_eq!(
        lowered(&engine, Some(&mut cache), &snapshot(SCREEN)),
        lowered(&compiler(), None, &snapshot(SCREEN))
    );
    let saved = SCREEN
        .replace("ticks: i64 }", "ticks: i64, held: u32 }")
        .replace("ticks: 0 }", "ticks: 0, held: 0 }");
    assert_eq!(
        lowered(&engine, Some(&mut cache), &snapshot(&saved)),
        lowered(&compiler(), None, &snapshot(&saved))
    );
    assert_eq!(
        lowered(&engine, Some(&mut cache), &snapshot(SCREEN)),
        lowered(&compiler(), None, &snapshot(SCREEN))
    );
}

/// The fixture with `extra` at the end of `main`'s body.
fn snapshot_calling(extra: &str) -> crate::snapshot::Snapshot {
    let main = format!(
        "// rawr\nmod reader;\nmod screen;\nmod widget;\n\
        pub fn main() {{ let mut state = screen::State::new(); state.tick(); \
        reader::read(&state); widget::count(&widget::State {{ count: 1 }}); {extra} }}\n"
    );
    snapshot(SCREEN)
        .with_file("/reveal-fixture/src/main.rs".into(), main.into())
        .unwrap()
}

/// The instances `engine`'s reveal of `snapshot`'s program has, lent
/// `kept`, each instance's name by its template's and its types' names.
fn instances(
    engine: &Engine,
    kept: Option<&mut rawr_lower::Lowerings>,
    snapshot: &crate::snapshot::Snapshot,
) -> std::collections::BTreeMap<(String, Vec<String>), String> {
    let mut allocation = host::TestImportAllocation::default();
    let graph = crate::Graph::load_snapshot(
        engine,
        snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let native = graph.native_capture(&mut allocation).unwrap();
    let program =
        crate::resolution::resolve_captured(graph, engine.host_registry(), native).unwrap();
    rawr_lower::fixtures::instances(engine, program, &mut allocation, kept)
}

/// An instance is named by its template and its types, never by the order
/// a generation adds it in (D1141.3, D1165.1): `shown` at `i64` has one
/// name whether or not the generation also makes `shown` at `bool` first.
#[test]
fn an_instance_has_one_name_in_every_generation() {
    let both = instances(&compiler(), None, &snapshot_calling("widget::shown(true);"));
    let one = instances(&compiler(), None, &snapshot_calling(""));
    let shown = |instances: &std::collections::BTreeMap<(String, Vec<String>), String>,
                 ty: &str| {
        instances
            .iter()
            .find(|((template, names), _)| template == "shown" && names == &[ty.to_owned()])
            .map(|(_, name)| name.clone())
    };
    assert!(shown(&both, "bool").is_some(), "{both:?}");
    assert!(shown(&one, "bool").is_none(), "{one:?}");
    assert_eq!(shown(&both, "i64"), shown(&one, "i64"), "{both:?}\n{one:?}");
    assert!(shown(&one, "i64").is_some(), "{one:?}");
}

/// A runner carries the instances its earlier successful compiles added
/// (D1165.1): after a save stops calling `shown` at `bool`, the keeping
/// compiler's generation still has that instance, by the name the earlier
/// generation gave it, while a fresh compiler's has none.
#[test]
fn a_runner_carries_the_instances_its_earlier_compiles_added() {
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    let before = instances(
        &engine,
        Some(&mut kept),
        &snapshot_calling("widget::shown(true);"),
    );
    kept.carry();
    let saved = snapshot_calling("");
    let after = instances(&engine, Some(&mut kept), &saved);
    let bool_instance = |instances: &std::collections::BTreeMap<(String, Vec<String>), String>| {
        instances
            .get(&("shown".to_owned(), vec!["bool".to_owned()]))
            .cloned()
    };
    assert!(bool_instance(&before).is_some(), "{before:?}");
    assert_eq!(bool_instance(&after), bool_instance(&before), "{after:?}");
    assert_eq!(bool_instance(&instances(&compiler(), None, &saved)), None);
}

/// The crate operations `snapshot`'s program registers, compiled by
/// `engine` lent `cache`: the names of its native calls' ops.
fn crate_ops(
    engine: &Engine,
    cache: &mut crate::import::resident::Cache,
    snapshot: &crate::snapshot::Snapshot,
) -> std::collections::BTreeSet<String> {
    let output = crate::compile::captured::Output::transform_plain(
        crate::Compiler::new(engine),
        snapshot,
        &mut host::TestImportAllocation::default(),
        Some(cache),
    )
    .unwrap_or_else(|_| panic!("the fixture compiles"));
    let (_, ast) = output.candidate.with_top_level();
    ast.shared_support()
        .iter_fn()
        .map(|(_, metadata)| metadata.name.to_string())
        .filter(|name| name.starts_with("\0rawr.intrinsic."))
        .collect()
}

/// A crate operation one generation registered stays callable in the next
/// one, which no longer uses it, in a runner that carries it (D1165.1): a
/// value a native holder keeps may still call it, as a held container's
/// class calls `container::rounded_box`.
#[test]
fn an_op_one_generation_registered_stays_callable_in_the_next() {
    let engine = compiler();
    let mut cache = crate::import::resident::Cache::new();
    let before = crate_ops(
        &engine,
        &mut cache,
        &snapshot_calling("native::echo(true);"),
    );
    cache.carry();
    let saved = snapshot_calling("");
    let fresh = crate_ops(
        &compiler(),
        &mut crate::import::resident::Cache::new(),
        &saved,
    );
    let gone = before.difference(&fresh).collect::<Vec<_>>();
    assert!(!gone.is_empty(), "{before:?}\n{fresh:?}");
    let after = crate_ops(&engine, &mut cache, &saved);
    assert!(before.is_subset(&after), "{before:?}\n{after:?}");
}

/// The fixture with a widget template whose body calls another template,
/// `twice` calling `shown`, which `main` calls at `bool`: a round adds
/// `twice` at `bool`, and the next round the `shown` at `bool` its body
/// calls.
fn two_rounds() -> crate::snapshot::Snapshot {
    twice_calling("widget::twice(true);")
}

/// The fixture of `two_rounds`, whose `main` ends with `extra`.
fn twice_calling(extra: &str) -> crate::snapshot::Snapshot {
    let widget = "// rawr\npub struct State { pub count: i64 }\n\
        pub fn shown<T: Clone>(value: T) -> T { native::echo(value) }\n\
        pub fn twice<T: Clone>(value: T) -> T { shown(value.clone()) }\n\
        pub fn count(state: &State) -> i64 { shown(state.count) }\n";
    snapshot_calling(extra)
        .with_file("/reveal-fixture/src/widget.rs".into(), widget.into())
        .unwrap()
}

/// The steps `engine`'s lowering of `snapshot`'s program takes, by name.
fn lowering_steps(engine: &Engine, snapshot: &crate::snapshot::Snapshot) -> Vec<&'static str> {
    let mut allocation = host::TestImportAllocation::default();
    let graph = crate::Graph::load_snapshot(
        engine,
        snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let native = graph.native_capture(&mut allocation).unwrap();
    let program =
        crate::resolution::resolve_captured(graph, engine.host_registry(), native).unwrap();
    let collect = rawr_resolve::steps::Collect::begin("lower");
    crate::program::Executable::from_package_with_uses(
        engine,
        (None, None, None),
        program,
        &mut allocation,
        None,
        rawr_runtime::OptimizationLevel::None,
    )
    .unwrap_or_else(|_| panic!("the fixture lowers"));
    let steps = rawr_resolve::steps::named();
    drop(collect);
    steps
}

/// A compile builds its models once and extends them as its reveal's
/// rounds add instances (#2698): on a program that
/// takes two rounds, it reveals and lowers what a compile that builds
/// them again at each round and pass does, fresh and in a runner that
/// keeps its lowerings, and its steps build the models once.
#[test]
fn a_compile_that_extends_its_models_lowers_what_one_that_rebuilds_them_does() {
    let snapshot = two_rounds();
    let found = instances(&compiler(), None, &snapshot);
    for template in ["twice", "shown"] {
        assert!(
            found.contains_key(&(template.to_owned(), vec!["bool".to_owned()])),
            "{template} at bool: {found:?}"
        );
    }
    assert_eq!(
        revealed(&compiler(), None, &snapshot),
        rawr_lower::fixtures::rebuilt(|| revealed(&compiler(), None, &snapshot))
    );
    let rebuilt = rawr_lower::fixtures::rebuilt(|| lowered(&compiler(), None, &snapshot));
    assert_eq!(lowered(&compiler(), None, &snapshot), rebuilt);
    let steps = lowering_steps(&compiler(), &snapshot);
    let models = steps
        .iter()
        .filter(|step| step.contains("models") || step.contains("runtime model"))
        .collect::<Vec<_>>();
    assert_eq!(models, [&"reveal › models and interface"], "{steps:?}");
    let engine = compiler();
    let mut cache = crate::import::resident::Cache::new();
    assert_eq!(lowered(&engine, Some(&mut cache), &snapshot), rebuilt);
    cache.carry();
    assert_eq!(lowered(&engine, Some(&mut cache), &snapshot), rebuilt);
}

/// A compile keeps what its interface read across its reveal's rounds
/// and passes, and finishes each round's from it with the calls and the
/// instances the rounds add (#2698): on a program that takes two rounds,
/// the interface it finishes at the end equals one built fresh, and it
/// lowers what a compile that builds each interface again does.
#[test]
fn an_interface_finished_from_what_the_rounds_kept_equals_a_fresh_one() {
    let snapshot = two_rounds();
    let engine = compiler();
    let mut allocation = host::TestImportAllocation::default();
    let graph = crate::Graph::load_snapshot(
        &engine,
        &snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let native = graph.native_capture(&mut allocation).unwrap();
    let program =
        crate::resolution::resolve_captured(graph, engine.host_registry(), native).unwrap();
    let mut kept = rawr_lower::Lowerings::new();
    let (reused, fresh) =
        rawr_lower::fixtures::interfaces(&engine, program, &mut allocation, &mut kept);
    assert_eq!(reused, fresh);
    let rebuilt = rawr_lower::fixtures::rebuilt(|| {
        lowered(
            &compiler(),
            Some(&mut crate::import::resident::Cache::new()),
            &snapshot,
        )
    });
    assert_eq!(
        lowered(
            &compiler(),
            Some(&mut crate::import::resident::Cache::new()),
            &snapshot
        ),
        rebuilt
    );
}

/// How a runner that compiled `first` reveals `saved` after it carries
/// what that compile added, when it `carries` (#2698): it lowers `saved`
/// to what an independent runner does, which compiled `first`, carried
/// as much and keeps no reveal to replay.
fn saved_after(
    (first, saved): (&crate::snapshot::Snapshot, &crate::snapshot::Snapshot),
    carries: bool,
) -> Option<rawr_lower::Revealing> {
    let engine = compiler();
    let mut cache = crate::import::resident::Cache::new();
    lowered(&engine, Some(&mut cache), first);
    if carries {
        cache.carry();
        assert!(!cache.lowerings().carried().is_empty());
    } else {
        assert!(cache.lowerings().carried().is_empty());
    }
    let kept = lowered(&engine, Some(&mut cache), saved);
    let revealing = cache.lowerings().revealing().cloned();
    let other = compiler();
    let mut independent = crate::import::resident::Cache::new();
    lowered(&other, Some(&mut independent), first);
    if carries {
        independent.carry();
    }
    assert_eq!(
        independent.lowerings().carried(),
        cache.lowerings().carried()
    );
    independent.lowerings().forget_reveal();
    let fresh = lowered(&other, Some(&mut independent), saved);
    assert_eq!(
        independent.lowerings().revealing(),
        Some(&rawr_lower::Revealing::Read {
            first: "nothing kept of an earlier reveal"
        })
    );
    assert_eq!(kept, fresh);
    revealing
}

/// A save right after a compile that grew the carried instances replays
/// that compile's reveal (#2698): its first round's own calls add each
/// instance the runner carries since, so the round adds what it added
/// then, and the save lowers what an independent runner does.
#[test]
fn a_save_after_a_carry_replays_the_reveal_that_grew_it() {
    let revealing = saved_after(
        (
            &twice_calling("widget::shown(20u8);"),
            &twice_calling("widget::shown(40u8);"),
        ),
        true,
    );
    assert_eq!(revealing, Some(rawr_lower::Revealing::Replayed));
}

/// A carried instance the last reveal found only in a later round, as
/// `Tree::diff`'s `Self::new` is, joins the next save's first round: the
/// replay ends there, and the save lowers what an independent runner that
/// carries the same does (#2698).
#[test]
fn a_carried_instance_found_in_a_later_round_ends_the_replay() {
    let revealing = saved_after(
        (
            &twice_calling("widget::twice(20u8);"),
            &twice_calling("widget::twice(40u8);"),
        ),
        true,
    );
    assert_eq!(
        revealing,
        Some(rawr_lower::Revealing::Read {
            first: "a carried instance the last reveal didn't carry"
        })
    );
}

/// A save that makes a line of one body longer or shorter, within the
/// body, replays the last reveal (#2698): the body's reading, read again,
/// finds what it found then where the edit put it. It lowers what an
/// independent runner and a fresh compiler do.
#[test]
fn a_save_that_changes_a_lines_length_in_one_body_replays_the_last_reveal() {
    let saved = twice_calling("widget::shown(5u8);\n");
    let revealing = saved_after((&twice_calling("widget::shown(20u8);\n"), &saved), true);
    assert_eq!(revealing, Some(rawr_lower::Revealing::Replayed));
    let engine = compiler();
    let mut cache = crate::import::resident::Cache::new();
    lowered(
        &engine,
        Some(&mut cache),
        &twice_calling("widget::shown(20u8);\n"),
    );
    assert_eq!(
        lowered(&engine, Some(&mut cache), &saved),
        lowered(&compiler(), None, &saved)
    );
    assert_eq!(
        cache.lowerings().revealing(),
        Some(&rawr_lower::Revealing::Replayed)
    );
}

/// A compile whose coverage a runner refuses carries nothing (D1165.1):
/// the next save reveals against the instances the runner carried, as the
/// refused compile did, and replays it.
#[test]
fn a_compile_never_carried_leaves_the_carry_as_it_was() {
    let revealing = saved_after(
        (
            &twice_calling("widget::twice(20u8);"),
            &twice_calling("widget::twice(40u8);"),
        ),
        false,
    );
    assert_eq!(revealing, Some(rawr_lower::Revealing::Replayed));
}

/// What each source's kept results read of `snapshot`'s program.
fn keys(snapshot: &crate::snapshot::Snapshot) -> rawr_lower::fixtures::Keys {
    let engine = compiler();
    let mut allocation = host::TestImportAllocation::default();
    let graph = crate::Graph::load_snapshot(
        &engine,
        snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let native = graph.native_capture(&mut allocation).unwrap();
    let program =
        crate::resolution::resolve_captured(graph, engine.host_registry(), native).unwrap();
    rawr_lower::fixtures::Keys::of(&engine, &program)
}

/// A module opened before the others moves each one's place in the
/// program, not what any reads: each source but the root, whose text
/// declares the module, keeps what its lowering, its bodies' readings
/// and its templates' demand reads read (D1167.3, D1167.4, #2698).
#[test]
fn a_module_opened_before_the_others_keeps_what_each_other_source_reads() {
    let added = "// rawr\npub fn helper() -> i64 { 3 }\n";
    let changed = keys(&snapshot(SCREEN)).changed(&keys(&package(SCREEN, Some(added))));
    let changed = changed
        .into_iter()
        .filter(|(identity, _)| !identity.ends_with("main.rs"))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert!(changed.is_empty(), "{changed:#?}");
}

/// A module opened before the others whose items name a std trait no
/// other source names, as a growth round's crate module does, keeps what
/// each other source reads: the program's std traits are each a
/// declaration a source reaches by its names, not what every source
/// reads (#2698).
#[test]
fn a_module_naming_another_std_trait_keeps_what_each_other_source_reads() {
    let added = "// rawr\npub struct Added { pub count: i64 }\n\
        impl From<i64> for Added { fn from(count: i64) -> Self { Self { count } } }\n";
    let changed = keys(&snapshot(SCREEN)).changed(&keys(&package(SCREEN, Some(added))));
    let changed = changed
        .into_iter()
        .filter(|(identity, _)| !identity.ends_with("main.rs"))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert!(changed.is_empty(), "{changed:#?}");
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    for snapshot in [
        snapshot(SCREEN),
        package(SCREEN, Some(added)),
        snapshot(SCREEN),
    ] {
        assert_eq!(
            revealed(&engine, Some(&mut kept), &snapshot),
            revealed(&compiler(), None, &snapshot)
        );
    }
}

/// A module opened before the others whose impl is of a type parameter,
/// as a growth round's crate module's blanket impl of `Widget` is, keeps
/// what each other source reads: such an impl is reached by its trait's
/// name and what it declares, not by every source (#2698). A runner that
/// keeps its readings across it finds what a fresh one does.
#[test]
fn a_module_with_an_impl_of_a_type_parameter_keeps_what_each_other_source_reads() {
    let added = "// rawr\npub trait Tinted { fn tinted(&self) -> i64 { 1 } }\n\
        impl<T: Clone> Tinted for T {}\n";
    let changed = keys(&snapshot(SCREEN)).changed(&keys(&package(SCREEN, Some(added))));
    let changed = changed
        .into_iter()
        .filter(|(identity, _)| !identity.ends_with("main.rs"))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert!(changed.is_empty(), "{changed:#?}");
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    for snapshot in [
        snapshot(SCREEN),
        package(SCREEN, Some(added)),
        snapshot(SCREEN),
    ] {
        assert_eq!(
            revealed(&engine, Some(&mut kept), &snapshot),
            revealed(&compiler(), None, &snapshot)
        );
    }
}

/// A module opened before the others whose `use` is a glob that binds no
/// name, as the `use registry::*;` a growth round's made crate module ends
/// with, keeps what each other source reads: such a `use` is its own
/// module's, which only that module's readings read, not what every source
/// reads (#2698). A runner that keeps its lowerings across it lowers what a
/// fresh one does.
#[test]
fn a_module_with_a_glob_that_binds_no_name_keeps_what_each_other_source_reads() {
    let added = "// rawr\npub mod hollow {}\nuse hollow::*;\n\
        pub fn added() -> i64 { crate::widget::count(&crate::widget::State { count: 2 }) }\n";
    let changed = keys(&snapshot(SCREEN)).changed(&keys(&package(SCREEN, Some(added))));
    let changed = changed
        .into_iter()
        .filter(|(identity, _)| !identity.ends_with("main.rs"))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert!(changed.is_empty(), "{changed:#?}");
    let engine = compiler();
    let mut cache = crate::import::resident::Cache::new();
    for snapshot in [
        snapshot(SCREEN),
        package(SCREEN, Some(added)),
        snapshot(SCREEN),
    ] {
        assert_eq!(
            lowered(&engine, Some(&mut cache), &snapshot),
            lowered(&compiler(), None, &snapshot)
        );
    }
}

/// A module opened before the others that implements std traits rawr's
/// runtime runs, `Default` and `Iterator`, which no other source names,
/// keeps what each other source's keys read: whether the runtime runs a
/// std trait is a read of the results that ask it (`Read::StdTrait`),
/// not the compiler's options. A runner that keeps its lowerings across
/// it lowers what a fresh one does (#2698).
#[test]
fn a_module_implementing_a_runtime_std_trait_keeps_what_each_other_source_reads() {
    let added = "// rawr\npub struct Added { pub count: i64 }\n\
        impl Default for Added { fn default() -> Self { Self { count: 1 } } }\n\
        impl Iterator for Added { type Item = i64; fn next(&mut self) -> Option<i64> { None } }\n";
    let changed = keys(&snapshot(SCREEN)).changed(&keys(&package(SCREEN, Some(added))));
    let changed = changed
        .into_iter()
        .filter(|(identity, _)| !identity.ends_with("main.rs"))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert!(changed.is_empty(), "{changed:#?}");
    let engine = compiler();
    let mut cache = crate::import::resident::Cache::new();
    for snapshot in [
        snapshot(SCREEN),
        package(SCREEN, Some(added)),
        snapshot(SCREEN),
    ] {
        assert_eq!(
            lowered(&engine, Some(&mut cache), &snapshot),
            lowered(&compiler(), None, &snapshot)
        );
    }
}

/// A method a save adds to an inherent impl changes what only its own
/// source's results read: each function of an inherent impl is a
/// declaration of its own, which a call reaches by its name, so the
/// reader, which calls `ticks` of the same impl, and the root, which calls
/// `new` and `tick`, keep theirs. A runner that keeps its lowerings and
/// readings across it finds and lowers what a fresh one does (#2698).
#[test]
fn a_method_added_to_an_impl_keeps_what_the_callers_of_its_others_read() {
    let saved = SCREEN.replace(
        "pub fn ticks(&self) -> i64 { self.ticks }\n",
        "pub fn ticks(&self) -> i64 { self.ticks }\n\
         pub fn reset(&mut self) { self.ticks = 0; }\n",
    );
    assert_ne!(saved, SCREEN);
    let changed = keys(&snapshot(SCREEN)).changed(&keys(&snapshot(&saved)));
    assert_eq!(
        changed.keys().map(String::as_str).collect::<Vec<_>>(),
        ["/reveal-fixture/src/screen.rs"],
        "{changed:#?}"
    );
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    let mut cache = crate::import::resident::Cache::new();
    for snapshot in [snapshot(SCREEN), snapshot(&saved), snapshot(SCREEN)] {
        assert_eq!(
            revealed(&engine, Some(&mut kept), &snapshot),
            revealed(&compiler(), None, &snapshot)
        );
        assert_eq!(
            lowered(&engine, Some(&mut cache), &snapshot),
            lowered(&compiler(), None, &snapshot)
        );
    }
}

/// A function a save adds to a trait impl, one that overrides its trait's
/// provided `twice`, changes what only its own source's results read:
/// each function of a trait impl is a declaration of its own, which a
/// call reaches by its name, and a lookup that finds one without its name
/// is a read of the result that makes it (`kept::Read::TraitFunctions`),
/// so the reader and the root, which reach `State` and its impl but
/// neither name nor look up `twice`, keep theirs. A runner that keeps its
/// lowerings and readings across it finds and lowers what a fresh one
/// does (#2698).
#[test]
fn a_function_added_to_a_trait_impl_keeps_what_the_readers_of_its_type_read() {
    let screen = SCREEN.replace(
        "impl State {",
        "pub trait Counted {\n\
         fn counted(&self) -> i64;\n\
         fn twice(&self) -> i64 { self.counted() * 2 }\n\
         }\n\
         impl Counted for State {\n\
         fn counted(&self) -> i64 { self.count }\n\
         }\n\
         impl State {",
    );
    let saved = screen.replace(
        "fn counted(&self) -> i64 { self.count }\n",
        "fn counted(&self) -> i64 { self.count }\n\
         fn twice(&self) -> i64 { self.count + self.count }\n",
    );
    assert_ne!(saved, screen);
    let changed = keys(&snapshot(&screen)).changed(&keys(&snapshot(&saved)));
    assert_eq!(
        changed.keys().map(String::as_str).collect::<Vec<_>>(),
        ["/reveal-fixture/src/screen.rs"],
        "{changed:#?}"
    );
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    let mut cache = crate::import::resident::Cache::new();
    for snapshot in [snapshot(&screen), snapshot(&saved), snapshot(&screen)] {
        assert_eq!(
            revealed(&engine, Some(&mut kept), &snapshot),
            revealed(&compiler(), None, &snapshot)
        );
        assert_eq!(
            lowered(&engine, Some(&mut cache), &snapshot),
            lowered(&compiler(), None, &snapshot)
        );
    }
}

/// A function a save adds to an impl of a std trait that overrides one of
/// the trait's provided functions, `ne` beside `PartialEq`'s `eq`, changes
/// what only its own source's results read: the std trait's declaration,
/// which the reader and the root reach, leaves out its provided functions
/// (#2698). A runner that keeps its lowerings and readings across it finds
/// and lowers what a fresh one does.
#[test]
fn an_override_of_a_std_traits_provided_function_keeps_what_the_traits_readers_read() {
    let screen = SCREEN.replace(
        "impl State {",
        "impl PartialEq for State {\n\
         fn eq(&self, other: &Self) -> bool { self.count == other.count }\n\
         }\n\
         impl State {",
    );
    let saved = screen.replace(
        "fn eq(&self, other: &Self) -> bool { self.count == other.count }\n",
        "fn eq(&self, other: &Self) -> bool { self.count == other.count }\n\
         fn ne(&self, other: &Self) -> bool { self.count != other.count }\n",
    );
    assert_ne!(saved, screen);
    let changed = keys(&snapshot(&screen)).changed(&keys(&snapshot(&saved)));
    assert_eq!(
        changed.keys().map(String::as_str).collect::<Vec<_>>(),
        ["/reveal-fixture/src/screen.rs"],
        "{changed:#?}"
    );
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    let mut cache = crate::import::resident::Cache::new();
    for snapshot in [snapshot(&screen), snapshot(&saved), snapshot(&screen)] {
        assert_eq!(
            revealed(&engine, Some(&mut kept), &snapshot),
            revealed(&compiler(), None, &snapshot)
        );
        assert_eq!(
            lowered(&engine, Some(&mut cache), &snapshot),
            lowered(&compiler(), None, &snapshot)
        );
    }
}

/// A body edit changes what only its own source's results read: each
/// other source keeps its lowering's, its readings' and its demand reads'
/// keys (D1167.2, #2698).
#[test]
fn a_body_edit_keeps_what_each_other_source_reads() {
    let saved = SCREEN.replace("self.ticks + 1", "self.ticks + 2");
    let changed = keys(&snapshot(SCREEN)).changed(&keys(&snapshot(&saved)));
    assert_eq!(
        changed.keys().map(String::as_str).collect::<Vec<_>>(),
        ["/reveal-fixture/src/screen.rs"],
        "{changed:#?}"
    );
}

/// A reveal that reuses what the one before read, across a module opened
/// before the others and closed again, finds what a fresh one does: its
/// readings' ids are rebased to the sources' new places (D1167.4,
/// D1167.7).
#[test]
fn a_reveal_across_an_opened_module_finds_what_a_fresh_one_does() {
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    let added = "// rawr\npub fn helper() -> i64 { 3 }\n";
    for snapshot in [
        snapshot(SCREEN),
        package(SCREEN, Some(added)),
        snapshot(SCREEN),
    ] {
        assert_eq!(
            revealed(&engine, Some(&mut kept), &snapshot),
            revealed(&compiler(), None, &snapshot)
        );
    }
}

/// A runner's owner, as a runner's compiles have.
fn resident() -> crate::import::resident::Owner {
    use crate::import::runner::account;
    crate::import::resident::Owner::new(
        compiler(),
        account::Native::transform(account::fixtures::carrier()),
    )
}

/// A three-source package, its entry `main` and its modules `model` and
/// `view`, with `added` too, declared first, when there is one.
fn opened_package(model: &str, added: Option<&str>) -> crate::snapshot::Snapshot {
    let root = std::path::Path::new("/opened");
    let entry = root.join("src/main.rs");
    let main = format!(
        "// rawr\n{}mod model;\nmod view;\n\
         fn main() {{\n    println!(\"{{}}\", view::shown(model::value()));\n}}\n",
        if added.is_some() { "mod added;\n" } else { "" }
    );
    let view = "// rawr\npub fn shown(value: i64) -> String { format!(\"{value} \") }\n";
    let added = added.map(|text| (root.join("src/added.rs"), text.into()));
    crate::snapshot::Snapshot::new(
        entry.clone(),
        added
            .into_iter()
            .chain([
                (
                    root.join("Cargo.toml"),
                    "[package]\nname = \"opened\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
                        .into(),
                ),
                (entry, main.into()),
                (root.join("src/model.rs"), model.into()),
                (root.join("src/view.rs"), view.into()),
            ])
            .collect(),
    )
    .unwrap()
}

/// The program `owner`'s compile of `snapshot` lent `cache` makes, written
/// out.
fn compiled(
    owner: &crate::import::resident::Owner,
    cache: &mut crate::import::resident::Cache,
    snapshot: &crate::snapshot::Snapshot,
) -> String {
    let crate::import::resident::Outcome::Compiled(compiled) = owner
        .compile_resident(snapshot, cache)
        .unwrap_or_else(|error| panic!("the program compiles: {error}"))
    else {
        panic!("a program with no native requirement needs no preparation");
    };
    let (candidate, ..) = compiled.into_parts();
    let (_, ast) = candidate.with_top_level();
    format!("{ast:?}")
}

/// A module opened before the others, then a body edit, then the module
/// closed again: each compile that reuses what the one before kept, its
/// lowerings' native uses rebased to the sources' new places, makes the
/// program a fresh compile makes (D1167.4, D1167.7, #2698).
#[test]
fn a_compile_that_reuses_lowerings_across_an_opened_module_equals_a_fresh_one() {
    let owner = resident();
    let mut cache = crate::import::resident::Cache::new();
    let model = "// rawr\npub fn value() -> i64 { 41 }\n";
    let added = "// rawr\npub fn helper() -> i64 { 3 }\n";
    let edited = "// rawr\npub fn value() -> i64 { 41 + 1 }\n";
    for snapshot in [
        opened_package(model, None),
        opened_package(model, Some(added)),
        opened_package(edited, Some(added)),
        opened_package(edited, None),
    ] {
        assert_eq!(
            compiled(&owner, &mut cache, &snapshot),
            compiled(
                &resident(),
                &mut crate::import::resident::Cache::new(),
                &snapshot
            )
        );
    }
}

/// A check keeps what it found of each inline module of one file under
/// the module's own name, never the file's path the modules share: the
/// next check reuses each (#2698).
#[test]
fn a_check_keeps_each_inline_module_of_a_file_apart() {
    let root = std::path::Path::new("/inline-fixture");
    let entry = root.join("src/main.rs");
    let main = "// rawr\nmod inner {\n    pub fn one() -> i64 { 1 }\n}\n\
        mod outer {\n    pub fn two() -> i64 { super::inner::one() + 1 }\n}\n\
        fn main() {\n    let _ = outer::two();\n}\n";
    let snapshot = crate::snapshot::Snapshot::new(
        entry.clone(),
        vec![
            (
                root.join("Cargo.toml"),
                "[package]\nname = \"inline\"\nversion = \"0.1.0\"\nedition = \"2024\"\n".into(),
            ),
            (entry, main.into()),
        ],
    )
    .unwrap();
    let engine = compiler();
    let mut allocation = host::TestImportAllocation::default();
    let graph = crate::Graph::load_snapshot(
        &engine,
        &snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let native = graph.native_capture(&mut allocation).unwrap();
    let program =
        crate::resolution::resolve_captured(graph, engine.host_registry(), native).unwrap();
    let kept = rawr_lower::fixtures::checks_kept(&engine, &program);
    assert_eq!(
        kept.len(),
        3,
        "the file and its two inline modules: {kept:?}"
    );
    assert!(kept.iter().all(|(_, reused)| *reused), "{kept:?}");
}

/// A public field the screen's `State` gains is an interface edit: the
/// sources whose names look `State` up, the root and the reader, read it
/// again, and the widget, which names a `State` of its own, keeps what
/// each of its results read (D1167.2, #2698).
#[test]
fn an_interface_edit_changes_what_only_the_sources_that_look_it_up_read() {
    let public = SCREEN
        .replace("ticks: i64 }", "ticks: i64, pub held: u32 }")
        .replace("ticks: 0 }", "ticks: 0, held: 0 }");
    let changed = keys(&snapshot(SCREEN)).changed(&keys(&snapshot(&public)));
    assert_eq!(
        changed.keys().map(String::as_str).collect::<Vec<_>>(),
        [
            "/reveal-fixture/src/main.rs",
            "/reveal-fixture/src/reader.rs",
            "/reveal-fixture/src/screen.rs"
        ],
        "{changed:#?}"
    );
}

/// An interface edit, the type `model::value` returns and `view::shown`
/// takes, then back: the root, whose text names both, is lowered again,
/// and each compile that reuses what the one before kept makes the
/// program a fresh compile makes (D1167.2, D1167.7, #2698).
#[test]
fn a_compile_that_reuses_lowerings_across_an_interface_edit_equals_a_fresh_one() {
    let owner = resident();
    let mut cache = crate::import::resident::Cache::new();
    let model = "// rawr\npub fn value() -> i64 { 41 }\n";
    let narrowed = "// rawr\npub fn value() -> i32 { 41 }\n";
    for (model, view) in [
        (model, None),
        (
            narrowed,
            Some("// rawr\npub fn shown(value: i32) -> String { format!(\"{value} \") }\n"),
        ),
        (model, None),
    ] {
        let snapshot = interfaced_package(model, view);
        assert_eq!(
            compiled(&owner, &mut cache, &snapshot),
            compiled(
                &resident(),
                &mut crate::import::resident::Cache::new(),
                &snapshot
            )
        );
    }
}

/// `opened_package(model, None)`, its `view` module's text `view` when
/// there is one.
fn interfaced_package(model: &str, view: Option<&str>) -> crate::snapshot::Snapshot {
    let base = opened_package(model, None);
    let Some(view) = view else {
        return base;
    };
    let root = std::path::Path::new("/opened");
    let entry = root.join("src/main.rs");
    let main = "// rawr\nmod model;\nmod view;\n\
         fn main() {\n    println!(\"{}\", view::shown(model::value()));\n}\n";
    crate::snapshot::Snapshot::new(
        entry.clone(),
        vec![
            (
                root.join("Cargo.toml"),
                "[package]\nname = \"opened\"\nversion = \"0.1.0\"\nedition = \"2024\"\n".into(),
            ),
            (entry, main.into()),
            (root.join("src/model.rs"), model.into()),
            (root.join("src/view.rs"), view.into()),
        ],
    )
    .unwrap()
}

/// A public field the screen's `State` gains, then loses: a reading is
/// valid by the declarations its source's names reach, each as it read
/// it, so the reveals that reuse what the ones before read find what fresh
/// ones do (D1167.2, D1167.7, #2698).
#[test]
fn a_reveal_across_an_interface_edit_finds_what_a_fresh_one_does() {
    let engine = compiler();
    let mut kept = rawr_lower::Lowerings::new();
    let public = SCREEN
        .replace("ticks: i64 }", "ticks: i64, pub held: u32 }")
        .replace("ticks: 0 }", "ticks: 0, held: 0 }");
    for screen in [SCREEN, &public, SCREEN] {
        let snapshot = snapshot(screen);
        assert_eq!(
            revealed(&engine, Some(&mut kept), &snapshot),
            revealed(&compiler(), None, &snapshot)
        );
    }
}

/// The root of `moving_package`, which calls the model's functions.
const MOVING_MAIN: &str = "// rawr\nmod model;\nfn main() {\n    \
    let at: usize = \"5\".parse().unwrap();\n    \
    println!(\"{}\", model::first() + model::fail(&[1, 2, 3], at));\n}\n";

/// A package whose `model` module is `model`, its root `MOVING_MAIN`.
fn moving_package(model: &str) -> crate::snapshot::Snapshot {
    let root = std::path::Path::new("/moving");
    let entry = root.join("src/main.rs");
    crate::snapshot::Snapshot::new(
        entry.clone(),
        vec![
            (
                root.join("Cargo.toml"),
                "[package]\nname = \"moving\"\nversion = \"0.1.0\"\nedition = \"2024\"\n".into(),
            ),
            (entry, MOVING_MAIN.into()),
            (root.join("src/model.rs"), model.into()),
        ],
    )
    .unwrap()
}

/// The file and line a run of `snapshot`'s program, compiled by `owner`
/// lent `cache`, panics at, with the program's top level written out.
fn panics_at(
    owner: &crate::import::resident::Owner,
    snapshot: &crate::snapshot::Snapshot,
    cache: &mut crate::import::resident::Cache,
) -> (String, usize, String) {
    let crate::import::resident::Outcome::Compiled(compiled) = owner
        .compile_resident(snapshot, cache)
        .unwrap_or_else(|error| panic!("the program compiles: {error}"))
    else {
        panic!("a program with no native requirement needs no preparation");
    };
    let (candidate, ..) = compiled.into_parts();
    let (candidate, ast) = candidate.with_top_level();
    let error = owner
        .engine()
        .call_fn::<rawr_runtime::Dynamic>(
            &mut rawr_runtime::Scope::new(),
            &ast,
            "\0rawr.function.moving::main",
            (),
        )
        .expect_err("the program panics");
    let entry = rawr_runtime::diagnostic::Source::new("/moving/src/main.rs", MOVING_MAIN).unwrap();
    let located = candidate.located().expect("a compile keeps its positions");
    let (file, span) = located
        .positions()
        .locate(&entry, &error)
        .expect("the panic is at a place in the program");
    (
        file.identity().to_owned(),
        span.start().line().unwrap_or_default(),
        format!("{ast:?}"),
    )
}

/// A body that grows by a line moves each body after it by a line: a
/// compile that reuses what it kept of them reads each where it now is, so
/// a panic in one reports its new line, as a fresh compile does (D1167.2,
/// Phase 14, #2698).
#[test]
fn a_body_that_grows_by_a_line_keeps_the_bodies_after_it_at_their_new_lines() {
    let before = "// rawr\npub fn first() -> i64 {\n    1\n}\n\
        pub fn fail(values: &[i64], at: usize) -> i64 {\n    values[at]\n}\n";
    let after = "// rawr\npub fn first() -> i64 {\n    let one = 1;\n    one\n}\n\
        pub fn fail(values: &[i64], at: usize) -> i64 {\n    values[at]\n}\n";
    let owner = resident();
    let mut cache = crate::import::resident::Cache::new();
    let (file, line, _) = panics_at(&owner, &moving_package(before), &mut cache);
    assert!(file.ends_with("model.rs"), "{file}");
    assert_eq!(line, 6);
    let kept = panics_at(&owner, &moving_package(after), &mut cache);
    let fresh = panics_at(
        &resident(),
        &moving_package(after),
        &mut crate::import::resident::Cache::new(),
    );
    assert!(kept.0.ends_with("model.rs"), "{}", kept.0);
    assert_eq!(kept.1, 7, "the panic is at `values[at]`'s new line");
    assert_eq!(kept, fresh);
}

/// What a check of `snapshot`'s program on `engine` finds, lent `kept`,
/// as an owner's check lends its compiler's lowerings (`import::Kept`):
/// the instances its reveal finds, then the crates' uses its bodies make
/// and those the prepared set gives. It lowers on an engine of its own
/// against `engine`'s registry, as a check lowers against the registry it
/// installed the crates' facades in, apart from its engine's.
fn checked(
    engine: &Engine,
    kept: Option<&mut rawr_lower::Lowerings>,
    snapshot: &crate::snapshot::Snapshot,
) -> String {
    let mut allocation = host::TestImportAllocation::default();
    let graph = crate::Graph::load_snapshot(
        engine,
        snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    let native = graph.native_capture(&mut allocation).unwrap();
    let program =
        crate::resolution::resolve_captured(graph, engine.host_registry(), native).unwrap();
    let host = engine.host_registry().share();
    let checker = Engine::new();
    let engine = &checker;
    let mut kept = kept.map(|kept| kept.lend(None));
    let revealed = rawr_lower::Revealed::sourcing(
        engine,
        program,
        &host,
        &mut allocation,
        kept.as_deref_mut(),
        None,
    )
    .unwrap_or_else(|_| panic!("the fixture reveals"));
    let output = rawr_lower::imported(engine, &revealed, &mut allocation, kept, &|_| false)
        .unwrap_or_else(|_| panic!("the fixture checks"));
    format!(
        "{:?}\n{:?}\n{:?}",
        revealed.instances(),
        output.uses,
        output.prepared
    )
}

/// One launch's check of `snapshot` on `engine`, whose compiler starts
/// with nothing in memory and keeps its checks in `home` and its
/// lowerings in `project`, as a new process does, written by the rawr
/// build `build`: what it finds, how many sources it checked again and how
/// many sources' bodies its reveal read again.
fn launched(
    engine: &Engine,
    disks: (&std::path::Path, &std::path::Path),
    build: &str,
    snapshot: &crate::snapshot::Snapshot,
) -> (String, usize, usize) {
    let (found, sources, read, _) = launched_bodies(engine, disks, build, snapshot);
    (found, sources, read)
}

/// [`launched`], with how many bodies the check lowered again.
fn launched_bodies(
    engine: &Engine,
    (home, project): (&std::path::Path, &std::path::Path),
    build: &str,
    snapshot: &crate::snapshot::Snapshot,
) -> (String, usize, usize, usize) {
    let mut kept = rawr_lower::Lowerings::new();
    kept.store_checks(rawr_lower::Disk::new(home.to_path_buf(), build));
    kept.store(rawr_lower::Disk::new(project.to_path_buf(), build));
    let found = checked(engine, Some(&mut kept), snapshot);
    let counts = (kept.checked(), kept.revealed(), kept.bodies_checked());
    // The disk's thread is done with each file once the compiler is gone.
    drop(kept);
    (found, counts.0, counts.1, counts.2)
}

/// A check after a one-function edit in a file of several lowers again
/// only the edited function's body: each other body of the file keeps what
/// an earlier check found of it, in the same compiler and in a later
/// launch's, and the check finds what a fresh check finds (#2736).
#[test]
fn a_check_after_a_one_function_edit_lowers_again_only_its_body() {
    let directory =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
            .join(format!("rawr-checked-bodies-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let (home, project) = (directory.join("home"), directory.join("project"));
    let disks = (home.as_path(), project.as_path());
    let (_, _, _, first) = launched_bodies(&compiler(), disks, "a build", &snapshot(SCREEN));
    assert!(first > 3, "every body: {first}");
    let saved = snapshot(&SCREEN.replace("{ self.ticks }", "{ self.ticks * 1 }"));
    let (found, sources, _, bodies) = launched_bodies(&compiler(), disks, "a build", &saved);
    assert_eq!(found, checked(&compiler(), None, &saved));
    assert_eq!(
        (sources, bodies),
        (1, 1),
        "`ticks` alone, in a later launch"
    );
    let mut kept = rawr_lower::Lowerings::new();
    let engine = compiler();
    assert_eq!(
        checked(&engine, Some(&mut kept), &snapshot(SCREEN)),
        checked(&compiler(), None, &snapshot(SCREEN))
    );
    let before = kept.bodies_checked();
    assert_eq!(
        checked(&engine, Some(&mut kept), &saved),
        checked(&compiler(), None, &saved)
    );
    assert_eq!(
        kept.bodies_checked() - before,
        1,
        "`ticks` alone, in memory"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

/// An engine whose `native` crate's `echo` is another item than
/// `compiler`'s, and which has no `iced`: a dependency set no earlier
/// launch checked against.
fn other_dependencies() -> Engine {
    let mut native =
        host::facade::Builder::new("native", host::facade::Abi::new(1).unwrap()).unwrap();
    let mut echo = host::signature::Builder::new();
    echo.type_parameter("T", &[]).unwrap();
    echo.parameter(host::type_ref::Type::parameter("T").unwrap());
    echo.output(host::type_ref::Type::parameter("T").unwrap());
    native
        .item(
            host::item::Definition::function("echo", echo.finish())
                .unwrap()
                .imported(rawr_identity::Selector::Function {
                    item: rawr_identity::Definition::authenticated([42; 32]),
                }),
        )
        .unwrap();
    native.module("panel").unwrap();
    let mut engine = Engine::new();
    engine
        .register_host_facade(native.finish().unwrap())
        .unwrap();
    engine
}

/// A launch after a one-function edit checks again only the source that
/// changed and reads again only its bodies, reusing what the launch
/// before kept on disk, and finds what a fresh check finds. Another rawr
/// build, and another dependency set, find nothing kept of what they read
/// (#2736).
#[test]
fn a_launch_after_a_one_function_edit_checks_again_only_what_the_edit_changed() {
    let directory =
        std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
            .join(format!("rawr-launched-checks-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let (home, project) = (directory.join("home"), directory.join("project"));
    let disks = (home.as_path(), project.as_path());
    let (first, sources, read) = launched(&compiler(), disks, "a build", &snapshot(SCREEN));
    assert_eq!(first, checked(&compiler(), None, &snapshot(SCREEN)));
    assert!(sources > 1 && read > 1, "{sources} sources, {read} read");
    let saved = snapshot(&SCREEN.replace("{ self.ticks }", "{ self.ticks * 1 }"));
    let (found, sources, read) = launched(&compiler(), disks, "a build", &saved);
    assert_eq!(found, checked(&compiler(), None, &saved));
    assert_eq!((sources, read), (1, 1), "the screen alone");
    let (found, sources, _) = launched(&compiler(), disks, "another build", &saved);
    assert_eq!(found, checked(&compiler(), None, &saved));
    assert!(sources > 1, "another build keeps nothing: {sources}");
    let (found, sources, _) = launched(&other_dependencies(), disks, "a build", &saved);
    assert_eq!(found, checked(&other_dependencies(), None, &saved));
    assert!(sources > 1, "another dependency set: {sources}");
    let _ = std::fs::remove_dir_all(&directory);
}
