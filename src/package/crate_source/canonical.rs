//! The runner's canonical copy of a crate rawr reads generic code from
//! (D1120.3): the crate as it is written, its visibility its own, with a
//! generated child `__rawr` in each module that holds the forwarders of
//! the module's concrete items other crates can't name
//! (`bound::forwarders`), and a hidden `__rawr_registry` at its root that
//! joins them, each module's at its path. Each parent's `__rawr` names
//! its children's, so the chain reaches the root without changing any
//! written item's visibility. The copy is a function of the crate's
//! source alone, never of what a program reaches of it, so one copy
//! serves every program and every round of one.
//!
//! The generated text follows each file's own, so the file's positions
//! stay its own.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item, TableLike};

use super::index::package::Package;
use super::REGISTRY;
use crate::package::polyglot::{self, Token};

/// The copy's format: a change to the text it generates takes a new one,
/// so a copy of an older format is never shared.
pub(crate) const FORMAT: u32 = 4;

/// The generated child of each module.
const CHILD: &str = "__rawr";

/// The dependency tables of a manifest or of one `target.<cfg>` table.
const DEPENDENCIES: [&str; 3] = ["dependencies", "build-dependencies", "dev-dependencies"];

/// The files of the copy in `directory` of the path crate at
/// `crate_directory`, each with its text: every file of the crate but
/// its `target`, its manifest's path dependencies absolute and its
/// library's modules instrumented. A file that is no text is left out.
///
/// # Errors
///
/// When a directory of the crate can't be read.
pub(crate) fn files(
    crate_directory: &Path,
    directory: &Path,
) -> std::io::Result<Vec<(PathBuf, String)>> {
    let mut instrumented = instrumented(crate_directory);
    let mut files = Vec::new();
    let mut pending = vec![crate_directory.to_path_buf()];
    while let Some(at) = pending.pop() {
        for entry in std::fs::read_dir(&at)? {
            let path = entry?.path();
            let Ok(relative) = path.strip_prefix(crate_directory) else {
                continue;
            };
            if path.is_dir() {
                if relative != Path::new("target") {
                    pending.push(path);
                }
                continue;
            }
            let text = match instrumented.remove(&path) {
                Some(text) => text,
                None => {
                    let Ok(text) = std::fs::read_to_string(&path) else {
                        continue;
                    };
                    if relative == Path::new("Cargo.toml") {
                        manifest(&text, crate_directory)
                    } else {
                        text
                    }
                }
            };
            files.push((directory.join(relative), text));
        }
    }
    Ok(files)
}

/// The copy at `destination` of the package source tree at `source`, a git
/// checkout's root or a registry package: its directories its own, each
/// file of `instrumented` written with its text, and every other file a
/// link to the original, so the copy is the package as Cargo reads it,
/// its workspace's manifest included, and costs no copy of it.
///
/// # Errors
///
/// When a directory can't be read, or a link or file written.
pub(crate) fn linked(
    source: &Path,
    destination: &Path,
    instrumented: &BTreeMap<PathBuf, String>,
) -> std::io::Result<()> {
    let mut pending = vec![(source.to_path_buf(), destination.to_path_buf())];
    while let Some((from, to)) = pending.pop() {
        std::fs::create_dir_all(&to)?;
        for entry in std::fs::read_dir(&from)? {
            let entry = entry?;
            let name = entry.file_name();
            if name == "target" || name == ".git" {
                continue;
            }
            let (original, copy) = (entry.path(), to.join(&name));
            if entry.file_type()?.is_dir() {
                pending.push((original, copy));
            } else if let Some(text) = instrumented.get(&original) {
                written(&copy, text.as_bytes())?;
            } else if name == "Cargo.toml" {
                // Cargo names a package by its manifest's real path.
                written(&copy, &std::fs::read(&original)?)?;
            } else if copy.symlink_metadata().is_err() {
                link(&original, &copy)?;
            }
        }
    }
    Ok(())
}

/// `bytes` at `copy`, in place of a link or an older text.
fn written(copy: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::read(copy).ok().as_deref() == Some(bytes) {
        return Ok(());
    }
    if copy.symlink_metadata().is_ok() {
        std::fs::remove_file(copy)?;
    }
    std::fs::write(copy, bytes)
}

/// A link at `copy` to the file `original`, or a copy of it where links
/// need privileges.
fn link(original: &Path, copy: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    return std::os::unix::fs::symlink(original, copy);
    #[cfg(not(unix))]
    return std::fs::copy(original, copy).map(|_| ());
}

/// The instrumented text of each module file of the library of the
/// package at `directory`, by the file's path: none for a package with no
/// library, or a proc-macro one, which exports no other item.
pub(crate) fn instrumented(directory: &Path) -> BTreeMap<PathBuf, String> {
    let Some(root) = library_root(directory) else {
        return BTreeMap::new();
    };
    let read = |file: &Path| std::fs::read_to_string(file).ok().map(std::rc::Rc::from);
    let package = Package::read(&root, &read);
    let mut instrumented = BTreeMap::new();
    for (index, module) in package.modules.iter().enumerate() {
        let inline = module
            .parent
            .is_some_and(|parent| package.modules[parent].file == module.file);
        if inline || instrumented.contains_key(&module.file) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&module.file) else {
            continue;
        };
        let children = |relative: &[&str]| {
            package.modules.iter().any(|child| {
                child.file != module.file
                    && child.path.len() == module.path.len() + relative.len()
                    && child.path.starts_with(&module.path)
                    && child.path[module.path.len()..]
                        .iter()
                        .zip(relative)
                        .all(|(segment, relative)| segment == relative)
                    && child.file.is_file()
            })
        };
        instrumented.insert(module.file.clone(), file(&text, index == 0, &children));
    }
    instrumented
}

/// The file of the library root of the package at `directory`, as its
/// manifest names it: `None` for a proc-macro library or none.
fn library_root(directory: &Path) -> Option<PathBuf> {
    let manifest = std::fs::read_to_string(directory.join("Cargo.toml")).ok()?;
    let document = manifest.parse::<DocumentMut>().ok()?;
    let library = document.get("lib").and_then(Item::as_table_like);
    let proc_macro = library
        .and_then(|library| {
            library
                .get("proc-macro")
                .or_else(|| library.get("proc_macro"))
        })
        .and_then(Item::as_bool)
        .unwrap_or(false);
    if proc_macro {
        return None;
    }
    let root = library
        .and_then(|library| library.get("path"))
        .and_then(Item::as_str)
        .map_or_else(|| directory.join("src/lib.rs"), |path| directory.join(path));
    root.is_file().then_some(root)
}

/// The module file `text` with its generated child after it, and the
/// registry after that when it is its crate's root. `children` says
/// whether the module at a path from the file's module has a file of its
/// own that the copy instruments.
pub(crate) fn file(text: &str, root: bool, children: &dyn Fn(&[&str]) -> bool) -> String {
    let tokens = polyglot::placed(text);
    let mut inserts = Vec::new();
    let body = module(text, &tokens, &[], children, &mut inserts);
    let visibility = if root { "pub(crate)" } else { "pub(super)" };
    let mut instrumented = text.to_owned();
    inserts.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    for (at, inserted) in inserts {
        instrumented.insert_str(at, &inserted);
    }
    instrumented.push('\n');
    instrumented.push_str(&child(visibility, &body));
    if root {
        let _ = write!(
            instrumented,
            "#[doc(hidden)]\n#[allow(warnings, missing_docs)]\npub mod {REGISTRY} {{ pub use crate::{CHILD}::*; }}\n"
        );
    }
    instrumented
}

/// The body of the generated child of the module whose items `tokens`
/// holds, at `path` from the file's module: its forwarders, and a module
/// for each child module that names that child's own. Each inline
/// module's own child goes into `inserts`, before its closing brace.
fn module(
    text: &str,
    tokens: &[(Token<'_>, usize)],
    path: &[&str],
    children: &dyn Fn(&[&str]) -> bool,
    inserts: &mut Vec<(usize, String)>,
) -> String {
    // The child declares a module of each child module's name, which
    // shadows the parent's in a forwarder's written types: those name the
    // parent's (`palette::Seed` in iced's `theme`).
    let declared = polyglot::module_items(text, tokens)
        .into_iter()
        .filter(|item| item.keyword == "mod")
        .filter_map(|item| item.name)
        .collect::<Vec<_>>();
    let mut body = through_parent(&super::bound::forwarders(text, tokens), &declared);
    for item in polyglot::module_items(text, tokens) {
        let ("mod", Some(name)) = (item.keyword, item.name) else {
            continue;
        };
        let mut at = path.to_vec();
        at.push(name);
        let inline = item.header.end < item.end
            && tokens[item.header.end].0 == Token::Punct(b'{')
            && tokens[item.end].0 == Token::Punct(b'}');
        if inline {
            let inner = &tokens[item.header.end + 1..item.end];
            let inner_body = module(text, inner, &at, children, inserts);
            inserts.push((tokens[item.end].1, child("pub(super)", &inner_body)));
        } else if !children(&at) {
            continue;
        }
        let cfgs = super::bound::cfgs(text, tokens, &item);
        let _ = writeln!(
            body,
            "{cfgs}pub mod {name} {{ pub use super::super::{name}::{CHILD}::*; }}"
        );
    }
    body
}

/// `body` with each path that starts at one of `modules` started at the
/// parent's (`super::`).
fn through_parent(body: &str, modules: &[&str]) -> String {
    if modules.is_empty() {
        return body.to_owned();
    }
    let tokens = polyglot::placed(body);
    let mut through = String::with_capacity(body.len());
    let mut copied = 0;
    for (index, (token, at)) in tokens.iter().enumerate() {
        let Token::Ident(name, _) = token else {
            continue;
        };
        let after_path = index >= 2
            && tokens[index - 1].0 == Token::Punct(b':')
            && tokens[index - 2].0 == Token::Punct(b':');
        let starts_path = matches!(
            tokens.get(index + 1..index + 3),
            Some([(Token::Punct(b':'), _), (Token::Punct(b':'), _)])
        );
        if !after_path && starts_path && modules.contains(name) {
            through.push_str(&body[copied..*at]);
            through.push_str("super::");
            copied = *at;
        }
    }
    through.push_str(&body[copied..]);
    through
}

/// A module's generated child, of `visibility`, holding `body`. Its
/// wrappers' casts are its only unsafe code, which a crate's denied
/// `unsafe_code` allows there.
fn child(visibility: &str, body: &str) -> String {
    format!(
        "#[doc(hidden)]\n#[allow(warnings, missing_docs, non_snake_case, unused, unsafe_code, clippy::all)]\n{visibility} mod {CHILD} {{\n#[allow(unused_imports)]\nuse super::*;\n{body}}}\n"
    )
}

/// `text`, the crate's manifest, with each relative `path` of a dependency
/// joined to `crate_directory`, the directory it is relative to.
fn manifest(text: &str, crate_directory: &Path) -> String {
    let Ok(mut document) = text.parse::<DocumentMut>() else {
        return text.to_owned();
    };
    let absolute = |table: &mut dyn TableLike| {
        for key in DEPENDENCIES {
            let Some(dependencies) = table.get_mut(key).and_then(Item::as_table_like_mut) else {
                continue;
            };
            for (_, dependency) in dependencies.iter_mut() {
                let Some(dependency) = dependency.as_table_like_mut() else {
                    continue;
                };
                let Some(path) = dependency.get("path").and_then(Item::as_str) else {
                    continue;
                };
                if Path::new(path).is_absolute() {
                    continue;
                }
                let joined = crate_directory.join(path).display().to_string();
                dependency.insert("path", toml_edit::value(joined));
            }
        }
    };
    absolute(document.as_table_mut());
    if let Some(targets) = document.get_mut("target").and_then(Item::as_table_like_mut) {
        for (_, target) in targets.iter_mut() {
            if let Some(target) = target.as_table_like_mut() {
                absolute(target);
            }
        }
    }
    document.to_string()
}

#[cfg(test)]
mod tests;
