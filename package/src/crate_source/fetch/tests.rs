use std::path::Path;

use super::Configuration;
use crate::crate_source::index::package::Namespace;
use crate::crate_source::index::scope::Crates;
use crate::crate_source::located;

/// Each path the check may meet, as `module::name` from its defining
/// crate's root with `+` when it runs from source, or `-` when it names no
/// crate item.
fn met(paths: &[(&str, Namespace)]) -> Vec<String> {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("import-cli/tests/fixtures/crossing");
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("rawr-package is a member of rawr's workspace")
        .join("target/tmp")
        .join(format!("rawr-fetch-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).unwrap();
    for part in ["Cargo.toml", "events", "parts", "relay"] {
        copy(&source.join(part), &root.join(part));
    }
    let main = "fn main() {}\n";
    std::fs::write(root.join("src/main.rs"), main).unwrap();
    let graph = located::graph(&root.join("Cargo.toml")).expect("cargo metadata");
    let crates = Crates::new(graph, &[(Vec::new(), root.join("src/main.rs"), main)], None).unwrap();
    let configuration = Configuration::new(crates);
    let met = paths
        .iter()
        .map(|(path, namespace)| {
            let path = path.split("::").map(String::from).collect::<Vec<_>>();
            let Some(fetched) = configuration.item(&path, *namespace) else {
                return "-".to_owned();
            };
            // The bytes are the item's own.
            let text = configuration.text(&fetched).unwrap();
            let written = &text[fetched.bytes.clone()];
            let name = fetched.canonical.name.rsplit("::").next().unwrap();
            assert!(written.contains(name), "{written}");
            let mut shown = fetched.canonical.module.clone();
            shown.push(fetched.canonical.name.clone());
            format!(
                "{}{}",
                shown.join("::"),
                if fetched.from_source { "+" } else { "" }
            )
        })
        .collect();
    let _ = std::fs::remove_dir_all(&root);
    met
}

fn copy(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            copy(&entry.path(), &to.join(entry.file_name()));
        }
    } else {
        std::fs::copy(from, to).unwrap_or_else(|error| panic!("{}: {error}", from.display()));
    }
}

/// A path resolves to the item it means, whatever spells it: a generic
/// function runs from source and a concrete one stays native, a concrete
/// type's generic inherent method runs from source and its concrete one
/// stays native, a re-export is the defining crate's item, a trait's
/// provided member runs from source, and a std path names no crate item.
#[test]
fn a_path_the_check_meets_is_the_item_it_means() {
    let value = Namespace::Value;
    assert_eq!(
        met(&[
            ("events::tinted::shade", value),
            ("events::tinted::plain", value),
            ("events::tinted::Style::retinted", value),
            ("events::tinted::Style::tint", value),
            ("events::tally::tallied", value),
            ("events::framed::Shown::held", value),
            ("events::framed::Shown::shown", value),
            ("std::mem::take", value),
        ]),
        [
            "tinted::shade+",
            "tinted::plain",
            "tinted::impl#2::retinted+",
            "tinted::impl#2::tint",
            "tally::tallied+",
            "framed::Shown::held+",
            "framed::Shown::shown",
            "-",
        ]
    );
}
