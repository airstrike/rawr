//! The runner's canonical copy of a crate rawr reads generic code from
//! (D1120.3): the crate as it is written, its visibility its own, with a
//! generated child `__rawr` in each module that holds the forwarders of
//! the module's concrete items other crates can't name
//! (`bound::forwarders`) and each struct's field places
//! (`bound::places`, D1193.2), and a hidden `__rawr_registry` at its root that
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

use super::index::package::{Kind, Package, Visibility};
use crate::rust::FIELD_PACKAGE;
use rawr_resolve::project::polyglot::{self, Token};
use rawr_runtime::naming::{ITEMS, REGISTRY};

/// The copy's format: a change to the text it generates takes a new one,
/// so a copy of an older format is never shared.
pub(crate) const FORMAT: u32 = 44;

/// The generated child of each module.
const CHILD: &str = "__rawr";

/// The dependency tables of a manifest or of one `target.<cfg>` table.
const DEPENDENCIES: [&str; 3] = ["dependencies", "build-dependencies", "dev-dependencies"];

/// The files of the copy in `directory` of the path crate at
/// `crate_directory`, each with its text: every file of the crate but
/// its `target`, its manifest's path dependencies absolute and its
/// library's modules instrumented. A file that is no text is left out.
/// A path dependency on a crate of `opened`, by its canonical directory,
/// names that crate's copy instead.
///
/// # Errors
///
/// When a directory of the crate can't be read.
pub(crate) fn files(
    crate_directory: &Path,
    directory: &Path,
    opened: &[(PathBuf, PathBuf)],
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
                        documented(&manifest(&text, crate_directory, opened))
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
/// its workspace's manifest included, and costs no copy of it. A git
/// checkout's tree, from `git`, names a sibling by its git source, as
/// Cargo reads a path dependency within a checkout ([`Git::named`]).
///
/// # Errors
///
/// When a directory can't be read, or a link or file written.
pub(crate) fn linked(
    source: &Path,
    destination: &Path,
    instrumented: &BTreeMap<PathBuf, String>,
    git: Option<&Git>,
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
                let text = std::fs::read_to_string(&original)?;
                let text = match text.parse::<DocumentMut>() {
                    Ok(mut document) => {
                        warned(&mut document);
                        fielded(&mut document);
                        rooted(&mut document, source, destination, &from);
                        if let Some(git) = git {
                            git.named(&mut document, source, &from);
                        }
                        document.to_string()
                    }
                    Err(_) => text,
                };
                written(&copy, documented(&text).as_bytes())?;
            } else if copy.symlink_metadata().is_err() {
                link(&original, &copy)?;
            }
        }
    }
    Ok(())
}

/// The git source a checkout's tree comes from.
pub(crate) struct Git {
    url: String,
    commit: String,
}

impl Git {
    /// The git source of a package whose Cargo source is `source`,
    /// `git+URL?REFERENCE#COMMIT`: `None` for any other source.
    pub(crate) fn of(source: &str) -> Option<Self> {
        let (located, commit) = source.strip_prefix("git+")?.rsplit_once('#')?;
        let end = located.find('?').unwrap_or(located.len());
        Some(Self {
            url: located[..end].to_owned(),
            commit: commit.to_owned(),
        })
    }

    /// `document`, the manifest in `directory` of the checkout at `tree`,
    /// with each path dependency on a package of the tree named by this
    /// git source at its commit. Cargo reads a path dependency within a
    /// checkout as one on the checkout's git source, so a project's
    /// `[patch]` of that source replaces it (?play's universe puts its own
    /// shell in place of iced's `iced_winit`). A path in the copy would
    /// name a second package of the same name and version, which no
    /// `[patch]` reaches. The program's `[patch]` names each package of
    /// the tree its graph holds by its copy.
    fn named(&self, document: &mut DocumentMut, tree: &Path, directory: &Path) {
        let within = |dependency: &mut dyn TableLike| {
            let Some(path) = dependency.get("path").and_then(Item::as_str) else {
                return;
            };
            if !lexical(&directory.join(path)).starts_with(tree) {
                return;
            }
            dependency.remove("path");
            dependency.insert("git", toml_edit::value(self.url.as_str()));
            dependency.insert("rev", toml_edit::value(self.commit.as_str()));
        };
        let tables = |table: &mut dyn TableLike| {
            for key in DEPENDENCIES {
                let Some(dependencies) = table.get_mut(key).and_then(Item::as_table_like_mut)
                else {
                    continue;
                };
                for (_, dependency) in dependencies.iter_mut() {
                    if let Some(dependency) = dependency.as_table_like_mut() {
                        within(dependency);
                    }
                }
            }
        };
        tables(document.as_table_mut());
        if let Some(targets) = document.get_mut("target").and_then(Item::as_table_like_mut) {
            for (_, target) in targets.iter_mut() {
                if let Some(target) = target.as_table_like_mut() {
                    tables(target);
                }
            }
        }
        let inherited = document
            .get_mut("workspace")
            .and_then(Item::as_table_like_mut)
            .and_then(|workspace| workspace.get_mut("dependencies"))
            .and_then(Item::as_table_like_mut);
        if let Some(inherited) = inherited {
            for (_, dependency) in inherited.iter_mut() {
                if let Some(dependency) = dependency.as_table_like_mut() {
                    within(dependency);
                }
            }
        }
    }
}

/// `path` with its `.` and `..` components taken away, as text.
fn lexical(path: &Path) -> PathBuf {
    let mut normal = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normal.pop();
            }
            component => normal.push(component),
        }
    }
    normal
}

/// `document`, the manifest of the package in `directory` of the tree at
/// `tree`, copied to `copy`, with its workspace's root named when the
/// tree holds it, as `package.workspace` names it: Cargo then reads that
/// root whatever directory holds the copy. Unnamed, Cargo looks above the
/// package for it, and takes a workspace it read already above the copy's
/// own, as rawr's own is above a home in its `target`. The root is named
/// by its copy's path, which holds no `..` for the importer to refuse.
fn rooted(document: &mut DocumentMut, tree: &Path, copy: &Path, directory: &Path) {
    if document.contains_key("workspace") {
        return;
    }
    let Some(package) = document
        .get_mut("package")
        .and_then(Item::as_table_like_mut)
    else {
        return;
    };
    if package.contains_key("workspace") {
        return;
    }
    let Ok(below) = directory.strip_prefix(tree) else {
        return;
    };
    // The nearest directory above the package, within the tree, whose
    // manifest declares a workspace, as Cargo looks for one.
    for ancestor in directory.ancestors().skip(1) {
        let Ok(within) = ancestor.strip_prefix(tree) else {
            return;
        };
        let Some(workspace) = std::fs::read_to_string(ancestor.join("Cargo.toml"))
            .ok()
            .and_then(|text| text.parse::<DocumentMut>().ok())
            .and_then(|root| root.get("workspace").cloned())
        else {
            continue;
        };
        // A package the root excludes is a root of its own, as Cargo
        // reads it.
        let member = below.strip_prefix(within).unwrap_or(below);
        let excluded = workspace
            .get("exclude")
            .and_then(Item::as_array)
            .is_some_and(|excluded| {
                excluded
                    .iter()
                    .filter_map(toml_edit::Value::as_str)
                    .any(|path| member.starts_with(path))
            });
        if !excluded {
            let root = if within.as_os_str().is_empty() {
                copy.to_path_buf()
            } else {
                copy.join(within)
            };
            package.insert("workspace", toml_edit::value(root.display().to_string()));
        }
        return;
    }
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
    let read = |file: &Path| std::fs::read_to_string(file).ok().map(std::sync::Arc::from);
    let package = Package::read(&root, &read);
    let unnamed = unnamed(&package);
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
            package
                .modules
                .iter()
                .find(|child| {
                    child.file != module.file
                        && child.path.len() == module.path.len() + relative.len()
                        && child.path.starts_with(&module.path)
                        && child.path[module.path.len()..]
                            .iter()
                            .zip(relative)
                            .all(|(segment, relative)| segment == relative)
                        && child.file.is_file()
                })
                .map(|child| {
                    std::fs::read_to_string(&child.file)
                        .map(|text| own_cfgs(&text))
                        .unwrap_or_default()
                })
        };
        let unnamed = |relative: &[&str]| {
            let mut path = module.path.clone();
            path.extend(relative.iter().map(|segment| (*segment).to_owned()));
            unnamed.contains(&path)
        };
        instrumented.insert(
            module.file.clone(),
            file(&text, index == 0, &children, &unnamed),
        );
        // A file a `cfg_attr` of the module's declaration names in place of
        // the one the index read is the module where that `cfg` holds, so
        // it gains the same child, which its parent's names.
        for alternate in alternates(&package, index) {
            if instrumented.contains_key(&alternate) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&alternate) else {
                continue;
            };
            instrumented.insert(alternate, file(&text, false, &children, &unnamed));
        }
    }
    instrumented
}

/// Each file but its own that a `cfg_attr(.., path = "..")` of the
/// declaration of the module at `index` of `package` names, as time's
/// `#[cfg_attr(target_family = "unix", path = "unix.rs")] mod imp;` names
/// the file rustc reads on unix. A path is read from its declaring file's
/// directory, as a `#[path]`'s is.
fn alternates(package: &Package, index: usize) -> Vec<PathBuf> {
    let module = &package.modules[index];
    let Some(parent) = module.parent.map(|parent| &package.modules[parent]) else {
        return Vec::new();
    };
    let Some(declaration) = parent
        .items
        .iter()
        .find(|item| item.kind == Kind::Module && item.module == Some(index))
    else {
        return Vec::new();
    };
    let Some(text) = std::fs::read_to_string(&parent.file)
        .ok()
        .and_then(|text| text.get(declaration.bytes.clone()).map(str::to_owned))
    else {
        return Vec::new();
    };
    let base = parent.file.parent().unwrap_or(Path::new(""));
    let tokens = polyglot::placed(&text);
    let mut files = Vec::new();
    let mut depth = 0_usize;
    let mut within = None;
    for (at, (token, _)) in tokens.iter().enumerate() {
        match token {
            Token::Ident("cfg_attr", _) if within.is_none() => within = Some(depth),
            Token::Punct(b'(') => depth += 1,
            Token::Punct(b')') => {
                depth = depth.saturating_sub(1);
                if within == Some(depth) {
                    within = None;
                }
            }
            Token::Ident("path", _) if within.is_some_and(|outer| depth == outer + 1) => {
                if let (Some((Token::Punct(b'='), _)), Some((Token::Str(written), _))) =
                    (tokens.get(at + 1), tokens.get(at + 2))
                {
                    let file = base.join(written);
                    if file != module.file && file.is_file() && !files.contains(&file) {
                        files.push(file);
                    }
                }
            }
            _ => {}
        }
    }
    files
}

/// The path of each module of `package` another crate can't name, as
/// rustc resolves it: one its parent declares other than `pub`, or a child
/// of such a module. A parent's public glob of it (`mod helpers; pub use
/// helpers::*;`) gives its items, not its name: cosmic-text's `edit` is
/// globbed into the root and `edit::editor` into `edit`, and a program
/// module of `editor` reaches its items through the registry.
fn unnamed(package: &Package) -> std::collections::BTreeSet<Vec<String>> {
    let mut unnamed = std::collections::BTreeSet::new();
    for (index, module) in package.modules.iter().enumerate() {
        let Some(parent) = module.parent else {
            continue;
        };
        let parent = &package.modules[parent];
        let declared = parent.items.iter().any(|item| {
            item.kind == Kind::Module
                && item.module == Some(index)
                && item.visibility == Visibility::Public
        });
        if unnamed.contains(&parent.path) || !declared {
            unnamed.insert(module.path.clone());
        }
    }
    unnamed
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
/// registry after that when it is its crate's root, its lints
/// [`relaxed`]. `children` gives the module at a path from the file's
/// module, when it has a file of its own that the copy instruments, that
/// file's own `#![cfg(..)]`s ([`own_cfgs`]), and `unnamed` says whether
/// another crate can't name it.
pub(crate) fn file(
    text: &str,
    root: bool,
    children: &dyn Fn(&[&str]) -> Option<String>,
    unnamed: &dyn Fn(&[&str]) -> bool,
) -> String {
    let relaxed = relaxed(text);
    let text = relaxed.as_str();
    let tokens = polyglot::placed(text);
    let mut inserts = Vec::new();
    let body = module(text, &tokens, &[], children, unnamed, &mut inserts);
    let visibility = if root { "pub(crate)" } else { "pub(super)" };
    let mut instrumented = text.to_owned();
    inserts.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    for (at, inserted) in inserts {
        instrumented.insert_str(at, &inserted);
    }
    instrumented.push('\n');
    instrumented.push_str(&child(visibility, &body, unnamed(&[])));
    if root {
        // A crate of the 2015 edition reaches the field crate by its root's
        // item, as every module's child names it, `::__rawr_field`.
        let _ = write!(
            instrumented,
            "#[doc(hidden)]\n#[allow(warnings, missing_docs)]\npub mod {REGISTRY} {{ pub use crate::{CHILD}::*; }}\n#[doc(hidden)]\n#[allow(unused_extern_crates)]\nextern crate {FIELD_ALIAS};\n"
        );
    }
    instrumented
}

/// `text` with each inner attribute that denies or forbids lints warning
/// of them instead, in as many bytes, so the file's positions stay its
/// own. A lint says how a crate is written, never what it runs, and the
/// copy's generated items are written as the crate never is: its
/// `#![deny(missing_docs)]` would fail a module's [`ITEMS`], and its
/// `#![forbid(unsafe_code)]` a wrapper's casts, which no `allow` lifts. A
/// level under `cfg_attr` is one too, as pulldown-cmark's
/// `#![cfg_attr(not(feature = "simd"), forbid(unsafe_code))]`.
fn relaxed(text: &str) -> String {
    let tokens = polyglot::placed(text);
    let mut relaxed = text.to_owned();
    let mut index = 0;
    while index + 2 < tokens.len() {
        let (Token::Punct(b'#'), Token::Punct(b'!'), Token::Punct(b'[')) =
            (tokens[index].0, tokens[index + 1].0, tokens[index + 2].0)
        else {
            index += 1;
            continue;
        };
        // Each level the attribute names, before its closing `]`.
        let mut depth = 0_usize;
        let mut at = index + 2;
        while let Some((token, start)) = tokens.get(at) {
            match token {
                Token::Punct(b'[' | b'(') => depth += 1,
                Token::Punct(b']' | b')') => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Token::Ident(level @ ("deny" | "forbid"), _)
                    if tokens.get(at + 1).map(|(token, _)| *token) == Some(Token::Punct(b'(')) =>
                {
                    let warned = if *level == "deny" { "warn" } else { "warn  " };
                    relaxed.replace_range(*start..*start + level.len(), warned);
                }
                _ => {}
            }
            at += 1;
        }
        index = at + 1;
    }
    relaxed
}

/// The body of the generated child of the module whose items `tokens`
/// holds, at `path` from the file's module: its forwarders, and a module
/// for each child module that names that child's own. Each inline
/// module's own child goes into `inserts`, before its closing brace.
fn module(
    text: &str,
    tokens: &[(Token<'_>, usize)],
    path: &[&str],
    children: &dyn Fn(&[&str]) -> Option<String>,
    unnamed: &dyn Fn(&[&str]) -> bool,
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
    // Each struct's field places follow the forwarders. They are no
    // forwarders a body's demand names (`bound::forwarder_names`): a field
    // is a place, never an API item (D1144.2, D1193.2).
    let mut written = super::bound::forwarders(text, tokens);
    written.push_str(&super::bound::places(text, tokens));
    let mut body = through_parent(&written, &declared);
    for item in polyglot::module_items(text, tokens) {
        let ("mod", Some(name)) = (item.keyword, item.name) else {
            continue;
        };
        let mut at = path.to_vec();
        at.push(name);
        let inline = item.header.end < item.end
            && tokens[item.header.end].0 == Token::Punct(b'{')
            && tokens[item.end].0 == Token::Punct(b'}');
        // A module file's own `#![cfg(..)]` holds of its whole module, so
        // the module that names its child is compiled where it is.
        let own = if inline {
            let inner = &tokens[item.header.end + 1..item.end];
            let inner_body = module(text, inner, &at, children, unnamed, inserts);
            inserts.push((
                tokens[item.end].1,
                child("pub(super)", &inner_body, unnamed(&at)),
            ));
            String::new()
        } else if let Some(own) = children(&at) {
            own
        } else {
            continue;
        };
        let cfgs = super::bound::cfgs(text, tokens, &item) + own.as_str();
        let name = super::bound::spelled(name);
        let _ = writeln!(
            body,
            "{cfgs}pub mod {name} {{ pub use super::super::{name}::{CHILD}::*; }}"
        );
    }
    body
}

/// The `#![cfg(..)]`s a module file starts with, each as the outer
/// `#[cfg(..)]` it is of the module, on a line of its own.
fn own_cfgs(text: &str) -> String {
    let tokens = polyglot::placed(text);
    let mut written = String::new();
    let mut index = 0;
    while let (Some((Token::Punct(b'#'), _)), Some((Token::Punct(b'!'), _))) =
        (tokens.get(index), tokens.get(index + 1))
    {
        let Some(close) = super::bound::attribute_close(&tokens, index) else {
            break;
        };
        if matches!(tokens.get(index + 3), Some((Token::Ident("cfg", _), _))) {
            written.push('#');
            written.push_str(&text[tokens[index + 2].1..=tokens[close].1]);
            written.push('\n');
        }
        index = close + 1;
    }
    written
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
            // A raw name's `r#` is its own (`r#type::TypeInfo`).
            let start = if body[..*at].ends_with("r#") {
                *at - 2
            } else {
                *at
            };
            through.push_str(&body[copied..start]);
            through.push_str("super::");
            copied = start;
        }
    }
    through.push_str(&body[copied..]);
    through
}

/// A module's generated child, of `visibility`, holding `body`. Its
/// wrappers' casts are its only unsafe code, which a crate's denied
/// `unsafe_code` allows there. With `items`, for a module no other crate
/// can name, as iced's `mod error;`, its [`ITEMS`] re-exports the module's
/// public items, their one route. A module another crate names has none,
/// so its items keep the paths they are named by.
fn child(visibility: &str, body: &str, items: bool) -> String {
    let items = if items {
        format!("pub mod {ITEMS} {{ pub use super::super::*; }}\n")
    } else {
        String::new()
    };
    format!(
        "#[doc(hidden)]\n#[allow(warnings, missing_docs, non_snake_case, unused, unsafe_code, clippy::all)]\n{visibility} mod {CHILD} {{\n#[allow(unused_imports)]\nuse super::*;\n{items}{body}}}\n"
    )
}

/// `text`, the crate's manifest, with each relative `path` of a dependency
/// joined to `crate_directory`, the directory it is relative to.
/// The manifest `text` with each `missing_docs` level it sets allowed,
/// in its package's lints and its workspace's. A module's [`ITEMS`]
/// exports public items the crate as written keeps to itself, which that
/// lint then asks for documentation, as iced's workspace denies it.
fn documented(text: &str) -> String {
    let Ok(mut document) = text.parse::<DocumentMut>() else {
        return text.to_owned();
    };
    let mut changed = false;
    for path in [&["lints", "rust"][..], &["workspace", "lints", "rust"]] {
        let mut table = Some(document.as_table_mut() as &mut dyn TableLike);
        for key in path {
            table = table.and_then(|table| table.get_mut(key)?.as_table_like_mut());
        }
        if let Some(table) = table
            && table.contains_key("missing_docs")
        {
            table.insert("missing_docs", toml_edit::value("allow"));
            changed = true;
        }
    }
    if changed {
        document.to_string()
    } else {
        text.to_owned()
    }
}

fn manifest(text: &str, crate_directory: &Path, opened: &[(PathBuf, PathBuf)]) -> String {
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
                let joined = crate_directory.join(path);
                let original = std::fs::canonicalize(&joined).unwrap_or_else(|_| joined.clone());
                let written = match opened.iter().find(|(linked, _)| *linked == original) {
                    Some((_, copy)) => copy.clone(),
                    None if Path::new(path).is_absolute() => continue,
                    None => joined,
                };
                dependency.insert("path", toml_edit::value(written.display().to_string()));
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
    warned(&mut document);
    fielded(&mut document);
    document.to_string()
}

/// The name a copy depends on rawr's field crate by, which its modules'
/// children mint each field's token from (`bound::minted`, D1194.1).
pub(crate) const FIELD_ALIAS: &str = "__rawr_field";

/// `document`, a package's manifest, depending on rawr's field crate as
/// [`FIELD_ALIAS`] at any version: the build that compiles the copy
/// patches the crate in (`rust::Layout::field_patch`), so the copy names
/// no path of rawr's and stays one copy for every rawr. A manifest with
/// no package, a workspace's own, is left as it is.
fn fielded(document: &mut DocumentMut) {
    if !document.contains_key("package") {
        return;
    }
    let dependencies = document
        .entry("dependencies")
        .or_insert_with(toml_edit::table)
        .as_table_like_mut();
    if let Some(dependencies) = dependencies {
        let mut dependency = toml_edit::InlineTable::new();
        dependency.insert("package", FIELD_PACKAGE.into());
        dependency.insert("version", "*".into());
        dependencies.insert(
            FIELD_ALIAS,
            Item::Value(toml_edit::Value::InlineTable(dependency)),
        );
    }
}

/// `document`, a copy's manifest, with each `[lints]` level that denies or
/// forbids warning instead, as [`relaxed`] makes an inner attribute's: the
/// copy's generated items are written as the crate never is, and no
/// `allow` lifts a `forbid`.
fn warned(document: &mut DocumentMut) {
    let workspace = document
        .get_mut("workspace")
        .and_then(Item::as_table_like_mut)
        .and_then(|workspace| workspace.get_mut("lints"))
        .and_then(Item::as_table_like_mut);
    if let Some(lints) = workspace {
        warned_levels(lints);
    }
    if let Some(lints) = document.get_mut("lints").and_then(Item::as_table_like_mut) {
        warned_levels(lints);
    }
}

/// `lints`, a `[lints]` table, with each level that denies or forbids
/// warning instead.
fn warned_levels(lints: &mut dyn TableLike) {
    for (_, tool) in lints.iter_mut() {
        let Some(tool) = tool.as_table_like_mut() else {
            continue;
        };
        for (_, lint) in tool.iter_mut() {
            let level = match lint.as_table_like_mut() {
                Some(table) => table.get_mut("level"),
                None => Some(lint),
            };
            if let Some(level) = level
                && matches!(level.as_str(), Some("deny" | "forbid"))
            {
                *level = toml_edit::value("warn");
            }
        }
    }
}

#[cfg(test)]
mod tests;
