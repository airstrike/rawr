//! The path dependencies whose canonical copy the runner links from a
//! program's first start (D1120.3): each one whose generic items the
//! program's reach touches (`reach`), so a later save that runs one of
//! them from source finds the runner already built on the copy.
//!
//! A program that touches no crate generic links none, and keeps the
//! crates as written. The set only grows within a project: a crate once
//! linked stays linked, so a save that reaches less never switches the
//! runner back.

use std::collections::BTreeSet;
use std::path::Path;

use super::index::scope::Crates;
use super::interpreted::Program;
use super::reach::Reach;
use crate::ImmutableString;

/// The file in a project's Rawr directory that names the linked path
/// dependencies: the key of the program they were found for on its first
/// line, then one dependency per line, by the name the program writes it
/// by.
const LINKED: &str = "crate-source-linked";

/// The path dependencies of the program `key` names, in the project whose
/// Rawr directory is `rawr`, whose canonical copy the runner links: those
/// linked for an earlier program of the project, and those whose generic
/// items this program's reach touches, which is walked once per program.
/// `path_dependencies` are the names the program writes its path
/// dependencies by; with none, nothing is walked.
pub(crate) fn linked_in(
    rawr: &Path,
    key: &str,
    program: Option<&Program>,
    path_dependencies: &[ImmutableString],
) -> Vec<ImmutableString> {
    if path_dependencies.is_empty() {
        return Vec::new();
    }
    let file = rawr.join(LINKED);
    let text = std::fs::read_to_string(&file).unwrap_or_default();
    let mut lines = text.lines();
    let found_for = lines.next();
    let mut linked = lines.map(ImmutableString::from).collect::<BTreeSet<_>>();
    if found_for == Some(key) {
        return linked.into_iter().collect();
    }
    if let Some(program) = program {
        linked.extend(touched(program, path_dependencies));
    }
    let mut written = String::from(key);
    for name in &linked {
        written.push('\n');
        written.push_str(name);
    }
    written.push('\n');
    let partial = rawr.join(format!("{LINKED}.partial"));
    let _ = std::fs::create_dir_all(rawr)
        .and_then(|()| std::fs::write(&partial, written))
        .and_then(|()| std::fs::rename(&partial, &file));
    linked.into_iter().collect()
}

/// The names among `path_dependencies` of the program's direct path
/// dependencies one of whose generic items its reach touches.
fn touched(program: &Program, path_dependencies: &[ImmutableString]) -> Vec<ImmutableString> {
    let Some(graph) = super::located::graph(program.manifest()) else {
        return Vec::new();
    };
    let Some(root) = graph.root_package() else {
        return Vec::new();
    };
    let dependencies = graph
        .dependencies_of(root)
        .filter(|(_, index)| graph.package(*index).source.is_none())
        .filter_map(|(name, index)| {
            let alias = path_dependencies
                .iter()
                .find(|known| known.replace('-', "_") == name)?;
            Some((alias.clone(), graph.package(index).id.clone()))
        })
        .collect::<Vec<_>>();
    if dependencies.is_empty() {
        return Vec::new();
    }
    let Some(crates) = Crates::new(graph.clone(), &program.modules(), None) else {
        return Vec::new();
    };
    let reach = Reach::of(&crates);
    let generic = reach
        .items
        .iter()
        .filter(|item| item.generic)
        .map(|item| item.canonical.package.as_str())
        .collect::<BTreeSet<_>>();
    dependencies
        .into_iter()
        .filter(|(_, id)| generic.contains(id.as_str()))
        .map(|(name, _)| name)
        .collect()
}
