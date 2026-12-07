//! What native code sees of marked modules, read from real crates: the
//! private items a native module below a marked one names, and the shape
//! that decides whether a save swaps or restarts.

use std::fs;
use std::path::{Path, PathBuf};

use super::Graph;
use crate::island::Seen;
use rawr_resolve::project;
use rawr_runtime::{Engine, ImmutableString};

/// A copy of the import CLI's test crate `name` under the build directory,
/// removed when it drops.
struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str, copy: &str) -> Self {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("import-cli/tests/fixtures")
            .join(name);
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/graph-tests")
            .join(format!("{copy}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        copy_tree(&from, &root);
        Self {
            root: fs::canonicalize(root).unwrap(),
        }
    }

    fn graph(&self) -> Graph {
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = project::Target::discover(&self.root, &mut answers).unwrap();
        Graph::load(&Engine::new(), &target, &mut answers).unwrap()
    }

    fn edit(&self, path: &str, from: &str, to: &str) {
        let path = self.root.join(path);
        let text = fs::read_to_string(&path).unwrap();
        let edited = text.replace(from, to);
        assert_ne!(edited, text, "{from:?} is not in {}", path.display());
        fs::write(path, edited).unwrap();
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn copy_tree(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// A native module below a marked one that names none of its items sees
/// none of its private ones: a new private field of the marked module's
/// public type, which native code holds but never opens, leaves the shape
/// native code sees as it was, so the save swaps (#2282).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[test]
fn a_private_field_no_native_module_names_leaves_the_shape() {
    use crate::called;

    let fixture = Fixture::new("islands-theme", "private-field");
    let rawr = fixture.root.join("target/rawr");
    fs::create_dir_all(&rawr).unwrap();
    // What a check of the crate records: native code holds the screen's
    // state but never opens it.
    called::store_in(
        &rawr,
        &called::Used {
            named: &std::collections::BTreeSet::new(),
            opaque: &["home::State".to_owned()].into(),
        },
    )
    .unwrap();
    let shape = || {
        let mut graph = fixture.graph();
        graph.keep_rawr_directory(rawr.clone());
        (graph.island_shape().unwrap(), graph)
    };
    let (before, graph) = shape();
    let home = [ImmutableString::from("home")];
    let seen = graph.entry_package().below.get(&home[..]);
    assert!(seen.is_none_or(|seen| !seen.contains("State")), "{seen:?}");
    fixture.edit(
        "src/home.rs",
        "    wizard: Option<wizard::State>,\n}",
        "    wizard: Option<wizard::State>,\n    seen: u8,\n}",
    );
    fixture.edit(
        "src/home.rs",
        "            wizard: None,\n        }",
        "            wizard: None,\n            seen: 0,\n        }",
    );
    let (after, _) = shape();
    assert_eq!(before.change(&after), None);
}

/// A native module below a marked root sees the private items its paths
/// name, `super::scale` and `super::Reading`, and what their declarations
/// name, and no other: each it sees gets its trampoline or its copy, with
/// its fields.
#[test]
fn a_marked_roots_native_module_sees_the_private_items_it_names() {
    let fixture = Fixture::new("marked-root-native", "named-items");
    let graph = fixture.graph();
    let seen = graph.entry_package().below.get(&[][..]).unwrap();
    assert_eq!(
        *seen,
        Seen::Names(["Reading", "scale"].map(str::to_owned).into())
    );
    let shadow = graph.island_shadow_for(None).unwrap();
    let [(path, text)] = shadow.files.as_slice() else {
        panic!("{:?}", shadow.files);
    };
    assert_eq!(path, Path::new("main.rs"));
    assert!(
        text.contains("struct Reading {\n    tick: i64,\n    value: i64,\n}"),
        "{text}"
    );
    assert!(
        text.contains("crate::__rawr_island::call(\"scale\", false);"),
        "{text}"
    );
    assert!(!text.contains("SCALE"), "{text}");
}

/// A file's inline modules are sources at the file's own path, and its
/// snapshot holds the file once, in which the snapshot's load finds the
/// inline modules again (#2344). The file beside it is no module of it.
#[test]
fn a_snapshot_holds_a_file_with_inline_modules_once() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/graph-tests")
        .join(format!("inline-snapshot-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let file = root.join("main.rs");
    let text = "mod outer { pub mod inner { pub fn f() -> i32 { 3 } } }\n\
                fn main() { println!(\"{}\", outer::inner::f()); }\n";
    fs::write(&file, text).unwrap();
    fs::write(root.join("other.rs"), "fn main() {}\n").unwrap();
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let target = project::Target::discover(&file, &mut answers).unwrap();
    let graph = Graph::load(&Engine::new(), &target, &mut answers).unwrap();
    assert_eq!(graph.sources().len(), 3);
    let snapshot = crate::snapshot::Snapshot::of(&graph).unwrap();
    assert_eq!(snapshot.read(snapshot.entry()), Some(text));
    let reloaded = Graph::load_snapshot(
        &Engine::new(),
        &snapshot,
        &mut rawr_resolve::project::cargo::Answers::new(),
    )
    .unwrap();
    assert_eq!(reloaded.sources().len(), 3);
    let _ = fs::remove_dir_all(&root);
}

/// A `macro_rules!` a module defines before its `mod` items is in scope in
/// the files of those modules and the files below them, as rustc's textual
/// scope has it, where an item goes and in a body (#2190). The output is
/// rustc's.
#[test]
fn a_macro_defined_before_a_mod_is_in_scope_in_its_files() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/graph-tests")
        .join(format!("macro-scope-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(root.join("src/a/b")).unwrap();
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"scope\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
        ),
        (
            "src/main.rs",
            "// rawr\nmacro_rules! one { () => { 1 }; }\n\
             macro_rules! make { ($name:ident, $value:expr) => { pub fn $name() -> i32 { $value } }; }\n\
             mod a;\n\
             fn main() { println!(\"{} {} {} {}\", a::first(), a::b::two(), a::b::c::three(), a::made()); }\n",
        ),
        ("src/a.rs", "// rawr\npub mod b;\nmake!(made, 4);\npub fn first() -> i32 { one!() }\n"),
        (
            "src/a/b.rs",
            "// rawr\nmacro_rules! two_of { () => { one!() + one!() }; }\npub mod c;\n\
             pub fn two() -> i32 { two_of!() }\n",
        ),
        ("src/a/b/c.rs", "// rawr\npub fn three() -> i32 { two_of!() + one!() }\n"),
    ];
    for (path, text) in files {
        fs::write(root.join(path), text).unwrap();
    }
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let target = project::Target::discover(&root, &mut answers).unwrap();
    let graph = Graph::load(&Engine::new(), &target, &mut answers).unwrap();
    let printed = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let mut engine = Engine::new();
    let sink = std::sync::Arc::clone(&printed);
    engine.on_output(move |_, text| sink.lock().unwrap().push_str(text));
    let (ast, main) = crate::Compiler::new(&engine)
        .compile_package(graph)
        .unwrap_or_else(|error| panic!("{error}"));
    let mut scope = rawr_runtime::Scope::new();
    let _: rawr_runtime::Dynamic = engine
        .eval_ast_with_scope::<rawr_runtime::Dynamic>(&mut scope, &ast)
        .unwrap();
    let main = main.expect("the package has a main");
    let _: rawr_runtime::Dynamic = engine
        .call_fn_with_options::<rawr_runtime::Dynamic>(
            rawr_runtime::CallFnOptions::new()
                .eval_ast(false)
                .rewind_scope(false),
            &mut scope,
            &ast,
            main,
            (),
        )
        .unwrap();
    assert_eq!(*printed.lock().unwrap(), "1 2 3 4\n");
    let _ = fs::remove_dir_all(&root);
}

/// A block's call of the program's macro whose expansion names paths is
/// laid out after the file's text, and the source keeps the file's own
/// text, which a reload check compares with the file on disk.
#[test]
fn a_laid_out_block_call_keeps_the_file_s_own_text() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/graph-tests")
        .join(format!("laid-out-text-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let file = root.join("main.rs");
    let text = "mod staged { pub fn play(n: u32) -> u32 { n } }\n\
                macro_rules! counted {\n    ($play:expr) => {{\n        let given = &$play;\n        \
                let built = staged::play(2);\n        (*given, built)\n    }};\n}\n\
                fn main() {\n    let play = 1;\n    println!(\"counted {:?}\", counted!(play));\n}\n";
    fs::write(&file, text).unwrap();
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let target = project::Target::discover(&file, &mut answers).unwrap();
    let graph = Graph::load(&Engine::new(), &target, &mut answers).unwrap();
    assert_eq!(graph.entry_source().text(), text);
    let source = crate::reload::source::Graph::from_package(&graph);
    crate::reload::source::Snapshot::from_graph(&source)
        .revalidate()
        .unwrap();
    let _ = fs::remove_dir_all(&root);
}

/// A path through another crate's re-export of a crate module goes
/// through the path the module is bound at, by its longest spelled prefix
/// (D1123.1): iced_widget's `core::layout::positioned` is iced_core's.
#[test]
fn a_spelled_path_goes_through_its_longest_spelled_prefix() {
    let spellings: std::collections::BTreeMap<Box<str>, Box<str>> = [
        ("w::core".into(), "c".into()),
        ("w::core::layout".into(), "c::layout_bound".into()),
    ]
    .into();
    let path = |text: &str| {
        text.split("::")
            .map(rawr_runtime::ImmutableString::from)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        super::respelled(&spellings, &path("w::core::layout::positioned")),
        Some(path("c::layout_bound::positioned"))
    );
    assert_eq!(
        super::respelled(&spellings, &path("w::core::mouse")),
        Some(path("c::mouse"))
    );
    assert_eq!(super::respelled(&spellings, &path("w::other")), None);
}

/// A load after a save to the program's own sources makes no crate
/// module's program text again: each is kept by what it is made from, and
/// the save changed none of it (D1152.2). An edit to the crate's module
/// makes its text again.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
#[test]
fn a_body_edit_makes_no_crate_modules_text_again() {
    use crate::crate_source::{keep_in, program_item, program_items, Cause};

    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/graph-tests")
        .join(format!("crate-module-text-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let main = "// rawr\nfn helper() -> (i32, i32) { parts::shapes::twice(1) }\n\
                fn main() { println!(\"{:?}\", helper()); }\n";
    let files = [
        (
            "Cargo.toml",
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
             [dependencies]\nparts = { path = \"parts\" }\n\n[workspace]\n",
        ),
        ("src/main.rs", main),
        (
            "parts/Cargo.toml",
            "[package]\nname = \"parts\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
        ),
        ("parts/src/lib.rs", "pub mod shapes;\n"),
        (
            "parts/src/shapes.rs",
            "pub fn twice<T: Clone>(value: T) -> (T, T) { (value.clone(), value) }\n",
        ),
    ];
    for (path, text) in files {
        let file = root.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }
    let root = fs::canonicalize(root).unwrap();
    let entry = root.join("src/main.rs");
    // A check found that `helper`'s call runs `twice` from source.
    let rawr = rawr_location::rawr_directory_here(&root);
    let helper = program_item(&entry, main, main.find("twice").unwrap()).unwrap();
    let shapes = ["parts", "shapes"].map(ImmutableString::from);
    assert!(keep_in(
        &rawr,
        &program_items([(entry.as_path(), main)].into_iter()),
        &Cause::Item(helper),
        &[(shapes.into(), "parts|shapes|twice".to_owned())],
    ));
    let load = || {
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = project::Target::discover(&root, &mut answers).unwrap();
        let graph = Graph::load(&Engine::new(), &target, &mut answers).unwrap();
        graph.entry_package().crate_source_roots.len()
    };
    let started = super::made::made_count();
    assert_eq!(load(), 1, "the load opens `shapes`");
    let made = super::made::made_count() - started;
    assert_eq!(made, 1, "the start makes `shapes`' text");
    fs::write(&entry, main.replace("{:?}", "helper: {:?}")).unwrap();
    assert_eq!(load(), 1);
    assert_eq!(
        super::made::made_count() - started,
        made,
        "the save makes no module's text again"
    );
    let shapes = root.join("parts/src/shapes.rs");
    let text = fs::read_to_string(&shapes).unwrap();
    fs::write(&shapes, format!("{text}pub fn thrice() {{}}\n")).unwrap();
    assert_eq!(load(), 1);
    assert_eq!(
        super::made::made_count() - started,
        made + 1,
        "an edit to the module makes its text again"
    );
    let _ = fs::remove_dir_all(&root);
}
