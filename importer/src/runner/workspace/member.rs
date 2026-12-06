//! The runner's member crates (#1670), as the runner's build reads them:
//! where they are, which packages are the runner's, and how each member's
//! manifest and lock entry take the runner's dependencies but the packages
//! it leaves out, so every step that rewrites the runner's manifest or lock
//! (the mirror, the shared runtime, a member's version) reaches them too.

use std::collections::{BTreeMap, BTreeSet};

use toml_edit::{DocumentMut, Item, Table, TableLike};

/// The directory under the runner's root that holds them, which no
/// directory of a project's takes (`runner::mirror` places those).
pub const DIRECTORY: &str = "rawr-crates";

/// The runner's package. Each member's package begins with it.
pub const RUNNER: &str = "rawr-generated-runner";

/// The dependency tables a member takes from the runner's manifest.
const DEPENDENCIES: [&str; 3] = ["dependencies", "build-dependencies", "dev-dependencies"];

/// `[profile.dev.package."*"]` with `opt-level = 3` unless the project sets
/// one there: every package but the runner's own members, the resident
/// crates among them, builds optimized (D1148.4). A frame of iced's layout
/// takes 86 µs unoptimized and 8 µs optimized. The nightly's harness takes
/// the same profile, so a build script that reads its opt-level gives the
/// nightly what it gives the runner (D609.4).
pub fn resident_optimized(document: &mut DocumentMut) {
    let implicit = || {
        let mut table = Table::new();
        table.set_implicit(true);
        Item::Table(table)
    };
    let Some(packages) = document
        .entry("profile")
        .or_insert_with(implicit)
        .as_table_like_mut()
        .map(|profile| profile.entry("dev").or_insert_with(implicit))
        .and_then(Item::as_table_like_mut)
        .map(|dev| dev.entry("package").or_insert_with(implicit))
        .and_then(Item::as_table_like_mut)
    else {
        return;
    };
    let every = packages.entry("*").or_insert(Item::Table(Table::new()));
    if let Some(every) = every.as_table_like_mut()
        && !every.contains_key("opt-level")
    {
        every.insert("opt-level", toml_edit::value(3));
    }
}

/// Whether a lock entry is the runner's own package.
pub fn is_runner(package: &Table) -> bool {
    package.get("name").and_then(Item::as_str) == Some(RUNNER) && !package.contains_key("source")
}

/// Whether a lock entry is one of the runner's members.
fn is_member(package: &Table) -> bool {
    package
        .get("name")
        .and_then(Item::as_str)
        .is_some_and(|name| name.starts_with(RUNNER) && name != RUNNER)
        && !package.contains_key("source")
}

/// The file name of the runner's executable in the runner's `manifest`:
/// its binary's own name (`runner_manifest`), else its package's.
pub fn executable(manifest: &str) -> String {
    let named = manifest.parse::<DocumentMut>().ok().and_then(|document| {
        let target = document.get("bin")?.as_array_of_tables()?.iter().next()?;
        target.get("name")?.as_str().map(str::to_owned)
    });
    let name = named.unwrap_or_else(|| RUNNER.to_owned());
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// Whether `name` is the name of the runner's package or a member's,
/// as a lock entry names its package (no source).
pub fn is_runner_package(name: &str) -> bool {
    name.starts_with(RUNNER)
}

/// `path`, a file of the runner's, within its member's directory, when it
/// is a member's: `Cargo.toml` of `rawr-crates/base/Cargo.toml`.
pub fn file(path: &str) -> Option<&str> {
    let (_, file) = path
        .strip_prefix(DIRECTORY)?
        .strip_prefix('/')?
        .split_once('/')?;
    Some(file)
}

/// The packages each member's manifest of `manifests` leaves out, by the
/// member's package (`Member::manifest`).
pub fn exclusions<'a>(
    manifests: impl Iterator<Item = &'a DocumentMut>,
) -> BTreeMap<String, BTreeSet<String>> {
    manifests
        .filter_map(|document| {
            let name = document.get("package")?.get("name")?.as_str()?.to_owned();
            Some((name, without(document)))
        })
        .filter(|(_, without)| !without.is_empty())
        .collect()
}

/// The packages a member's manifest leaves out.
fn without(document: &DocumentMut) -> BTreeSet<String> {
    document
        .get("package")
        .and_then(|package| package.get("metadata"))
        .and_then(|metadata| metadata.get("rawr"))
        .and_then(|rawr| rawr.get("without"))
        .and_then(Item::as_array)
        .map(|packages| {
            packages
                .iter()
                .filter_map(|package| package.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// `document`, a member's manifest, with the dependencies of `runner`, the
/// runner's: every one but the members and the packages the member leaves
/// out, whose relative paths it names from its own directory, and the
/// runner's version. `None` when the runner has no version or the member
/// no package, and then `document` may be partly rewritten.
pub fn rebase(runner: &DocumentMut, document: &mut DocumentMut) -> Option<()> {
    let without = without(document);
    let version = runner.get("package")?.get("version")?.clone();
    document
        .get_mut("package")?
        .as_table_like_mut()?
        .insert("version", version);
    // Its own dependencies on members stay; the rest are the runner's.
    let own = document
        .get("dependencies")
        .and_then(Item::as_table_like)
        .map(|table| {
            table
                .iter()
                .filter(|(_, item)| names_member(item))
                .map(|(key, item)| (key.to_owned(), item.clone()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for kind in DEPENDENCIES {
        document.remove(kind);
    }
    document.remove("target");
    for kind in DEPENDENCIES {
        let Some(table) = runner.get(kind).and_then(Item::as_table_like) else {
            continue;
        };
        document.insert(kind, Item::Table(rebased(table, &without)));
    }
    let dependencies = document
        .entry("dependencies")
        .or_insert(Item::Table(Table::new()))
        .as_table_like_mut()?;
    for (key, item) in own {
        dependencies.insert(&key, item);
    }
    if let Some(targets) = runner.get("target").and_then(Item::as_table_like) {
        let mut copied = Table::new();
        copied.set_implicit(true);
        for (platform, tables) in targets.iter() {
            let Some(tables) = tables.as_table_like() else {
                continue;
            };
            let mut platform_tables = Table::new();
            platform_tables.set_implicit(true);
            for kind in DEPENDENCIES {
                if let Some(table) = tables.get(kind).and_then(Item::as_table_like) {
                    platform_tables.insert(kind, Item::Table(rebased(table, &without)));
                }
            }
            copied.insert(platform, Item::Table(platform_tables));
        }
        document.insert("target", Item::Table(copied));
    }
    Some(())
}

/// Whether a dependency names one of the runner's members.
fn names_member(item: &Item) -> bool {
    item.as_table_like()
        .and_then(|table| table.get("package"))
        .and_then(Item::as_str)
        .is_some_and(|package| package.starts_with(RUNNER))
}

/// The runner's dependency `table` without its members and the packages of
/// `without`, with each relative path named from a member's directory, two
/// below the runner's root.
pub fn rebased(table: &dyn TableLike, without: &BTreeSet<String>) -> Table {
    let mut copied = Table::new();
    for (key, item) in table.iter() {
        let package = item
            .as_table_like()
            .and_then(|item| item.get("package"))
            .and_then(Item::as_str)
            .unwrap_or(key);
        if names_member(item) || without.contains(package) {
            continue;
        }
        let mut item = item.clone();
        if let Some(dependency) = item.as_table_like_mut()
            && let Some(path) = dependency.get("path").and_then(Item::as_str)
            && std::path::Path::new(path).is_relative()
        {
            let path = format!("../../{path}");
            dependency.insert("path", toml_edit::value(path));
        }
        copied.insert(key, item);
    }
    copied
}

/// The lock `document` with each member's entry at the runner's version and
/// depending on what the runner's does but the packages it leaves out
/// (`without`, by its package), besides the members it depends on itself:
/// the resolve Cargo makes of the members' manifests, so a `--locked` build
/// holds. `None`, with `document` as it was, when it has no runner or the
/// runner no version.
pub fn fill_lock(
    document: &mut DocumentMut,
    without: &BTreeMap<String, BTreeSet<String>>,
) -> Option<()> {
    let packages = document.get_mut("package")?.as_array_of_tables_mut()?;
    let runner = packages.iter().find(|package| is_runner(package))?;
    let version = runner.get("version")?.clone();
    let members = packages
        .iter()
        .filter(|package| is_member(package))
        .filter_map(|package| package.get("name").and_then(Item::as_str))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let named = |dependency: &toml_edit::Value| {
        dependency
            .as_str()
            .and_then(|text| text.split_whitespace().next())
            .map(str::to_owned)
    };
    let shared = runner
        .get("dependencies")
        .and_then(Item::as_array)
        .map(|dependencies| {
            dependencies
                .iter()
                .filter(|dependency| named(dependency).is_none_or(|name| !members.contains(&name)))
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for package in packages.iter_mut().filter(|package| is_member(package)) {
        package.insert("version", version.clone());
        let left = package
            .get("name")
            .and_then(Item::as_str)
            .and_then(|name| without.get(name))
            .cloned()
            .unwrap_or_default();
        let mut dependencies = package
            .get("dependencies")
            .and_then(Item::as_array)
            .map(|dependencies| {
                dependencies
                    .iter()
                    .filter(|dependency| {
                        named(dependency).is_some_and(|name| members.contains(&name))
                    })
                    .cloned()
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        dependencies.extend(
            shared
                .iter()
                .filter(|dependency| named(dependency).is_none_or(|name| !left.contains(&name)))
                .cloned(),
        );
        dependencies.sort_by_key(|dependency| named(dependency).unwrap_or_default());
        // Cargo writes no list for a package without dependencies.
        if dependencies.is_empty() {
            package.remove("dependencies");
            continue;
        }
        package.insert("dependencies", toml_edit::value(listed(dependencies)));
    }
    // The runner's own list in Cargo's order: by name, and as Cargo wrote
    // them among one name.
    if let Some(runner) = packages.iter_mut().find(|package| is_runner(package))
        && let Some(dependencies) = runner.get_mut("dependencies").and_then(Item::as_array_mut)
    {
        let mut sorted = dependencies.iter().cloned().collect::<Vec<_>>();
        sorted.sort_by_key(|dependency| named(dependency).unwrap_or_default());
        *dependencies = listed(sorted);
    }
    Some(())
}

/// `dependencies` as Cargo writes a lock entry's: one to a line.
fn listed(dependencies: Vec<toml_edit::Value>) -> toml_edit::Array {
    let mut array = toml_edit::Array::new();
    for dependency in dependencies {
        array.push_formatted(dependency.decorated("\n ", ""));
    }
    array.set_trailing("\n");
    array.set_trailing_comma(true);
    array
}
