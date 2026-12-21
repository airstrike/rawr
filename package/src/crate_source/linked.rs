//! The crates the runner links from a configuration's first start
//! (D1122.1): each package the configuration's untyped walk reaches a
//! from-source item of (`Reach::configured`), so no save switches the
//! crates the authoritative build records calls for. A direct path
//! dependency is linked by the name the program writes it by, and any
//! other package by its package id: a registry or git package, or a path
//! package behind another crate. Each compiles from the source Cargo
//! resolved, unchanged (D1197.1).
//!
//! The set is a function of the configuration alone, walked once per
//! configuration: an edit to the program walks nothing again.

use std::collections::BTreeSet;
use std::path::Path;

use super::index::scope::Crates;
use super::interpreted::Program;
use super::reach::Reach;
use rawr_runtime::ImmutableString;

/// The file in a project's Rawr directory that names the configuration's
/// linked crates: the key of the configuration they were found for on its
/// first line, then one crate per line: a direct path dependency by the name
/// the program writes it by, or `tree <package id>` for any other package.
const LINKED: &str = "crate-source-linked";

/// The prefix of the line in [`LINKED`] of a package linked by its id.
const TREE: &str = "tree ";

/// The crates a program's runner links.
#[derive(Debug, Default)]
pub(crate) struct Linked {
    /// The direct path dependencies, by the names the program writes them
    /// by.
    pub(crate) path: Vec<ImmutableString>,
    /// The registry and git packages, and the path packages behind other
    /// crates, by their package ids.
    pub(crate) trees: Vec<String>,
}

/// The crates of `program`'s configuration, in the project whose Rawr
/// directory is `rawr`, which the runner links, walked once
/// per configuration ([`super::prepared::configuration_key`]); `key`, the
/// program's, keys them when no program is given. `path_dependencies` are
/// the names the program writes its path dependencies by. With
/// `dependencies` false, the program has none, and nothing is walked.
pub(crate) fn linked_in(
    rawr: &Path,
    key: &str,
    program: Option<&Program>,
    dependencies: bool,
    path_dependencies: &[ImmutableString],
) -> Linked {
    if !dependencies {
        return Linked::default();
    }
    let key = program
        .and_then(super::prepared::configuration_key)
        .unwrap_or_else(|| key.to_owned());
    let file = rawr.join(LINKED);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut lines = text.lines();
    let found_for = lines.next();
    let mut linked = BTreeSet::new();
    if found_for == Some(key.as_str()) {
        linked.extend(lines.map(str::to_owned));
    } else {
        if let Some(program) = program {
            linked.extend(touched(program, path_dependencies));
        }
        let mut written = key;
        for line in &linked {
            written.push('\n');
            written.push_str(line);
        }
        written.push('\n');
        let partial = rawr.join(format!("{LINKED}.partial"));
        let _ = std::fs::create_dir_all(rawr)
            .and_then(|()| std::fs::write(&partial, written))
            .and_then(|()| std::fs::rename(&partial, &file));
    }
    let mut found = Linked::default();
    for line in linked {
        match line.strip_prefix(TREE) {
            Some(id) => found.trees.push(id.to_owned()),
            None => found.path.push(ImmutableString::from(line.as_str())),
        }
    }
    found
}

/// The crates the project whose Rawr directory is `rawr` last found
/// linked, as [`linked_in`] kept them, read without walking or writing
/// anything: none when it kept none.
pub(crate) fn recorded(rawr: &Path) -> Linked {
    let text = std::fs::read_to_string(rawr.join(LINKED)).unwrap_or_default();
    let mut found = Linked::default();
    for line in text.lines().skip(1) {
        match line.strip_prefix(TREE) {
            Some(id) => found.trees.push(id.to_owned()),
            None => found.path.push(ImmutableString::from(line)),
        }
    }
    found
}

/// The lines of [`LINKED`] for the packages the configuration's walk
/// reaches a from-source item of: each direct path dependency among
/// `path_dependencies` by its name, and every other package by its id, a
/// path package behind another crate too, as a workspace's own crates sit
/// behind each other (D1122.1).
fn touched(program: &Program, path_dependencies: &[ImmutableString]) -> Vec<String> {
    let Some(graph) = super::located::graph(program.manifest()) else {
        return Vec::new();
    };
    let Some(root) = graph.root_package() else {
        return Vec::new();
    };
    let Some(crates) = Crates::new(graph.clone(), &program.modules(), None) else {
        return Vec::new();
    };
    let reach = Reach::configured(&crates);
    let generic = reach
        .items
        .iter()
        .filter(|item| item.generic)
        .map(|item| item.canonical.package.as_str())
        .collect::<BTreeSet<_>>();
    // A crate the configuration holds at two versions can't take one
    // `[patch]` for both without D1121.5's key fix, so it keeps its source.
    let mut named = std::collections::BTreeMap::<&str, usize>::new();
    for id in &generic {
        if let Some(index) = graph.index_of(id) {
            *named.entry(graph.package(index).name.as_str()).or_default() += 1;
        }
    }
    let mut lines = Vec::new();
    for id in generic {
        let Some(index) = graph.index_of(id) else {
            continue;
        };
        let is_path = graph.package(index).source.is_none();
        let alias = graph
            .dependencies_of(root)
            .filter(|(_, dependency)| is_path && *dependency == index)
            .find_map(|(name, _)| {
                path_dependencies
                    .iter()
                    .find(|known| known.replace('-', "_") == name)
            });
        if let Some(alias) = alias {
            lines.push(alias.to_string());
        } else if named.get(graph.package(index).name.as_str()) == Some(&1) {
            lines.push(format!("{TREE}{id}"));
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A path package behind a direct path dependency is linked too, by
    /// its package id (D1122.1): `relay`, whose generic items `events`
    /// makes nameable, as a workspace's crates sit behind each other.
    #[test]
    fn a_path_package_behind_another_crate_is_linked_by_its_id() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/tmp")
            .join(format!("rawr-linked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        crate::crate_source::fixture::copy_crossing(&root);
        std::fs::write(root.join("src/main.rs"), "fn main() {}\n").unwrap();
        let program = Program::own(&root.join("Cargo.toml"), &[], "crossing");
        let lines = touched(&program, &["events".into()]);
        let _ = std::fs::remove_dir_all(&root);
        assert!(lines.iter().any(|line| line == "events"), "{lines:#?}");
        assert!(
            lines
                .iter()
                .any(|line| line.starts_with(TREE) && line.contains("/relay")),
            "{lines:#?}"
        );
    }
}
