//! The concrete items the runner is prepared with from a program's first
//! start (D1120.5): each one a generic body of a linked crate (`linked`)
//! names, so a later save that runs such a body from source finds its
//! native callees already in the runner. A crate module's program module
//! binds only these (`bound::functions`), never every concrete item it
//! holds.
//!
//! The set is a function of the linked crates' configuration, computed
//! once and kept under rawr's home ([`key`]), so every project with the
//! same configuration shares it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::index::scope::Crates;
use super::interpreted::Program;
use super::linked::Linked;
use super::reach::Reach;
use super::Prepared;
use crate::ImmutableString;

/// The format of a prepared set's file, which [`key`] covers.
const FORMAT: u32 = 7;

/// The items the runner of `program`, whose linked crates are `linked`, is
/// prepared with: read from rawr's home when this configuration's set is
/// there, else computed and kept there.
pub(crate) fn prepared(program: &Program, linked: &Linked) -> Prepared {
    if linked.path.is_empty() && linked.trees.is_empty() {
        return Prepared::default();
    }
    let Some(graph) = super::located::graph(program.manifest()) else {
        return Prepared::default();
    };
    let Some(root) = graph.root_package() else {
        return Prepared::default();
    };
    // Each linked package by its index, and the program's path to its
    // root: the name the program writes it by, else its library's.
    let mut within = BTreeSet::new();
    let mut roots = BTreeMap::new();
    for (name, index) in graph.dependencies_of(root) {
        if graph.package(index).source.is_none()
            && linked
                .path
                .iter()
                .any(|alias| alias.replace('-', "_") == name)
        {
            within.insert(index);
            roots.insert(index, ImmutableString::from(name));
        }
    }
    for id in &linked.trees {
        if let Some(index) = graph.index_of(id)
            && let Some((library, _)) = graph.library(index)
        {
            within.insert(index);
            roots
                .entry(index)
                .or_insert_with(|| ImmutableString::from(library));
        }
    }
    let file = crate::package::manifest::script::home()
        .join("prepared")
        .join(key(&graph, &within));
    if let Ok(text) = std::fs::read_to_string(&file) {
        return read(&text);
    }
    let started = std::time::Instant::now();
    let Some(crates) = Crates::new(graph.clone(), &program.modules(), None) else {
        return Prepared::default();
    };
    let reach = Reach::prepared(&crates, &within);
    let mut prepared = Prepared::default();
    // A trait impl's member is reached with its impl, as a call through
    // the trait selects it; a destructor's never is called (E0040).
    // A crate's root is never a program module (`load_crate_sources`),
    // so its items are left out, and so are an inline module's: a program
    // module of one holds its own items alone, but its imports name what
    // no facade holds (`use parts::geometry::{path, Frame, Path}`).
    let own_file = |item: &super::reach::Reached| {
        let Some(last) = item.canonical.module.last() else {
            return false;
        };
        let stem = item.file.file_stem().and_then(|stem| stem.to_str());
        stem == Some(last.as_str())
            || (stem == Some("mod")
                && item
                    .file
                    .parent()
                    .and_then(Path::file_name)
                    .is_some_and(|name| name == last.as_str()))
    };
    for item in reach.items.iter().filter(|item| {
        !item.generic
            && item.trait_impl != Some(super::reach::TraitImpl::Destructor)
            && own_file(item)
    }) {
        let Some(index) = graph.index_of(&item.canonical.package) else {
            continue;
        };
        let Some(crate_root) = roots.get(&index) else {
            continue;
        };
        let path = std::iter::once(crate_root.clone())
            .chain(
                item.canonical
                    .module
                    .iter()
                    .map(|segment| segment.as_str().into()),
            )
            .collect::<Box<[_]>>();
        prepared
            .modules
            .entry(path)
            .or_default()
            .insert(item.canonical.name.clone());
    }
    let direct = graph
        .dependencies_of(root)
        .map(|(name, _)| name.to_string())
        .collect::<BTreeSet<_>>();
    // Each generic item the walk reaches in a module another crate can
    // name, by the program's path to it, as a program module that runs a
    // body naming it from source names it.
    for item in reach
        .items
        .iter()
        .filter(|item| item.generic && item.trait_impl.is_none() && own_file(item))
    {
        let Some((index, crate_root)) = graph
            .index_of(&item.canonical.package)
            .and_then(|index| Some((index, roots.get(&index)?)))
        else {
            continue;
        };
        let module = std::iter::once(crate_root.clone())
            .chain(
                item.canonical
                    .module
                    .iter()
                    .map(|segment| segment.as_str().into()),
            )
            .collect::<Vec<_>>();
        if graph.nameable(&module) {
            // An inherent impl's member by its type, as `Held::new`.
            let name = match item.canonical.name.split_once("::") {
                Some((at, member)) if at.starts_with("impl#") => {
                    let Some(owner) = at["impl#".len()..]
                        .parse::<usize>()
                        .ok()
                        .and_then(|at| inherent_owner(&crates, index, &item.canonical.module, at))
                    else {
                        continue;
                    };
                    format!("{owner}::{member}")
                }
                _ => item.canonical.name.clone(),
            };
            // A crate the program names by no dependency of its own is
            // named by its hidden one (`located::hidden_name`).
            let alias = if direct.contains(crate_root.as_str()) {
                crate_root.clone()
            } else {
                super::located::hidden_name(crate_root)
            };
            let mut path = std::iter::once(alias.as_str())
                .chain(module[1..].iter().map(ImmutableString::as_str))
                .collect::<Vec<_>>()
                .join("::");
            path.push_str("::");
            path.push_str(&name);
            prepared.paths.insert(path);
        }
    }
    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
        let left_out = reach
            .items
            .iter()
            .filter(|item| !item.generic && !own_file(item))
            .count();
        eprintln!(
            "rawr: the runner's prepared items were found in {:.1} s: {} in {} modules, \
             {left_out} of crate roots and inline modules left out, {} generic paths",
            started.elapsed().as_secs_f64(),
            prepared.modules.values().map(BTreeSet::len).sum::<usize>(),
            prepared.modules.len(),
            prepared.paths.len()
        );
    }
    let partial = file.with_extension("partial");
    let _ = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&partial, written(&prepared)))
        .and_then(|()| std::fs::rename(&partial, &file));
    prepared
}

/// The type the `at`th impl of the module at `module` of the package at
/// `index` is for, when it is an inherent impl of a named type.
fn inherent_owner(crates: &Crates, index: usize, module: &[String], at: usize) -> Option<String> {
    let package = crates.package(index);
    let impl_ = package
        .modules
        .iter()
        .find(|own| own.path == module)?
        .impls
        .get(at)?;
    impl_.trait_path.is_none().then_some(())?;
    impl_.self_path.as_ref()?.last().cloned()
}

/// The key of the prepared set of the packages `within` of `graph`: the
/// set's format, the target, the graph's every package id with the
/// features Cargo resolved for each linked one, and the text of each file
/// of a linked path package, whose id doesn't pin its content as a
/// registry version's or a git commit's does.
fn key(graph: &super::located::Graph, within: &BTreeSet<usize>) -> String {
    use sha2::Digest as _;
    let mut digest = sha2::Sha256::new();
    digest.update(FORMAT.to_le_bytes());
    // The measurement switches give another set (D1122.4, D1123.3).
    for switch in ["RAWR_LINK_CONFIGURED", "RAWR_PREPARED_NAMEABLE"] {
        if std::env::var_os(switch).is_some_and(|on| on == "1") {
            digest.update(switch);
        }
    }
    digest.update(super::canonical::FORMAT.to_le_bytes());
    digest.update(std::env::consts::ARCH);
    digest.update(std::env::consts::OS);
    if let Some(toolchain) = std::env::var_os("RUSTUP_TOOLCHAIN") {
        digest.update(toolchain.as_encoded_bytes());
    }
    for id in graph.package_ids() {
        digest.update(id.as_bytes());
        digest.update([0]);
    }
    for &index in within {
        let package = graph.package(index);
        digest.update(package.id.as_bytes());
        for feature in graph.features_of(index) {
            digest.update(feature.as_bytes());
            digest.update([1]);
        }
        if package.source.is_none() {
            sources(&package.directory.join("src"), &mut digest);
        }
    }
    digest.finalize()[..16]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Each Rust file under `directory`, by its path and text, into `digest`.
fn sources(directory: &Path, digest: &mut sha2::Sha256) {
    use sha2::Digest as _;
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut entries = entries
        .flatten()
        .map(|entry| entry.path())
        .collect::<Vec<_>>();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            sources(&path, digest);
        } else if path.extension().is_some_and(|extension| extension == "rs")
            && let Ok(text) = std::fs::read(&path)
        {
            digest.update(path.as_os_str().as_encoded_bytes());
            digest.update([0]);
            digest.update(&text);
        }
    }
}

/// `prepared` as its file holds it: one item per line, its module's path
/// and its name apart by a tab.
fn written(prepared: &Prepared) -> String {
    let mut text = String::new();
    for (path, names) in &prepared.modules {
        let module = path
            .iter()
            .map(ImmutableString::as_str)
            .collect::<Vec<_>>()
            .join("::");
        for name in names {
            text.push_str(&module);
            text.push('\t');
            text.push_str(name);
            text.push('\n');
        }
    }
    for path in &prepared.paths {
        text.push_str(path);
        text.push('\n');
    }
    text
}

/// The prepared set a file holds ([`written`]).
fn read(text: &str) -> Prepared {
    let mut prepared = Prepared::default();
    for line in text.lines() {
        let Some((module, name)) = line.split_once('\t') else {
            prepared.paths.insert(line.to_owned());
            continue;
        };
        let path = module.split("::").map(ImmutableString::from).collect();
        prepared
            .modules
            .entry(path)
            .or_default()
            .insert(name.to_owned());
    }
    prepared
}
