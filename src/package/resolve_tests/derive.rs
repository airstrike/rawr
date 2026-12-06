//! Derive resolution of programs the package tier loads (`resolve::derive`).

use rawr_runtime::Engine;

#[test]
fn a_dyn_field_of_a_trait_a_use_reaches_derives_its_supertraits() {
    // iced_core's `shell.rs` reaches `trait Window` of `window.rs`
    // through `use crate::Window`.
    let compiled =
        |window: &str| {
            let root = std::path::Path::new("/derive-fixture");
            let entry = root.join("src/main.rs");
            let snapshot =
                crate::package::snapshot::Snapshot::new(
                    entry.clone(),
                    vec![
                (
                    root.join("Cargo.toml"),
                    "[package]\nname = \"shells\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
                        .into(),
                ),
                (
                    entry,
                    "// rawr\nmod shell;\nmod window;\npub use window::Window;\n\
                     fn main() {\n    let shell: Option<shell::Shell<'static>> = None;\n    \
                     println!(\"{shell:?}\");\n}\n"
                        .into(),
                ),
                (root.join("src/window.rs"), format!("// rawr\n{window}\n").into()),
                (
                    root.join("src/shell.rs"),
                    "// rawr\nuse crate::Window;\n\
                     #[derive(Debug)]\npub struct Shell<'a> {\n    window: &'a dyn Window,\n}\n"
                        .into(),
                ),
            ],
                )
                .unwrap();
            crate::package::Compiler::new(&Engine::new())
                .compile_package_snapshot(&snapshot)
                .map_err(|error| error.to_string())
        };

    let debug = compiled("use std::fmt::Debug;\npub trait Window: Debug {}");
    assert!(debug.is_ok(), "{}", debug.err().unwrap());
    let plain = compiled("pub trait Window {}").err().unwrap();
    assert!(plain.contains("doesn't implement `Debug`"), "{plain}");
}

#[test]
fn structural_facts_are_not_parseable_derives() {
    for capability in ["Send", "Static"] {
        let source = format!("#[derive({capability})] struct Value;");
        let error = crate::package::Compiler::new(&Engine::new())
            .compile(&source)
            .unwrap_err();
        assert!(
            error.to_string().contains(&format!(
                "cannot find derive macro `{capability}` in this scope"
            )),
            "{error}"
        );
    }
}
