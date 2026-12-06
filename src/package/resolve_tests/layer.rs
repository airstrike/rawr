//! The facts of programs the package tier loads (`layer`).

use rawr_resolve::layer::Facts;

fn facts(source: &str) -> Facts {
    let id = std::process::id();
    let path = std::env::temp_dir().join(format!("rawr-layer-facts-{id}-{}.rs", source.len()));
    std::fs::write(&path, source).unwrap();
    let mut answers = rawr_resolve::project::cargo::Answers::new();
    let target = rawr_resolve::project::Target::discover(&path, &mut answers).unwrap();
    let graph =
        crate::package::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap();
    std::fs::remove_file(path).unwrap();
    Facts::of(&graph.loaded())
}

#[test]
fn a_crate_is_named_by_a_use_or_a_path() {
    for source in [
        "use iced::widget::text;",
        "use iced;",
        "pub fn main() -> iced::Result { Ok(()) }",
        "struct S { color: Option<iced::Color> }",
        "fn f(n: i64) -> i64 { let x = iced::Length::Fill; n }",
    ] {
        assert!(facts(source).names_crate("iced"), "{source}");
    }
    for source in [
        "fn f(iced: i64) -> i64 { iced }",
        "// use iced::widget;\nfn f(n: i64) -> i64 { n }",
        "enum E { A } fn f(n: i64) -> i64 { let e = E::A; n }",
        "fn main() { println!(\"iced::x\"); }",
    ] {
        assert!(!facts(source).names_crate("iced"), "{source}");
    }
}

#[test]
fn a_reload_recomputes_only_the_edited_files_facts() {
    let root = std::env::temp_dir().join(format!("rawr-layer-sheet-{}", std::process::id()));
    std::fs::create_dir_all(root.join("src")).unwrap();
    let main = "// rawr\nmod view;\nfn main() { let n = view::count(); }\n";
    std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"sheet\"\n").unwrap();
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let view = |text: &str| {
        std::fs::write(root.join("src/view.rs"), format!("// rawr\n{text}")).unwrap();
    };
    let mut sheet = rawr_resolve::layer::Sheet::default();
    let load = |sheet: &mut rawr_resolve::layer::Sheet| {
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph =
            crate::package::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers)
                .unwrap();
        sheet.update(&graph.loaded())
    };
    let update = |recomputed, changed| rawr_resolve::layer::Update {
        recomputed,
        changed,
    };

    view("pub fn count() -> i64 { 1 }\n");
    assert_eq!(load(&mut sheet), update(2, true));
    assert!(sheet.facts().names_crate("view"));
    // Nothing saved: no cell is computed.
    assert_eq!(load(&mut sheet), update(0, false));
    // An edit naming no new crate: that one file, same facts.
    view("pub fn count() -> i64 { 2 }\n");
    assert_eq!(load(&mut sheet), update(1, false));
    // Bringing iced in, then taking it out again.
    view("use iced::widget::text;\npub fn count() -> i64 { 2 }\n");
    assert_eq!(load(&mut sheet), update(1, true));
    assert!(sheet.facts().names_crate("iced"));
    view("pub fn count() -> i64 { 2 }\n");
    assert_eq!(load(&mut sheet), update(1, true));
    assert!(!sheet.facts().names_crate("iced"));
    std::fs::remove_dir_all(root).unwrap();
}
