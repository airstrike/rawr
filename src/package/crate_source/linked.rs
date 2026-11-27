//! The crates whose canonical copy the runner links from a program's
//! first start (D1120.3): each one whose generic items the program's own
//! paths reach (`Reach::linked`), so a later save that runs one of them
//! from source finds the runner already built on the copy. A path
//! dependency is linked by the name the program writes it by, and a
//! registry or git package through its source tree's copy.
//!
//! A program that touches no crate generic links none, and keeps the
//! crates as written. The set is a function of the program alone: another
//! program run in the same project leaves nothing in it.

use std::collections::BTreeSet;
use std::path::Path;

use super::index::scope::Crates;
use super::interpreted::Program;
use super::reach::Reach;
use crate::ImmutableString;

/// The file in a project's Rawr directory that names the last program's
/// linked crates: the key of the program they were found for on its first
/// line, then one crate per line: a path dependency by the name the program writes it
/// by, or `tree <package id>` for a registry or git package.
const LINKED: &str = "crate-source-linked";

/// The prefix of a registry or git package's line in [`LINKED`].
const TREE: &str = "tree ";

/// The crates a program's runner links as their canonical copies.
#[derive(Debug, Default)]
pub(crate) struct Linked {
    /// The path dependencies, by the names the program writes them by.
    pub(crate) path: Vec<ImmutableString>,
    /// The registry and git packages, by their package ids.
    pub(crate) trees: Vec<String>,
}

/// The crates of the program `key` names, in the project whose Rawr
/// directory is `rawr`, whose canonical copy the runner links: those
/// whose generic items this program's own paths reach, which is walked
/// once per program. `path_dependencies` are the names the program writes its path
/// dependencies by. With `dependencies` false, the program has none, and
/// nothing is walked.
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
    let file = rawr.join(LINKED);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut lines = text.lines();
    let found_for = lines.next();
    let mut linked = BTreeSet::new();
    if found_for == Some(key) {
        linked.extend(lines.map(str::to_owned));
    } else {
        if let Some(program) = program {
            linked.extend(touched(program, path_dependencies));
        }
        let mut written = String::from(key);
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

/// The lines of [`LINKED`] for the packages one of whose generic items
/// the program's own paths reach: each direct path dependency among
/// `path_dependencies` by its name, and each registry or git package by
/// its id.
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
    // D1122.4's first measurement links every package the
    // configuration's walk reaches a from-source item of, by hand.
    let reach = if std::env::var_os("RAWR_LINK_CONFIGURED").is_some_and(|on| on == "1") {
        Reach::configured(&crates)
    } else {
        Reach::linked(&crates)
    };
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
        if graph.package(index).source.is_some() {
            if named.get(graph.package(index).name.as_str()) > Some(&1) {
                continue;
            }
            lines.push(format!("{TREE}{id}"));
            continue;
        }
        let alias = graph
            .dependencies_of(root)
            .filter(|(_, dependency)| *dependency == index)
            .find_map(|(name, _)| {
                path_dependencies
                    .iter()
                    .find(|known| known.replace('-', "_") == name)
            });
        if let Some(alias) = alias {
            lines.push(alias.to_string());
        }
    }
    lines
}
