//! A program with one Cargo dependency and no GUI, run by the real
//! `rawr-import` binary. It finds `rawr-import-driver` beside itself, as an
//! install does: build it first with
//! `cargo build -p rawr-import-driver --features rustc-driver`.
//! The project sits under Cargo's test directory and keeps its `target/`
//! between runs, as a user's project does.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use rawr_import::bindings::format::Kept;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/plain-dependency"
);

fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            copy(&path, &to.join(entry.file_name()));
        } else {
            fs::copy(&path, to.join(entry.file_name())).unwrap();
        }
    }
}

fn rawr_import(root: &Path, arguments: &[&str]) -> Output {
    let home = crate::support::runtime_home();
    rawr_import_with_home(root, arguments, &home)
}

fn rawr_import_with_home(root: &Path, arguments: &[&str], home: &Path) -> Output {
    crate::support::rawr_import()
        .args(arguments)
        .arg(root)
        .env("RAWR_HOME", home)
        .env("RAWR_RUNTIME_HOME", crate::support::runtime_home())
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .output()
        .unwrap()
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The pinned nightly's check build directory, shared by every project
/// that uses `home` (D700).
/// `kind` (`bindings` or `inventories`) of the newest extraction protocol's
/// format under `home`, where rawr keeps each protocol's shared stores
/// (`formats/<protocol>`).
fn home_format(home: &Path, kind: &str) -> PathBuf {
    let formats = home.join("formats");
    let newest = fs::read_dir(&formats)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .max();
    match newest {
        Some(protocol) => formats.join(protocol.to_string()).join(kind),
        None => formats.join("none").join(kind),
    }
}

/// The crate an intrinsic entry's `entry.json` names: the file holds its
/// units table and then the entry itself, `{"units": [..], "entry": {..}}`.
fn entry_crate(entry: &serde_json::Value) -> Option<&str> {
    entry["entry"]["crate_name"].as_str()
}

fn nightly_directory(home: &Path) -> PathBuf {
    home.join("nightly")
        .join(rawr_import::cargo::toolchain::CHANNEL)
}

/// Whether the project at `root` ran the nightly check build: its bundle
/// keeps a copy of the harness's metadata from each one.
fn nightly_built(root: &Path) -> bool {
    fn walk(path: &Path) -> bool {
        fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path)
                } else {
                    entry
                        .file_name()
                        .to_string_lossy()
                        .starts_with("librawr_resolution_harness")
                }
            })
    }
    walk(&root.join("target/rawr"))
}

/// `&req.comparators[0]` borrows the crate struct's field where it is, as
/// `Index::index` takes it by reference: a later `req.matches(..)` runs, as
/// cargo's build does (#2225).
#[test]
fn an_indexed_crate_field_is_borrowed_and_its_struct_stays_whole() {
    crate::support::driver();
    let root = crate::support::fresh("plain-indexed-field");
    copy(Path::new(FIXTURE), &root);
    let program = "// rawr
use semver::{Version, VersionReq};

fn main() {
    let req = VersionReq::parse(\">=1.2.3, <2\").unwrap();
    let first = &req.comparators[0];
    println!(\"{} {}\", first.major, req.comparators[1].major);
    println!(\"{}\", req.matches(&Version::parse(\"1.5.0\").unwrap()));
}
";
    fs::write(root.join("src/main.rs"), program).unwrap();
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "1 2\ntrue\n");
}

#[test]
fn a_plain_program_with_a_dependency_runs_in_a_runner_without_iced() {
    crate::support::driver();
    let root = crate::support::fresh("plain-dependency");
    copy(Path::new(FIXTURE), &root);

    let run = rawr_import(&root, &["run"]);

    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(
        text(&run.stdout),
        "parsed: 1.2.3\nmajor: 1\nwidest: 18446744073709551615.0.9223372036854775808\n"
    );
    // The runner links rawr's runtime, compiled once in rawr's home, and
    // compiles no rawr crate in the project (D620).
    let runner = fs::read_to_string(root.join("target/rawr/runner/Cargo.toml")).unwrap();
    assert!(!runner.contains("__rawr_internal"), "{runner}");
    assert!(runner.contains("semver = "), "{runner}");
    assert!(!runner.contains("iced"), "{runner}");
    let main = fs::read_to_string(root.join("target/rawr/runner/src/main.rs")).unwrap();
    assert!(
        main.contains("extern crate rawr as __rawr_internal;"),
        "{main}"
    );
    let script = fs::read_to_string(root.join("target/rawr/runner/build.rs")).unwrap();
    assert!(
        script.contains("cargo:rustc-link-search=crate=") && script.contains("/runtime/"),
        "{script}"
    );
    let compiled = fs::read_dir(root.join("target/debug/deps"))
        .unwrap()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.starts_with("librawr-") || name.starts_with("librawr_import-"))
        .collect::<Vec<_>>();
    assert!(compiled.is_empty(), "{compiled:?}");

    let checked = rawr_import(&root, &["check"]);
    assert!(checked.status.success(), "{}", text(&checked.stderr));
    // `cargo check` runs beside Rawr's check and reports after it.
    assert_eq!(
        text(&checked.stdout),
        format!(
            "Checked {}\ncargo check passed\n",
            root.join("src/main.rs").display()
        )
    );
}

#[test]
fn a_concrete_blanket_application_keeps_its_trait_arguments() {
    let root = crate::support::fresh("concrete-trait-arguments");
    let home = crate::support::runtime_home();
    for (path, source) in [
        (
            "Cargo.toml",
            "[workspace]\n[package]\nname='concrete-trait-arguments'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nfacts-a={path='a'}\nfacts-c={path='c'}\n",
        ),
        (
            "b/Cargo.toml",
            "[package]\nname='facts-b'\nversion='0.1.0'\nedition='2024'\n",
        ),
        (
            "b/src/lib.rs",
            "pub trait Base<U> { fn base(&self) -> U; }\npub trait LeftMark {}\npub trait RightMark {}\n",
        ),
        (
            "a/Cargo.toml",
            "[package]\nname='facts-a'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nfacts-b={path='../b'}\n",
        ),
        (
            "a/src/lib.rs",
            r#"use facts_b::{Base, LeftMark, RightMark};
#[derive(Clone, Copy)] pub struct LeftOnly;
#[derive(Clone, Copy)] pub struct RightOnly;
#[derive(Clone, Copy)] pub struct Both;
impl Base<i64> for LeftOnly { fn base(&self) -> i64 { 101 } }
impl Base<i64> for RightOnly { fn base(&self) -> i64 { 202 } }
impl Base<i64> for Both { fn base(&self) -> i64 { 303 } }
impl LeftMark for LeftOnly {}
impl RightMark for RightOnly {}
impl LeftMark for Both {}
impl RightMark for Both {}
pub fn left() -> LeftOnly { LeftOnly }
pub fn right() -> RightOnly { RightOnly }
pub fn both() -> Both { Both }
"#,
        ),
        (
            "c/Cargo.toml",
            "[package]\nname='facts-c'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nfacts-b={path='../b'}\n",
        ),
        (
            "c/src/lib.rs",
            r#"use facts_b::{Base, LeftMark, RightMark};
pub trait Extension<U> { fn extension(&self) -> U; }
impl<T, U> Extension<U> for T where T: Base<U> {
    fn extension(&self) -> U { self.base() }
}
pub trait Left { fn choose(&self) -> i64; }
impl<T: Base<i64> + LeftMark> Left for T { fn choose(&self) -> i64 { 11 } }
pub trait Right { fn choose(&self) -> bool; }
impl<T: Base<i64> + RightMark> Right for T { fn choose(&self) -> bool { true } }
"#,
        ),
        (
            "src/main.rs",
            r#"// rawr
use facts_a::{LeftOnly, RightOnly};
use facts_c::{Extension, Left, Right};
fn main() {
    let scalar: i64 = facts_a::left().extension();
    let left: i64 = facts_a::left().choose();
    let right: bool = facts_a::right().choose();
    Left::choose(&facts_a::left());
    Right::choose(&facts_a::right());
    println!("{scalar} {left} {right}");
}
"#,
        ),
    ] {
        let destination = root.join(path);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::write(destination, source).unwrap();
    }
    let valid = fs::read_to_string(root.join("src/main.rs")).unwrap();
    // Keep the exact extraction, facade and runtime caches through repeated
    // valid -> ambiguous -> valid transitions, including a repeated test run.
    for _ in 0..2 {
        fs::write(root.join("src/main.rs"), &valid).unwrap();
        let run = rawr_import_with_home(&root, &["run"], &home);
        assert!(
            run.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&run.stdout),
            text(&run.stderr)
        );
        assert_eq!(text(&run.stdout), "101 11 true\n");

        fs::write(
            root.join("src/main.rs"),
            "// rawr\nuse facts_a::Both;\nuse facts_c::{Left, Right};\nfn main() { let output: i64 = facts_a::both().choose(); println!(\"{output}\"); }\n",
        )
        .unwrap();
        let ambiguous = rawr_import_with_home(&root, &["check"], &home);
        assert!(!ambiguous.status.success());
        assert!(text(&ambiguous.stderr).contains("error[E0034]"));
        assert!(!text(&ambiguous.stderr).contains("symbolic surface identity"));
    }
    fs::write(root.join("src/main.rs"), &valid).unwrap();
    let restored = rawr_import_with_home(&root, &["run"], &home);
    assert!(
        restored.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&restored.stdout),
        text(&restored.stderr)
    );
    assert_eq!(text(&restored.stdout), "101 11 true\n");
}

/// One method name whose candidate depends on the call's lexical scope:
/// each function imports a different trait in its own block. Rawr proves
/// each call from the crates' intrinsic facts (D650) and the runner calls
/// the native method through a helper that imports only that block's trait.
/// Each crate's facts are kept under its own key: a later run reuses them,
/// and a changed crate gets a new entry alone.
#[test]
fn a_trait_method_resolves_in_each_lexical_scope_through_a_proved_application() {
    let base = crate::support::fresh("lexical-applications");
    let home = base.join("home");
    let crates = base.join("crates");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../importer/tests/fixtures");
    for name in ["a", "b", "c"] {
        copy(
            &fixtures.join(format!("applicability-{name}")),
            &crates.join(format!("applicability-{name}")),
        );
    }
    let project = |name: &str, source: &str| {
        let root = base.join(name);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            format!(
                "[workspace]\n[package]\nname='{name}'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nfacts-a={{path={:?}}}\nfacts-c={{path={:?}}}\n",
                crates.join("applicability-a"),
                crates.join("applicability-c"),
            ),
        )
        .unwrap();
        fs::copy(
            Path::new(FIXTURE).join("rust-toolchain.toml"),
            root.join("rust-toolchain.toml"),
        )
        .unwrap();
        fs::write(root.join("src/main.rs"), source).unwrap();
        root
    };
    let run = |root: &Path, expected: &str| {
        let run = rawr_import_with_home(root, &["run"], &home);
        assert!(
            run.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&run.stdout),
            text(&run.stderr)
        );
        assert_eq!(text(&run.stdout), expected);
    };
    // Each published entry: its key directory and its publication.
    let published = |root: &Path| {
        let mut entries = fs::read_dir(kept(root, Kept::Inventories))
            .map(|entries| {
                entries
                    .filter_map(|entry| {
                        let path = entry.ok()?.path();
                        let generation = fs::read_to_string(path.join(".generation")).ok()?;
                        let entry = fs::read_to_string(path.join("entry.json")).ok()?;
                        let entry = serde_json::from_str::<serde_json::Value>(&entry).ok()?;
                        let name = ["facts_a", "facts_b", "facts_c"]
                            .into_iter()
                            .find(|name| entry_crate(&entry) == Some(*name))?;
                        Some((name, path, generation))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        entries.sort();
        entries
    };

    let first = project(
        "first",
        "// rawr\nfn left() -> i64 {\n    use facts_c::Left;\n    facts_a::both().choose()\n}\nfn right() -> bool {\n    use facts_c::Right;\n    facts_a::both().choose()\n}\nfn bumped() -> i64 {\n    use facts_c::BumpLeft;\n    let mut both = facts_a::both();\n    both.bump()\n}\nfn taken() -> i64 {\n    use facts_c::TakeLeft;\n    facts_a::both().spend()\n}\nfn main() {\n    println!(\"{} {} {} {}\", left(), right(), bumped(), taken());\n}\n",
    );
    // Four calls to prove, which the check proves (#446).
    let check = crate::support::rawr_import()
        .arg("check")
        .arg(&first)
        .env("RAWR_HOME", &home)
        .env("RAWR_RUNTIME_HOME", crate::support::runtime_home())
        .env_remove("RAWR_VERBOSE")
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .output()
        .unwrap();
    assert!(check.status.success(), "{}", text(&check.stderr));
    run(&first, "11 true 41 51\n");
    let shared = published(&first);
    assert_eq!(
        shared.iter().map(|(name, ..)| *name).collect::<Vec<_>>(),
        ["facts_a", "facts_b", "facts_c"],
        "each crate of the closure has its own entry"
    );
    // A later run of the project reads every entry back.
    run(&first, "11 true 41 51\n");
    assert_eq!(published(&first), shared, "a later run reuses every entry");
    // Each crate of the runner holds the helpers of its adapters in its own
    // `rawr_applications.rs`; the binary's holds the encoded applications.
    fn helpers_in(path: &Path, helpers: &mut String) {
        for entry in fs::read_dir(path).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                helpers_in(&path, helpers);
            } else if entry.file_name() == "rawr_applications.rs" {
                helpers.push_str(&fs::read_to_string(&path).unwrap());
            }
        }
    }
    let runner = first.join("target/rawr/runner");
    let mut helpers = String::new();
    helpers_in(&runner.join("rawr-crates"), &mut helpers);
    helpers_in(&runner.join("src/__rawr_program"), &mut helpers);
    for expected in [
        "#[no_implicit_prelude]",
        "use ::facts_c::Left as _;",
        "use ::facts_c::Right as _;",
        "pub(crate) fn call(receiver: &::facts_a::Both) -> i64 {",
        "pub(crate) fn call(receiver: &::facts_a::Both) -> bool {",
        "(*receiver).choose()",
        "pub(crate) fn call(receiver: &mut ::facts_a::Both) -> i64 {",
        "(*receiver).bump()",
        "pub(crate) fn call(receiver: ::facts_a::Both) -> i64 {",
        "receiver.spend()",
    ] {
        assert!(helpers.contains(expected), "{expected}\n{helpers}");
    }
    assert!(!helpers.contains("use super::*"));
    // A second project, its blocks' imports swapped: each call re-selects.
    let second = project(
        "second",
        "// rawr\nfn first() {\n    use facts_c::Right;\n    println!(\"{}\", facts_a::both().choose());\n}\nfn second() {\n    use facts_c::Left;\n    println!(\"{}\", facts_a::both().choose());\n}\nfn main() {\n    first();\n    second();\n}\n",
    );
    run(&second, "true\n11\n");

    // A changed crate has a new key; the others keep theirs.
    let source = crates.join("applicability-c/src/lib.rs");
    let mut text_c = fs::read_to_string(&source).unwrap();
    text_c.push_str("\npub const CHANGED: i64 = 1;\n");
    fs::write(&source, text_c).unwrap();
    run(&first, "11 true 41 51\n");
    let changed = published(&first);
    let kept = |name: &str| {
        changed
            .iter()
            .filter(|(entry, ..)| *entry == name)
            .cloned()
            .collect::<Vec<_>>()
    };
    for name in ["facts_a", "facts_b"] {
        assert_eq!(
            kept(name),
            shared
                .iter()
                .filter(|(entry, ..)| *entry == name)
                .cloned()
                .collect::<Vec<_>>()
        );
    }
    assert_eq!(
        kept("facts_c").len(),
        2,
        "the changed crate has a second entry"
    );
}

/// A save that calls a new method on a type the program already binds, from
/// a trait already in scope, runs no nightly process (D609.6): the method is
/// proved from the crates' intrinsic facts, read back by the API's inputs.
#[test]
fn a_new_member_of_an_unchanged_graph_is_proved_with_no_nightly_run() {
    let base = crate::support::fresh("new-member-no-nightly");
    let home = base.join("home");
    let crates = base.join("crates");
    let root = base.join("app");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../importer/tests/fixtures");
    for name in ["a", "b", "c"] {
        copy(
            &fixtures.join(format!("applicability-{name}")),
            &crates.join(format!("applicability-{name}")),
        );
    }
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[workspace]\n[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nfacts-a={{path={:?}}}\nfacts-c={{path={:?}}}\n",
            crates.join("applicability-a"),
            crates.join("applicability-c"),
        ),
    )
    .unwrap();
    fs::copy(
        Path::new(FIXTURE).join("rust-toolchain.toml"),
        root.join("rust-toolchain.toml"),
    )
    .unwrap();
    let run = |expected: &str| {
        let run = rawr_import_with_home(&root, &["run"], &home);
        assert!(
            run.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&run.stdout),
            text(&run.stderr)
        );
        assert_eq!(text(&run.stdout), expected);
    };
    // Every nightly process leaves its trace: the nightly check build marks
    // each crate it compiles, and each extraction writes its plan.
    let nightly = |since: std::time::SystemTime| {
        fn walk(path: &Path, since: std::time::SystemTime, found: &mut Vec<PathBuf>) {
            let Ok(entries) = fs::read_dir(path) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, since, found);
                } else if path
                    .file_name()
                    .is_some_and(|name| !name.to_string_lossy().ends_with(".lock"))
                    && entry
                        .metadata()
                        .and_then(|metadata| metadata.modified())
                        .is_ok_and(|modified| modified > since)
                {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        for directory in [
            kept(&root, Kept::Extraction),
            root.join("target/rawr/cache/resolution"),
            kept(&root, Kept::Inventories),
        ] {
            walk(&directory, since, &mut found);
        }
        walk(&nightly_directory(&home), since, &mut found);
        found
    };
    let started = std::time::SystemTime::now();
    fs::write(
        root.join("src/main.rs"),
        "// rawr\nuse facts_c::Extension;\nfn left() -> i64 {\n    use facts_c::Left;\n    facts_a::both().choose()\n}\nfn main() {\n    let _bound = facts_a::left();\n    println!(\"{}\", left());\n}\n",
    )
    .unwrap();
    run("11\n");
    assert!(
        !nightly(started).is_empty(),
        "the first run acquires the API and the facts on the nightly"
    );
    // The first run's check was keyed by its facts as soon as it needed
    // them, so the next run compiles nothing: the store gains no node (#400).
    let stored = || {
        fn walk(path: &Path, found: &mut std::collections::BTreeSet<PathBuf>) {
            for entry in fs::read_dir(path).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else if !path.to_string_lossy().ends_with(".lock") {
                    found.insert(path);
                }
            }
        }
        let mut found = std::collections::BTreeSet::new();
        walk(&root.join("target/rawr/store"), &mut found);
        found
    };
    let before = stored();
    run("11\n");
    let added = stored().difference(&before).cloned().collect::<Vec<_>>();
    assert!(added.is_empty(), "the second run compiled again: {added:?}");
    run("11\n");

    std::thread::sleep(std::time::Duration::from_millis(1100));
    let saved = std::time::SystemTime::now();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    fs::write(
        root.join("src/main.rs"),
        "// rawr\nuse facts_c::Extension;\nfn left() -> i64 {\n    use facts_c::Left;\n    facts_a::both().choose()\n}\nfn extended() -> i64 {\n    facts_a::left().extension()\n}\nfn main() {\n    let _bound = facts_a::left();\n    println!(\"{} {}\", left(), extended());\n}\n",
    )
    .unwrap();
    run("11 101\n");
    let traces = nightly(saved);
    assert_eq!(traces.len(), 0, "nightly processes ran: {traces:?}");
}

/// A crate whose whole closure comes from a registry keeps its intrinsic
/// entry in rawr's home under a machine-wide key: a second project reads it
/// back instead of publishing its own. A closure that runs a build script
/// gets there once the project's build gave its scripts the outputs the
/// nightly's did (#403). Path crates keep theirs per project.
#[test]
fn an_immutable_crates_intrinsic_entry_is_shared_per_machine() {
    let base = crate::support::fresh("shared-inventories");
    let home = base.join("home");
    let crates = base.join("crates");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../importer/tests/fixtures");
    for name in ["a", "b", "c"] {
        copy(
            &fixtures.join(format!("applicability-{name}")),
            &crates.join(format!("applicability-{name}")),
        );
    }
    let project = |name: &str| {
        let root = base.join(name);
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            format!(
                "[workspace]\n[package]\nname='{name}'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nfacts-a={{path={:?}}}\nfacts-c={{path={:?}}}\nsemver='1'\ncamino='1'\n",
                crates.join("applicability-a"),
                crates.join("applicability-c"),
            ),
        )
        .unwrap();
        fs::copy(
            Path::new(FIXTURE).join("rust-toolchain.toml"),
            root.join("rust-toolchain.toml"),
        )
        .unwrap();
        fs::write(
            root.join("src/main.rs"),
            "// rawr\nfn left() -> i64 {\n    use facts_c::Left;\n    facts_a::both().choose()\n}\nfn main() {\n    println!(\"{} {}\", left(), semver::Version::new(1, 2, 3));\n}\n",
        )
        .unwrap();
        let run = rawr_import_with_home(&root, &["run"], &home);
        assert!(
            run.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&run.stdout),
            text(&run.stderr)
        );
        assert_eq!(text(&run.stdout), "11 1.2.3\n");
        root
    };
    // Each entry in a store: its crate and its publication.
    let entries = |store: &Path| {
        let mut entries = fs::read_dir(store)
            .map(|entries| {
                entries
                    .filter_map(|entry| {
                        let path = entry.ok()?.path();
                        let generation = fs::read_to_string(path.join(".generation")).ok()?;
                        let entry = fs::read_to_string(path.join("entry.json")).ok()?;
                        let entry = serde_json::from_str::<serde_json::Value>(&entry).ok()?;
                        Some((entry_crate(&entry)?.to_owned(), generation))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        entries.sort();
        entries
    };
    let first = project("first");
    let shared = entries(&home_format(&home, "inventories"));
    assert_eq!(
        shared
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["camino", "semver"],
        "only the registry crates' entries are machine-wide"
    );
    // camino runs a build script: the first project captured its entry, and
    // published it once its own build gave the nightly's outputs (#403).
    // The project reads the home's copy from then on, so it keeps none of
    // its own (#2162): only the path crates' entries stay with the project.
    let local = entries(&kept(&first, Kept::Inventories));
    let local = local
        .iter()
        .map(|(name, _)| name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        local,
        ["facts_a", "facts_b", "facts_c"],
        "the path crates are kept locally, and a promoted entry only in the home"
    );
    let second = project("second");
    assert_eq!(
        entries(&home_format(&home, "inventories")),
        shared,
        "the second project reads the shared entries back"
    );
    assert!(
        !entries(&kept(&second, Kept::Inventories))
            .iter()
            .any(|(name, _)| name == "camino" || name == "semver"),
        "the second project captures neither"
    );
}

/// A crate's bindings are shared per machine: a second project with the
/// same program reads them from rawr's home, with no nightly build and no
/// probe, and its next run takes the resolution back with no Cargo. The
/// table holds what the first program demanded, not the crate whole: a
/// program that uses other items of it probes them once, and the table it
/// grows in the home answers that program in another project (D609.4,
/// #1665).
#[test]
fn a_second_project_reads_the_first_ones_bindings_with_no_nightly_build() {
    // This test owns its binding namespace. Old protocol generations in the
    // suite's general home are valid retained entries, not extra publications
    // by this run. Preserve the runtime while starting with cold bindings.
    let home = crate::support::fresh("semver-sharing-home");
    // Each protocol keeps its own bindings, under `formats/<protocol>`.
    let formats = home.join("formats");
    let projects = ["first", "second", "other", "other-again"]
        .map(|name| crate::support::fresh(format!("shared-{name}")));
    for root in &projects {
        copy(Path::new(FIXTURE), root);
    }
    let [first, second, other, again] = &projects;
    let requirement = "// rawr\nuse semver::{Version, VersionReq};\n\nfn main() {\n    let requirement = VersionReq::parse(\">=1.2.0, <2\").unwrap();\n    println!(\"{}\", requirement.matches(&Version::parse(\"1.4.0\").unwrap()));\n}\n";
    for root in [other, again] {
        fs::write(root.join("src/main.rs"), requirement).unwrap();
    }
    let expected = "parsed: 1.2.3\nmajor: 1\nwidest: 18446744073709551615.0.9223372036854775808\n";
    let run = |root: &Path, stdout: &str| {
        let run = rawr_import_with_home(root, &["run"], &home);
        assert!(
            run.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&run.stdout),
            text(&run.stderr)
        );
        assert_eq!(text(&run.stdout), stdout);
    };
    let nightly = |root: &Path| {
        let probed = fs::read_dir(kept(root, Kept::Extraction))
            .map(|entries| entries.count())
            .unwrap_or_default();
        nightly_built(root) || probed != 0
    };

    run(first, expected);
    assert!(
        nightly(first),
        "the first project starts with cold bindings"
    );
    let published = fs::read_dir(&formats)
        .unwrap()
        .flatten()
        .flat_map(|format| {
            fs::read_dir(format.path().join("bindings"))
                .into_iter()
                .flatten()
        })
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let meta = fs::read_to_string(path.join("meta.json")).ok()?;
            meta.contains("\"crate_name\":\"semver\"").then_some(path)
        })
        .collect::<Vec<_>>();
    assert_eq!(published.len(), 1, "{published:?}");
    let table = fs::read_to_string(published[0].join("table.json")).unwrap();
    assert!(
        table.contains("\"whole\":false"),
        "a cold run walks semver for its demand alone"
    );

    // The same program in a second project: no nightly build, and a run
    // after it takes its resolution back.
    run(second, expected);
    assert!(!nightly(second));
    run(second, expected);
    assert!(second.join("target/rawr/shared/remembered.json").is_file());
    // With the project's store gone, the remembered run builds its API
    // inside the store's batch, under the project's ownership lease. It
    // reads what the API is built from off disk: running the resolution
    // there again waited on that lease forever.
    let harness = second.join("target/rawr/shared/Cargo.toml");
    let copied = fs::metadata(&harness).unwrap().modified().unwrap();
    fs::remove_dir_all(second.join("target/rawr/store")).unwrap();
    let rebuilt = rawr_import_with_home(second, &["run"], &home);
    assert!(
        rebuilt.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&rebuilt.stdout),
        text(&rebuilt.stderr)
    );
    assert_eq!(text(&rebuilt.stdout), expected);
    assert_eq!(
        fs::metadata(&harness).unwrap().modified().unwrap(),
        copied,
        "the remembered run resolved again"
    );

    // Other items of the crate are probed once and grow the home's table,
    // and the same program in another project takes them from it.
    run(other, "true\n");
    assert!(nightly(other), "the table lacks `VersionReq`");
    let grown = fs::read_to_string(published[0].join("table.json")).unwrap();
    assert!(
        grown.len() > table.len(),
        "the new demand grows the home's table"
    );
    run(again, "true\n");
    assert!(!nightly(again));
}

/// `rawr check` publishes what it extracts once the `cargo check` beside it
/// gives the nightly's build-script outputs, as a run does after its runner
/// build: a second project's check then reads the bindings from rawr's home,
/// with no nightly build and no probe (D609.4, #661).
#[test]
fn a_second_project_checks_on_the_first_checks_bindings_with_no_nightly_build() {
    let home = crate::support::fresh("checked-sharing-home");
    let projects = ["first", "second"].map(|name| crate::support::fresh(format!("checked-{name}")));
    for root in &projects {
        copy(Path::new(FIXTURE), root);
    }
    let [first, second] = &projects;
    let check = |root: &Path| {
        let checked = rawr_import_with_home(root, &["check"], &home);
        assert!(
            checked.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&checked.stdout),
            text(&checked.stderr)
        );
        assert!(text(&checked.stdout).contains("cargo check passed"));
    };
    let nightly = |root: &Path| {
        let probed = fs::read_dir(kept(root, Kept::Extraction))
            .map(|entries| entries.count())
            .unwrap_or_default();
        nightly_built(root) || probed != 0
    };

    check(first);
    assert!(
        nightly(first),
        "the first project starts with cold bindings"
    );
    assert!(
        !first.join("target/rawr/runner").exists(),
        "a check builds no runner"
    );
    let published = fs::read_dir(home_format(&home, "bindings"))
        .unwrap()
        .filter(|entry| {
            let meta = entry.as_ref().unwrap().path().join("meta.json");
            fs::read_to_string(meta).is_ok_and(|meta| meta.contains("\"crate_name\":\"semver\""))
        })
        .count();
    assert_eq!(published, 1, "the check published semver's bindings");

    check(second);
    assert!(!nightly(second), "the second project reads the home");
}

/// Each Rawr build of other sources, as each install of a new generator or
/// classifier version is, links its own host directory. The harness names
/// Rawr's crate at the host's Cargo view in Rawr's home instead, which
/// holds only what Cargo reads of the host (its manifests and lockfile) and
/// is named for it (#1696). Each build checks the project, and so does
/// another install, which puts a new `rawr-import-driver` beside
/// `rawr-import`. The runner that install builds compiles Rawr's crate from
/// its own host, which no resolution named, and prints what the program
/// prints. A manifest in the view edited to read otherwise still checks.
#[test]
fn another_rawr_build_checks_and_its_runner_names_no_cargo_view() {
    let home = crate::support::fresh("moved-host-home");
    let root = crate::support::fresh("moved-host");
    copy(Path::new(FIXTURE), &root);
    crate::support::driver();
    let installed = Path::new(env!("CARGO_BIN_EXE_rawr-import"));
    let rawr_with = |importer: &Path, command: &str, host: &Path| {
        let output = Command::new(importer)
            .arg(command)
            .arg(&root)
            .env("RAWR_HOME", &home)
            .env("RAWR_RUNTIME_HOME", host)
            .env_remove("RAWR_VERBOSE")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .output()
            .unwrap();
        assert!(output.status.success(), "{}", text(&output.stderr));
        output
    };
    let check_with = |importer: &Path, host: &str| {
        let host = crate::support::fresh(format!("moved-host-{host}"));
        rawr_with(importer, "check", &host);
    };
    for host in ["first", "second", "third"] {
        check_with(installed, host);
    }
    // Another install: `rawr-import` and its driver in another directory,
    // so the attestation names another driver.
    let bin = crate::support::fresh("moved-host-install");
    for name in ["rawr-import", "rawr-import-driver"] {
        let name = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        fs::copy(installed.with_file_name(&name), bin.join(&name)).unwrap();
    }
    let importer = bin.join(format!("rawr-import{}", std::env::consts::EXE_SUFFIX));
    check_with(&importer, "fourth");
    // The runner links a runtime compiled from the host of the home it runs
    // with, which no resolution read: none of its files names the view.
    let ran = rawr_with(&importer, "run", &crate::support::runtime_home());
    assert_eq!(
        text(&ran.stdout),
        "parsed: 1.2.3\nmajor: 1\nwidest: 18446744073709551615.0.9223372036854775808\n"
    );
    let view = fs::canonicalize(&home).unwrap().join("manifests");
    for file in ["Cargo.toml", "build.rs"] {
        let runner = fs::read_to_string(root.join("target/rawr/runner").join(file)).unwrap();
        assert!(
            !runner.contains(view.to_str().unwrap()),
            "the runner names the Cargo view\n{runner}"
        );
    }
    // A manifest of the view that reads otherwise still checks.
    let views: Vec<PathBuf> = fs::read_dir(&view)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| !path.file_name().unwrap().to_string_lossy().starts_with('.'))
        .collect();
    let [written] = views.as_slice() else {
        panic!("every build here reads one view: {views:?}");
    };
    let manifest = written.join("Cargo.toml");
    let mut edited = fs::read_to_string(&manifest).unwrap();
    edited.push_str("# another rawr\n");
    fs::write(&manifest, edited).unwrap();
    check_with(&importer, "fifth");
}

/// A check whose later demand round adds paths classifies and generates
/// only the items that round changed, taking the rest from the round
/// before (#1618), and writes the headers and sites of only what changed
/// (#2221). A second project that checks the same program on the machine
/// classifies and generates none of the crate's items, and writes none of
/// its headers and sites: each one's classification, facade contribution,
/// header units and sites are kept in rawr's home beside the crate's table
/// (#271, #2222).
#[test]
fn a_second_project_classifies_and_generates_nothing_of_a_crate_the_home_keeps() {
    let home = crate::support::fresh("classified-home");
    let projects =
        ["first", "second"].map(|name| crate::support::fresh(format!("classified-{name}")));
    for root in &projects {
        copy(Path::new(FIXTURE), root);
        // The program names two of the crate's types, and the trait methods
        // it calls on them are demanded by a later round.
        fs::write(
            root.join("src/main.rs"),
            "// rawr\nuse semver::{Version, VersionReq};\n\nfn main() {\n    let req = VersionReq::parse(\">=1.2.3, <2\").unwrap();\n    let version: Version = \"1.4.0\".parse().unwrap();\n    let text = version.to_string();\n    let newer = Version::new(1, 5, 0) > version;\n    println!(\"{text} {newer} {}\", req.matches(&version));\n}\n",
        )
        .unwrap();
    }
    let rounds = |root: &Path| rounds(root, &home);
    let [first, second] = &projects;
    let first = rounds(first);
    let [[read, classified, _, headers, sites], .., [later_read, later_classified, _, later_headers, later_sites]] =
        first[..]
    else {
        panic!("the check takes a later demand round: {first:?}");
    };
    assert_eq!(classified, read, "a fresh home classifies every item once");
    assert!(
        later_read > read && later_classified < read,
        "a later round classifies only the items its demand changed: {first:?}"
    );
    assert!(
        headers > 0 && sites > 0 && later_headers < headers && later_sites < sites,
        "a later round writes the headers and sites only of what its demand changed: {first:?}"
    );
    let second = rounds(second);
    assert!(!second.is_empty());
    for [_, classified, generated, headers, sites] in &second {
        assert_eq!(
            [*classified, *generated, *headers, *sites],
            [0; 4],
            "the home keeps every item, header and site: {second:?}"
        );
    }
}

/// Each round's definitions read, classified, paths generated, header
/// units and paths' sites written, as `RAWR_VERBOSE` prints them, of a
/// check of the project at `root` with rawr's home at `home`.
fn rounds(root: &Path, home: &Path) -> Vec<[usize; 5]> {
    let checked = crate::support::rawr_import()
        .args(["check"])
        .arg(root)
        .env("RAWR_HOME", home)
        .env("RAWR_RUNTIME_HOME", crate::support::runtime_home())
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env("RAWR_VERBOSE", "1")
        .output()
        .unwrap();
    let stderr = text(&checked.stderr);
    assert!(
        checked.status.success(),
        "stdout:\n{}\nstderr:\n{stderr}",
        text(&checked.stdout)
    );
    let count = |round: &str, stage: &str| {
        round
            .split(", ")
            .find_map(|part| {
                part.strip_prefix(stage)?
                    .strip_prefix(' ')?
                    .parse::<usize>()
                    .ok()
            })
            .unwrap_or_else(|| panic!("a round counts {stage}: {round}"))
    };
    stderr
        .lines()
        .filter_map(|line| line.strip_prefix("rawr-import: round "))
        .map(|round| {
            ["read", "classified", "generated", "headers", "sites"].map(|stage| count(round, stage))
        })
        .collect()
}

/// A crate that two selected crates reach keeps its items' records in an
/// entry of its own, not the first selecting crate's, and a path that
/// names no definition is kept by the crate its root selects, not the
/// project (#2223, #2233). A second project that checks the same program
/// classifies, generates and writes none of either in any round: every
/// round's records are kept where the next project reads them, though a
/// later round reads tables its project has not settled yet.
#[test]
fn a_crate_two_selected_crates_reach_is_kept_under_its_own_key() {
    let home = crate::support::fresh("reached-home");
    // Both random generators reach the crate of the traits they implement,
    // the first through its own re-export of it. The path to a derive macro
    // names no definition: its crate is a procedural macro.
    let program = "// rawr\nuse rand_pcg::rand_core::{Rng, SeedableRng};\n\n#[derive(serde::Serialize)]\nstruct Seed {\n    value: u64,\n}\n\nfn main() {\n    let mut pcg = rand_pcg::Pcg32::seed_from_u64(1);\n    println!(\"{}\", pcg.next_u32());\n    println!(\"{}\", Seed { value: 3 }.value);\n    let xorshift: Option<rand_xorshift::XorShiftRng> = None;\n    println!(\"{}\", xorshift.is_none());\n}\n";
    let projects = ["first", "second"].map(|name| {
        let root = crate::support::fresh(format!("reached-{name}"));
        copy(Path::new(FIXTURE), &root);
        let manifest = fs::read_to_string(root.join("Cargo.toml"))
            .unwrap()
            .replace(
                "semver = \"1\"",
                "rand_pcg = \"0.10\"\nrand_xorshift = \"0.5\"\nserde = { version = \"1\", features = [\"derive\"] }",
            );
        fs::write(root.join("Cargo.toml"), manifest).unwrap();
        fs::write(root.join("src/main.rs"), program).unwrap();
        root
    });
    let [first, second] = &projects;
    let rounds_of_first = rounds(first, &home);
    assert!(
        rounds_of_first.len() > 1,
        "the check takes a later demand round: {rounds_of_first:?}"
    );
    // Each entry of rawr's home, and whether one of its layers holds the
    // contribution of a path naming no definition.
    let classified = home_format(&home, "classified");
    let entries = fs::read_dir(&classified)
        .unwrap()
        .flatten()
        .filter(|version| !version.file_name().to_string_lossy().starts_with('.'))
        .flat_map(|version| fs::read_dir(version.path()).unwrap().flatten())
        .map(|entry| entry.path())
        .filter(|entry| entry.is_dir())
        .map(|entry| {
            let unnamed = fs::read_dir(&entry).unwrap().flatten().any(|layer| {
                fs::read_to_string(layer.path()).is_ok_and(|text| text.contains("\"unnamed\":\""))
            });
            let name = entry.file_name().unwrap().to_string_lossy().into_owned();
            (name, unnamed)
        })
        .collect::<Vec<_>>();
    assert!(
        entries
            .iter()
            .any(|(name, _)| name.starts_with("rand_core-")),
        "the crate both generators reach keeps its own entry: {entries:?}"
    );
    assert!(
        entries
            .iter()
            .any(|(name, unnamed)| *unnamed && name.starts_with("serde-")),
        "the derive's crate keeps the path naming no definition: {entries:?}"
    );
    let rounds_of_second = rounds(second, &home);
    assert!(!rounds_of_second.is_empty());
    for [_, classified, generated, headers, sites] in &rounds_of_second {
        assert_eq!(
            [*classified, *generated, *headers, *sites],
            [0; 4],
            "the home keeps every item, path, header and site: {rounds_of_second:?}"
        );
    }
}

/// A program with a module of its own selects its own crate, whose table
/// stays with its project. A second project extracts only that crate: the
/// dependency's table, trait members included, replays from rawr's home
/// as it is, though the program's own crate is selected beside it (#672).
#[test]
fn a_second_project_whose_program_has_a_module_replays_its_dependencies_from_the_home() {
    let home = crate::support::fresh("module-sharing-home");
    let projects = ["first", "second"].map(|name| crate::support::fresh(format!("module-{name}")));
    for root in &projects {
        copy(Path::new(FIXTURE), root);
        fs::write(
            root.join("src/main.rs"),
            "// rawr\nmod label;\n\nuse semver::{Version, VersionReq};\n\nfn main() {\n    let version = Version::parse(\"1.2.3\").unwrap();\n    println!(\"{}\", label::describe(\"1.2.3\"));\n    println!(\"{}\", VersionReq::default().matches(&version));\n}\n",
        )
        .unwrap();
        fs::write(
            root.join("src/label.rs"),
            "use semver::Version;\n\npub fn describe(text: &str) -> String {\n    let version = Version::parse(text).unwrap();\n    format!(\"{}.{}\", version.major, version.minor)\n}\n",
        )
        .unwrap();
    }
    let [first, second] = &projects;
    let check = |root: &Path| {
        let checked = rawr_import_with_home(root, &["check"], &home);
        assert!(
            checked.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&checked.stdout),
            text(&checked.stderr)
        );
        assert!(text(&checked.stdout).contains("cargo check passed"));
    };
    // The shared table of the crate named `crate_name`, and its key.
    let shared = |crate_name: &str| {
        fs::read_dir(home_format(&home, "bindings"))
            .unwrap()
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let meta = fs::read_to_string(path.join("meta.json")).ok()?;
                let meta = serde_json::from_str::<serde_json::Value>(&meta).ok()?;
                (meta["crate_name"] == crate_name).then(|| {
                    (
                        path.file_name().unwrap().to_owned(),
                        fs::read(path.join("table.json")).unwrap(),
                    )
                })
            })
            .collect::<Vec<_>>()
    };

    check(first);
    let published = shared("semver");
    assert_eq!(published.len(), 1, "the check published semver's bindings");
    let (key, table) = &published[0];
    let table = String::from_utf8(table.clone()).unwrap();
    assert!(
        table.contains("\"Member\""),
        "the program names a trait member of semver's: {table}"
    );
    assert!(
        shared("plain_dependency").is_empty(),
        "the program's own crate stays with its project"
    );

    check(second);
    // The second project probed its own crate, and replayed semver's table
    // as the home had it, read in place where the importer names it, with
    // no copy in the project (#1355). A table the probe extracted, even in
    // part, is recorded again beside it with what it served.
    let tables = kept(second, Kept::Extraction);
    let keys = fs::read_to_string(tables.join("keys.json")).unwrap();
    let keys = serde_json::from_str::<serde_json::Value>(&keys).unwrap();
    let named = keys
        .as_object()
        .unwrap()
        .values()
        .find(|shared| shared["key"] == key.to_str().unwrap())
        .unwrap_or_else(|| panic!("the importer names semver's key: {keys}"));
    let replayed = fs::read_to_string(named["table"].as_str().unwrap()).unwrap();
    assert_eq!(replayed, table, "semver's table replays unchanged");
    assert!(!tables.join(key).exists(), "semver's table is copied");
    let mut served = key.clone();
    served.push(".served");
    assert!(
        !tables.join(served).exists(),
        "the probe extracted none of semver"
    );
    assert_eq!(shared("semver").len(), 1);
}

/// A second project on the same crates, whose own path dependency has no
/// table yet, probes that crate alone: semver's table replays from rawr's
/// home and the probe writes nothing of semver's (D1153.1), and the
/// program runs. The API it reads from the tables means what a probe of
/// every crate of the same project gives on the same home, and the round
/// that probed reads every table at once, with no preparation again.
#[test]
fn a_second_project_probes_only_its_crates_with_no_table() {
    let shared_home = crate::support::fresh("narrowed-home");
    let projects =
        ["first", "second"].map(|name| crate::support::fresh(format!("narrowed-{name}")));
    for root in &projects {
        copy(Path::new(FIXTURE), root);
        fs::create_dir_all(root.join("nearby/src")).unwrap();
        fs::write(
            root.join("nearby/Cargo.toml"),
            "[package]\nname = \"nearby\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
        )
        .unwrap();
        fs::write(
            root.join("nearby/src/lib.rs"),
            "pub fn label(major: u64) -> String {\n    format!(\"major {major}\")\n}\n",
        )
        .unwrap();
        let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            manifest.replace(
                "semver = \"1\"\n",
                "semver = \"1\"\nnearby = { path = \"nearby\" }\n",
            ),
        )
        .unwrap();
        fs::write(
            root.join("src/main.rs"),
            "// rawr\nuse semver::Version;\n\nfn main() {\n    let version = Version::parse(\"1.2.3\").unwrap();\n    println!(\"{}\", nearby::label(version.major));\n}\n",
        )
        .unwrap();
    }
    // Run the project at `root` on `home`, and give what its API means
    // when its runner was asked for, and its verbose report.
    let run = |root: &Path, home: &Path| {
        let output = crate::support::rawr_import()
            .args(["run"])
            .arg(root)
            .env("RAWR_HOME", home)
            .env("RAWR_RUNTIME_HOME", crate::support::runtime_home())
            .env("RAWR_VERBOSE", "1")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&output.stdout),
            text(&output.stderr)
        );
        assert_eq!(text(&output.stdout).trim(), "major 1");
        let stderr = text(&output.stderr);
        let meaning = stderr
            .lines()
            .rev()
            .find_map(|line| line.strip_prefix("rawr-import: the API means "))
            .map(str::to_owned)
            .expect("a verbose start says what its API means");
        (meaning, stderr)
    };
    // The tables the project's probes extracted, by key: the probe records
    // what it served beside each table it extracted, even in part.
    let probed = |root: &Path| {
        let mut keys = fs::read_dir(kept(root, Kept::Extraction))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                name.strip_suffix(".served").map(str::to_owned)
            })
            .collect::<Vec<_>>();
        keys.sort_unstable();
        keys
    };
    // The key of semver's table in the shared home.
    let semver = || {
        fs::read_dir(home_format(&shared_home, "bindings"))
            .unwrap()
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let meta = fs::read_to_string(path.join("meta.json")).ok()?;
                let meta = serde_json::from_str::<serde_json::Value>(&meta).ok()?;
                (meta["crate_name"] == "semver")
                    .then(|| path.file_name()?.to_str().map(str::to_owned))
                    .flatten()
            })
            .collect::<Vec<_>>()
    };
    let [first, second] = &projects;

    let _ = run(first, &shared_home);
    assert_eq!(
        probed(first).len(),
        2,
        "the first probe extracts both crates"
    );
    let semver = semver();
    assert_eq!(semver.len(), 1, "the first run shares semver's table");
    let (narrowed, report) = run(second, &shared_home);
    assert!(
        report.contains("was answered by a probe of the crates with no table")
            && !report.contains("the narrowed probe's tables don't answer"),
        "the narrowed probe's round reads every table:\n{report}"
    );
    let second_probed = probed(second);
    assert_eq!(
        second_probed.len(),
        1,
        "the second probe extracts nearby alone"
    );
    assert!(
        !second_probed.contains(&semver[0]),
        "semver's table replays from the home"
    );
    // The same project probed whole on the same home: with no table in the
    // home and none of its own, the probe extracts every crate. The home's
    // canonical copies stay, as the crates' identities name them.
    fs::remove_dir_all(second.join("target")).unwrap();
    fs::remove_dir_all(home_format(&shared_home, "bindings")).unwrap();
    assert_eq!(
        run(second, &shared_home).0,
        narrowed,
        "the narrowed start's API means what a probe of every crate gives"
    );
}

/// A start whose demand reaches past a settled table, with a crate of its
/// own that has no table, probes both, and reads the table the probe grew,
/// which is staged beside the settled one until the start settles: the
/// round answers with no preparation again, as after an upgrade whose
/// copies name more of a crate (#2776, D1153.1).
#[test]
fn a_narrowed_probe_reads_the_table_it_grew_past_the_settled_one() {
    let shared_home = crate::support::fresh("grown-home");
    let projects = ["first", "second"].map(|name| crate::support::fresh(format!("grown-{name}")));
    for root in &projects {
        copy(Path::new(FIXTURE), root);
    }
    let [first, second] = &projects;
    fs::write(
        first.join("src/main.rs"),
        "// rawr\nuse semver::Version;\n\nfn main() {\n    let version = Version::parse(\"1.2.3\").unwrap();\n    println!(\"major {}\", version.major);\n}\n",
    )
    .unwrap();
    fs::create_dir_all(second.join("nearby/src")).unwrap();
    fs::write(
        second.join("nearby/Cargo.toml"),
        "[package]\nname = \"nearby\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    fs::write(
        second.join("nearby/src/lib.rs"),
        "pub fn label(major: u64) -> String {\n    format!(\"major {major}\")\n}\n",
    )
    .unwrap();
    let manifest = fs::read_to_string(second.join("Cargo.toml")).unwrap();
    fs::write(
        second.join("Cargo.toml"),
        manifest.replace(
            "semver = \"1\"\n",
            "semver = \"1\"\nnearby = { path = \"nearby\" }\n",
        ),
    )
    .unwrap();
    // The second program names a semver type the first one's table lacks.
    fs::write(
        second.join("src/main.rs"),
        "// rawr\nuse semver::{Version, VersionReq};\n\nfn main() {\n    let version = Version::parse(\"1.2.3\").unwrap();\n    let required = VersionReq::parse(\">=1\").unwrap();\n    if required.matches(&version) {\n        println!(\"{}\", nearby::label(version.major));\n    }\n}\n",
    )
    .unwrap();
    // Run the project at `root` on the shared home, and give its verbose
    // report.
    let run = |root: &Path| {
        let output = crate::support::rawr_import()
            .args(["run"])
            .arg(root)
            .env("RAWR_HOME", &shared_home)
            .env("RAWR_RUNTIME_HOME", crate::support::runtime_home())
            .env("RAWR_VERBOSE", "1")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&output.stdout),
            text(&output.stderr)
        );
        assert_eq!(text(&output.stdout).trim(), "major 1");
        text(&output.stderr)
    };
    let _ = run(first);
    let report = run(second);
    assert!(
        report.contains("the tables of semver don't replay this demand"),
        "the settled table lacks the second program's demand:\n{report}"
    );
    assert!(
        report.contains("was answered by a probe of the crates with no table")
            && !report.contains("the narrowed probe's tables don't answer"),
        "the narrowed probe's round reads the table it grew:\n{report}"
    );
}

/// A shared crate's table holds only what its key covers: the crates its
/// own closure reaches. `feet` implements `From<Feet>` for `meters`'s
/// `Meters`, which `meters::total(impl Into<Meters>)` names, but `meters`
/// does not reach `feet`. Each project builds `feet` with other features,
/// so another `feet`, and both share `meters`'s key. Whichever project
/// checks second replays `meters`'s table from the home, and it must not
/// name the other project's `feet` (#1097).
#[test]
fn a_shared_table_names_no_crate_outside_its_closure() {
    let root = crate::support::fresh("shared-closure");
    let repository = root.join("repository");
    for (name, manifest, source) in [
        (
            "meters",
            "[package]\nname='meters'\nversion='0.1.0'\nedition='2021'\n",
            "pub struct Meters(pub f32);\n\npub fn total(length: impl Into<Meters>) -> f32 {\n    length.into().0\n}\n",
        ),
        (
            "feet",
            "[package]\nname='feet'\nversion='0.1.0'\nedition='2021'\n[features]\nloud=[]\n[dependencies]\nmeters={path='../meters'}\n",
            "pub struct Feet(pub f32);\n\nimpl From<Feet> for meters::Meters {\n    fn from(feet: Feet) -> Self {\n        meters::Meters(feet.0 * 0.3048)\n    }\n}\n",
        ),
    ] {
        let package = repository.join(name);
        fs::create_dir_all(package.join("src")).unwrap();
        fs::write(package.join("Cargo.toml"), manifest).unwrap();
        fs::write(package.join("src/lib.rs"), source).unwrap();
    }
    fs::write(
        repository.join("Cargo.toml"),
        "[workspace]\nmembers=['meters','feet']\nresolver='2'\n",
    )
    .unwrap();
    for args in [
        vec!["init", "--quiet"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "shared closure fixture",
        ],
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(&repository)
            .status()
            .unwrap()
            .success());
    }
    let revision = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&repository)
        .output()
        .unwrap();
    assert!(revision.status.success());
    let revision = text(&revision.stdout);
    let source = format!(
        "git='file://{}',rev='{}'",
        repository.display(),
        revision.trim()
    );
    let project = |name: &str, features: &str| {
        let project = root.join(name);
        fs::create_dir_all(project.join("src")).unwrap();
        fs::write(
            project.join("Cargo.toml"),
            format!("[package]\nname='shared-closure-{name}'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nmeters={{{source}}}\nfeet={{{source},features=[{features}]}}\n[workspace]\n"),
        )
        .unwrap();
        fs::write(
            project.join("src/main.rs"),
            "// rawr\nuse feet::Feet;\nuse meters::{total, Meters};\n\nfn main() {\n    let feet = Feet(10.0);\n    println!(\"{} {}\", total(Meters(2.0)), feet.0);\n}\n",
        )
        .unwrap();
        project
    };
    let loud = project("loud", "'loud'");
    let quiet = project("quiet", "");
    // The `meters` tables in the home's bindings.
    let shared = |home: &Path| {
        fs::read_dir(home_format(home, "bindings"))
            .unwrap()
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let meta = fs::read_to_string(path.join("meta.json")).ok()?;
                let meta = serde_json::from_str::<serde_json::Value>(&meta).ok()?;
                (meta["crate_name"] == "meters")
                    .then(|| fs::read_to_string(path.join("table.json")).unwrap())
            })
            .collect::<Vec<_>>()
    };
    // Either project may check first.
    for (order, [first, second]) in [
        ("loud-first", [&loud, &quiet]),
        ("quiet-first", [&quiet, &loud]),
    ] {
        let home = root.join(format!("home-{order}"));
        for project in [first, second] {
            let _ = fs::remove_dir_all(project.join("target"));
            let checked = rawr_import_with_home(project, &["check"], &home);
            assert!(
                checked.status.success(),
                "{order}, {}:\nstdout:\n{}\nstderr:\n{}",
                project.display(),
                text(&checked.stdout),
                text(&checked.stderr)
            );
        }
        let tables = shared(&home);
        assert_eq!(
            tables.len(),
            1,
            "{order}: both projects share meters's table"
        );
        assert!(
            !tables[0].contains("\"feet\""),
            "{order}: meters's table names feet, which meters does not reach"
        );
    }
}

/// The declared inputs of a shared immutable crate are checked before both
/// `check` and a remembered warm run consume its API. The unchanged path still
/// shares across projects without a nightly build.
#[test]
fn shared_git_bindings_validate_declared_file_and_environment_before_replay() {
    let root = crate::support::fresh("shared-script-inputs");
    let dependency = root.join("dependency");
    fs::create_dir_all(dependency.join("src")).unwrap();
    fs::write(
        dependency.join("Cargo.toml"),
        "[package]\nname='binding-input-fixture'\nversion='0.1.0'\nedition='2021'\n[workspace]\n",
    )
    .unwrap();
    fs::write(
        dependency.join("src/lib.rs"),
        "#[cfg(narrow)]\npub fn only_when_narrow() -> usize { width() }\npub fn width() -> usize { env!(\"BINDING_WIDTH\").len() }\n",
    )
    .unwrap();
    fs::write(
        dependency.join("build.rs"),
        r#"
fn main() {
    let path = std::env::var("BINDING_INPUT_FILE").unwrap();
    let mode = std::env::var("BINDING_INPUT_MODE").unwrap();
    let input = std::fs::read_to_string(&path).unwrap();
    println!("cargo:rerun-if-env-changed=BINDING_INPUT_FILE");
    println!("cargo:rerun-if-env-changed=BINDING_INPUT_MODE");
    println!("cargo:rerun-if-changed={path}");
    println!("cargo:rustc-check-cfg=cfg(narrow)");
    println!("cargo:rustc-env=BINDING_WIDTH={input}{mode}");
    if input == "short" && mode == "small" {
        println!("cargo:rustc-cfg=narrow");
    }
}
"#,
    )
    .unwrap();
    for args in [
        vec!["init", "--quiet"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "binding input fixture",
        ],
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(&dependency)
            .status()
            .unwrap()
            .success());
    }
    let revision = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&dependency)
        .output()
        .unwrap();
    assert!(revision.status.success());
    let revision = text(&revision.stdout);
    let input = root.join("declared.txt");
    fs::write(&input, "short").unwrap();
    let projects = ["first", "checked", "warm"].map(|name| root.join(name));
    for project in &projects {
        fs::create_dir_all(project.join("src")).unwrap();
        fs::write(project.join("Cargo.toml"), format!("[package]\nname='binding-input-app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nbinding-input-fixture={{git='file://{}',rev='{}'}}\n[workspace]\n", dependency.display(), revision.trim())).unwrap();
        // It calls `width` too, which the live program below calls: a
        // shared table holds what its programs demanded of the crate.
        fs::write(project.join("src/main.rs"), "// rawr\nuse binding_input_fixture::{only_when_narrow, width};\nfn main() { println!(\"{}\", only_when_narrow().min(width())); }\n").unwrap();
    }
    let run = |project: &Path, action: &str, mode: &str| {
        crate::support::rawr_import()
            .args([action])
            .arg(project)
            .env("RAWR_HOME", crate::support::runtime_home())
            .env("BINDING_INPUT_FILE", &input)
            .env("BINDING_INPUT_MODE", mode)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap()
    };
    for project in &projects {
        let output = run(project, "run", "small");
        assert!(
            output.status.success(),
            "{}\n{}",
            text(&output.stdout),
            text(&output.stderr)
        );
        assert_eq!(text(&output.stdout), "10\n");
    }
    for project in &projects[1..] {
        assert!(
            !nightly_built(project),
            "unchanged crate should replay without nightly: {}",
            project.display()
        );
        let output = run(project, "run", "small");
        assert!(output.status.success(), "{}", text(&output.stderr));
        assert!(!nightly_built(project));
        assert!(project.join("target/rawr/shared/remembered.json").is_file());
    }
    let checked = run(&projects[1], "check", "small");
    assert!(checked.status.success(), "{}", text(&checked.stderr));
    assert!(!nightly_built(&projects[1]));
    fs::write(&input, "long").unwrap();
    let changed = run(&projects[1], "check", "small");
    assert!(
        !changed.status.success(),
        "changed file replayed old API: {}",
        text(&changed.stdout)
    );
    assert!(
        !text(&changed.stdout).contains("Checked "),
        "Rawr accepted the stale API before Cargo diagnosed it"
    );
    assert!(
        text(&changed.stderr).contains("only_when_narrow"),
        "{}",
        text(&changed.stderr)
    );
    fs::write(&input, "short").unwrap();
    let changed = run(&projects[2], "run", "large");
    assert!(
        !changed.status.success(),
        "changed environment replayed old API: {}",
        text(&changed.stdout)
    );
    assert!(
        text(&changed.stderr).contains("only_when_narrow"),
        "{}",
        text(&changed.stderr)
    );

    // A fresh shared hit, then a remembered hit, must retain the external
    // declared path in the running program's watches. Its source stays put.
    let live = root.join("live");
    fs::create_dir_all(live.join("src")).unwrap();
    fs::copy(projects[0].join("Cargo.toml"), live.join("Cargo.toml")).unwrap();
    fs::write(live.join("src/main.rs"), "// rawr\nuse binding_input_fixture::width;\nfn main() { println!(\"width {}\", width()); let stdin = std::io::stdin(); let mut line = String::new(); stdin.read_line(&mut line).unwrap(); }\n").unwrap();
    let start = || {
        crate::support::start_with(
            &live,
            &[
                ("BINDING_INPUT_FILE", input.clone()),
                ("BINDING_INPUT_MODE", PathBuf::from("small")),
            ],
            &[],
            std::process::Stdio::piped(),
        )
    };
    let finish = |run: &mut crate::support::Run| {
        use std::io::Write as _;
        run.child.stdin.take().unwrap().write_all(b"\n").unwrap();
        assert!(
            run.child.wait().unwrap().success(),
            "{}",
            run.seen.join("\n")
        );
    };
    let mut shared = start();
    shared.until(|line| line == "width 10");
    assert!(!nightly_built(&live));
    finish(&mut shared);
    assert!(live.join("target/rawr/shared/remembered.json").is_file());
    let mut remembered = start();
    remembered.until(|line| line == "width 10");
    assert!(!nightly_built(&live));
    fs::write(&input, "longer").unwrap();
    remembered.until(|line| line == "width 11");
    assert!(
        remembered
            .seen
            .iter()
            .any(|line| line.contains("rawr: restarting: ")),
        "{}",
        remembered.seen.join("\n")
    );
    finish(&mut remembered);
}

/// A dependency whose build script gives a `cfg` only on a nightly
/// toolchain, which changes its API, is compiled by rawr's nightly with the
/// project's own output (D609.4): the adapter builds against the API the
/// project's stable compiler sees, the program prints the stable value, and
/// the crate's table is shared in rawr's home.
#[test]
fn a_build_script_cfg_only_the_nightly_gives_compiles_as_the_projects_build() {
    let root = crate::support::fresh("shared-adapter-drift");
    let dependency = root.join("dependency");
    fs::create_dir_all(dependency.join("src")).unwrap();
    fs::write(
        dependency.join("Cargo.toml"),
        "[workspace]\n[package]\nname='adapter-drift-fixture'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(
        dependency.join("src/lib.rs"),
        "#[cfg(nightly_api)]\npub fn value() -> u32 { 7 }\n#[cfg(not(nightly_api))]\npub fn value() -> &'static str { \"seven\" }\n",
    )
    .unwrap();
    fs::write(
        dependency.join("build.rs"),
        r#"fn main() {
    let rustc = std::env::var_os("RUSTC").unwrap();
    let version = std::process::Command::new(rustc).arg("--version").output().unwrap();
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rustc-check-cfg=cfg(nightly_api)");
    if String::from_utf8(version.stdout).unwrap().contains("nightly") {
        println!("cargo:rustc-cfg=nightly_api");
    }
}
"#,
    )
    .unwrap();
    for args in [
        vec!["init", "--quiet"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "adapter drift fixture",
        ],
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(&dependency)
            .status()
            .unwrap()
            .success());
    }
    let revision = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&dependency)
        .output()
        .unwrap();
    assert!(revision.status.success());
    let project = root.join("project");
    fs::create_dir_all(project.join("src")).unwrap();
    fs::write(
        project.join("Cargo.toml"),
        format!("[workspace]\n[package]\nname='adapter-drift-app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nadapter-drift-fixture={{git='file://{}',rev='{}'}}\n", dependency.display(), text(&revision.stdout).trim()),
    )
    .unwrap();
    fs::write(
        project.join("src/main.rs"),
        "// rawr\nuse adapter_drift_fixture::value;\nfn main() { println!(\"{}\", value()); }\n",
    )
    .unwrap();
    let home = crate::support::runtime_home();
    let output = crate::support::rawr_import()
        .arg("run")
        .arg(&project)
        .env("RAWR_HOME", &home)
        .env("RUSTUP_TOOLCHAIN", "stable")
        .env_remove("RUSTC")
        .env_remove("CARGO_BUILD_RUSTC")
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert_eq!(text(&output.stdout).trim(), "seven");
    let published = fs::read_dir(home_format(&home, "bindings"))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let path = entry.ok()?.path().join("meta.json");
            let meta: serde_json::Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
            // The home outlives the test, and each run commits the
            // fixture anew: only this run's revision counts.
            let revision = text(&revision.stdout);
            let ours = meta["scripts"]
                .as_object()?
                .keys()
                .any(|package| package.contains(revision.trim()));
            (meta["crate_name"] == "adapter_drift_fixture" && ours).then_some(meta)
        })
        .count();
    assert_eq!(published, 1, "the project's API was not shared");
}

/// A dependency's build script that reads an environment variable it never
/// declares keeps, in the shared nightly directory, the output of whichever
/// project last ran it (Cargo's rule). A project whose own build gives the
/// script other output runs it again there once, and its program prints its
/// own value, as `cargo run` does (D742). `check` does the same.
#[test]
fn an_undeclared_build_script_input_runs_again_for_the_project_whose_build_differs() {
    let root = crate::support::fresh("shared-undeclared-env");
    let dependency = root.join("dependency");
    fs::create_dir_all(dependency.join("src")).unwrap();
    fs::write(
        dependency.join("Cargo.toml"),
        "[workspace]\n[package]\nname='undeclared-env-fixture'\nversion='0.1.0'\nedition='2021'\n",
    )
    .unwrap();
    fs::write(
        dependency.join("src/lib.rs"),
        "const fn parse(text: &str) -> u32 {\n    let bytes = text.as_bytes();\n    let mut value = 0;\n    let mut index = 0;\n    while index < bytes.len() {\n        value = value * 10 + (bytes[index] - b'0') as u32;\n        index += 1;\n    }\n    value\n}\npub const VALUE: u32 = parse(env!(\"UNDECLARED_VALUE\"));\n",
    )
    .unwrap();
    // Declares only itself: the variable it reads is an undeclared input.
    fs::write(
        dependency.join("build.rs"),
        r#"fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let value = std::env::var("RAWR_UNDECLARED_VALUE").unwrap();
    println!("cargo:rustc-env=UNDECLARED_VALUE={value}");
}
"#,
    )
    .unwrap();
    for args in [
        vec!["init", "--quiet"],
        vec!["add", "."],
        vec![
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "undeclared environment fixture",
        ],
    ] {
        assert!(Command::new("git")
            .args(args)
            .current_dir(&dependency)
            .status()
            .unwrap()
            .success());
    }
    let revision = Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(&dependency)
        .output()
        .unwrap();
    assert!(revision.status.success());
    let revision = text(&revision.stdout);
    let projects = ["first", "second", "checked"].map(|name| root.join(name));
    for project in &projects {
        fs::create_dir_all(project.join("src")).unwrap();
        fs::write(
            project.join("Cargo.toml"),
            format!("[workspace]\n[package]\nname='undeclared-env-app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nundeclared-env-fixture={{git='file://{}',rev='{}'}}\n", dependency.display(), revision.trim()),
        )
        .unwrap();
        fs::write(
            project.join("src/main.rs"),
            "// rawr\nfn main() {\n    println!(\"value {}\", undeclared_env_fixture::VALUE);\n}\n",
        )
        .unwrap();
    }
    let home = root.join("rawr-home");
    let run = |project: &Path, action: &str, value: &str| {
        crate::support::rawr_import()
            .arg(action)
            .arg(project)
            .env("RAWR_HOME", &home)
            .env("RAWR_RUNTIME_HOME", crate::support::runtime_home())
            .env("RAWR_UNDECLARED_VALUE", value)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap()
    };
    // A run again says nothing: it shows as the nightly's run of the
    // script, whose output Cargo writes anew.
    let script_runs = || {
        fn walk(path: &Path, found: &mut Vec<(PathBuf, std::time::SystemTime)>) {
            for entry in fs::read_dir(path).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, found);
                } else if path.file_name().is_some_and(|name| name == "output")
                    && path.parent().and_then(Path::file_name).is_some_and(|name| {
                        name.to_string_lossy()
                            .starts_with("undeclared-env-fixture-")
                    })
                    && let Ok(modified) = entry.metadata().and_then(|meta| meta.modified())
                {
                    found.push((path, modified));
                }
            }
        }
        let mut found = Vec::new();
        walk(&nightly_directory(&home), &mut found);
        found
    };
    let seen = std::cell::RefCell::new(script_runs());
    let reruns = |output: &Output| {
        let now = script_runs();
        let rerun = seen
            .borrow()
            .iter()
            .filter(|(path, modified)| {
                now.iter()
                    .any(|(again, since)| again == path && since != modified)
            })
            .count();
        *seen.borrow_mut() = now;
        assert!(
            !text(&output.stderr).contains("running it again in rawr's nightly build"),
            "{}",
            text(&output.stderr)
        );
        rerun.min(1)
    };
    let first = run(&projects[0], "run", "1");
    assert!(first.status.success(), "{}", text(&first.stderr));
    assert_eq!(text(&first.stdout), "value 1\n");
    assert_eq!(reruns(&first), 0, "{}", text(&first.stderr));
    // The nightly's run of the script holds the first project's value; the
    // second project's build gives its own.
    let second = run(&projects[1], "run", "2");
    assert!(second.status.success(), "{}", text(&second.stderr));
    assert_eq!(
        text(&second.stdout),
        "value 2\n",
        "{}",
        text(&second.stderr)
    );
    assert_eq!(reruns(&second), 1, "{}", text(&second.stderr));
    assert!(
        !text(&second.stderr).contains("toolchain"),
        "a stale shared run was blamed on the toolchain: {}",
        text(&second.stderr)
    );
    // What it extracted is shared under its value: its next run replays it.
    let again = run(&projects[1], "run", "2");
    assert!(again.status.success(), "{}", text(&again.stderr));
    assert_eq!(text(&again.stdout), "value 2\n");
    assert_eq!(reruns(&again), 0, "{}", text(&again.stderr));
    let checked = run(&projects[2], "check", "3");
    assert!(checked.status.success(), "{}", text(&checked.stderr));
    assert_eq!(reruns(&checked), 1, "{}", text(&checked.stderr));
    let ran = run(&projects[2], "run", "3");
    assert!(ran.status.success(), "{}", text(&ran.stderr));
    assert_eq!(text(&ran.stdout), "value 3\n", "{}", text(&ran.stderr));
    assert_eq!(reruns(&ran), 0, "{}", text(&ran.stderr));
    let _ = fs::remove_dir_all(&root);
}

/// A variable a build script declares with `rerun-if-env-changed` and that
/// the project's `.cargo/config.toml` sets in `[env]` has the value Cargo
/// gives the script, and a change to `[env]` runs the script again (#1137).
#[test]
fn a_declared_variable_set_by_cargo_env_config_runs_as_under_cargo() {
    let base = crate::support::fresh("plain-env-config");
    let root = base.join("app");
    project(
        &base,
        &[
            (
                "app/Cargo.toml",
                "[workspace]\n[package]\nname='env-config-app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nenv-config-fixture={path='../fixture'}\n",
            ),
            (
                "app/src/main.rs",
                "// rawr\nfn main() {\n    println!(\"value {}\", env_config_fixture::value());\n}\n",
            ),
            (
                "fixture/Cargo.toml",
                "[workspace]\n[package]\nname='env-config-fixture'\nversion='0.1.0'\nedition='2021'\n",
            ),
            (
                "fixture/src/lib.rs",
                "pub fn value() -> &'static str {\n    env!(\"BAKED_ENV_CONFIG_VALUE\")\n}\n",
            ),
            (
                "fixture/build.rs",
                r#"fn main() {
    println!("cargo:rerun-if-env-changed=RAWR_ENV_CONFIG_VALUE");
    let value = std::env::var("RAWR_ENV_CONFIG_VALUE").unwrap();
    println!("cargo:rustc-env=BAKED_ENV_CONFIG_VALUE={value}");
}
"#,
            ),
        ],
    );
    let configure = |value: &str| {
        fs::create_dir_all(root.join(".cargo")).unwrap();
        fs::write(
            root.join(".cargo/config.toml"),
            format!("[env]\nRAWR_ENV_CONFIG_VALUE = '{value}'\n"),
        )
        .unwrap();
    };
    let cargo = || {
        Command::new("cargo")
            .args(["run", "-q"])
            .current_dir(&root)
            .env_remove("RAWR_ENV_CONFIG_VALUE")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .output()
            .unwrap()
    };
    let rawr = || {
        crate::support::rawr_import()
            .arg("run")
            .arg(&root)
            .env("RAWR_HOME", base.join("rawr-home"))
            .env("RAWR_RUNTIME_HOME", crate::support::runtime_home())
            .env_remove("RAWR_ENV_CONFIG_VALUE")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap()
    };
    for value in ["configured", "changed"] {
        configure(value);
        let native = cargo();
        assert!(native.status.success(), "{}", text(&native.stderr));
        assert_eq!(text(&native.stdout), format!("value {value}\n"));
        let ran = rawr();
        assert!(ran.status.success(), "{}", text(&ran.stderr));
        assert_eq!(
            text(&ran.stdout),
            text(&native.stdout),
            "{}",
            text(&ran.stderr)
        );
    }
    let _ = fs::remove_dir_all(&base);
}

/// A dependency whose build script and `include_str!` read through a
/// symlinked directory and a symlinked file, as an SDK path from
/// `xcrun --show-sdk-path` is read, builds as under Cargo. Repointing both
/// links runs the script and builds the crate again, and so does editing a
/// target, as `cargo run` does.
#[cfg(unix)]
#[test]
fn inputs_read_through_symlinks_build_and_a_repointed_link_rebuilds() {
    use std::os::unix::fs::symlink;

    let base = crate::support::fresh("plain-symlink-inputs");
    let root = base.join("app");
    project(
        &base,
        &[
            (
                "app/Cargo.toml",
                "[workspace]\n[package]\nname='symlink-inputs-app'\nversion='0.1.0'\nedition='2021'\n[dependencies]\nsymlink-inputs-fixture={path='../fixture'}\n",
            ),
            (
                "app/src/main.rs",
                "// rawr\nfn main() {\n    println!(\"{}\", symlink_inputs_fixture::describe());\n}\n",
            ),
            (
                "fixture/Cargo.toml",
                "[workspace]\n[package]\nname='symlink-inputs-fixture'\nversion='0.1.0'\nedition='2021'\n",
            ),
            (
                "fixture/src/lib.rs",
                "pub fn describe() -> String {\n    format!(\n        \"script {} include {} {}\",\n        env!(\"SYMLINK_SCRIPT_READ\"),\n        include_str!(\"../note.txt\").trim(),\n        include_str!(\"../linked/assets/logo.txt\").trim(),\n    )\n}\n",
            ),
            (
                "fixture/build.rs",
                r#"fn main() {
    println!("cargo:rerun-if-changed=linked");
    println!("cargo:rerun-if-changed=note.txt");
    println!("cargo:rerun-if-changed=linked/assets/logo.txt");
    let note = std::fs::read_to_string("note.txt").unwrap();
    let logo = std::fs::read_to_string("linked/assets/logo.txt").unwrap();
    println!("cargo:rustc-env=SYMLINK_SCRIPT_READ={} {}", note.trim(), logo.trim());
}
"#,
            ),
            ("fixture/data-a/note.txt", "alpha\n"),
            ("fixture/data-a/assets/logo.txt", "red\n"),
        ],
    );
    let fixture = base.join("fixture");
    let point = |data: &str| {
        let _ = fs::remove_file(fixture.join("linked"));
        let _ = fs::remove_file(fixture.join("note.txt"));
        symlink(data, fixture.join("linked")).unwrap();
        symlink(format!("{data}/note.txt"), fixture.join("note.txt")).unwrap();
    };
    let cargo = || {
        Command::new("cargo")
            .args(["run", "-q"])
            .current_dir(&root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .output()
            .unwrap()
    };
    let rawr = || {
        crate::support::rawr_import()
            .arg("run")
            .arg(&root)
            .env("RAWR_HOME", base.join("rawr-home"))
            .env("RAWR_RUNTIME_HOME", crate::support::runtime_home())
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RAWR_VERBOSE")
            .output()
            .unwrap()
    };
    let matches = |expected: &str, again: bool| {
        let native = cargo();
        assert!(native.status.success(), "{}", text(&native.stderr));
        assert_eq!(text(&native.stdout), expected);
        for _ in 0..if again { 2 } else { 1 } {
            let ran = rawr();
            assert!(ran.status.success(), "{}", text(&ran.stderr));
            assert_eq!(text(&ran.stdout), expected, "{}", text(&ran.stderr));
        }
    };
    point("data-a");
    // The second run replays the stored inputs through the links.
    matches("script alpha red include alpha red\n", true);
    // Both links now point at another directory, written after the build.
    fs::create_dir_all(fixture.join("data-b/assets")).unwrap();
    fs::write(fixture.join("data-b/note.txt"), "beta\n").unwrap();
    fs::write(fixture.join("data-b/assets/logo.txt"), "blue\n").unwrap();
    point("data-b");
    matches("script beta blue include beta blue\n", false);
    // An edit to a link's target.
    fs::write(fixture.join("data-b/assets/logo.txt"), "green\n").unwrap();
    matches("script beta green include beta green\n", false);
    let _ = fs::remove_dir_all(&base);
}

/// A marked `main` gets the arguments after `--` and stdin, as under
/// `cargo run`, and a save while it waits on stdin restarts it on the same
/// stdin (D500.1).
#[test]
fn a_marked_main_gets_its_arguments_and_stdin_and_restarts_on_a_save() {
    use std::io::Write as _;
    use std::time::Duration;

    const ARGUMENTS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/plain-arguments"
    );
    let root = crate::support::fresh("plain-arguments");
    copy(Path::new(ARGUMENTS), &root);
    let main = root.join("src/main.rs");
    let mut run = crate::support::start_with(
        &root,
        &[],
        &["one", "two words"],
        std::process::Stdio::piped(),
    );
    let mut stdin = run.child.stdin.take().unwrap();

    let name = run.until(|line| line.starts_with("name "));
    assert!(
        name.ends_with("/target/debug/plain-arguments"),
        "{}",
        run.seen.join("\n")
    );
    run.until(|line| line == "arg one");
    run.until(|line| line == "arg two words");
    stdin.write_all(b"1.2.3\n").unwrap();
    run.until(|line| line == "major 1");

    // The program waits on stdin; a save restarts it with the same
    // arguments, and the next line goes to the new one.
    std::thread::sleep(Duration::from_secs(2));
    let text = fs::read_to_string(&main).unwrap();
    fs::write(&main, text.replace("\"major\"", "\"Major\"")).unwrap();
    run.until(|line| line.starts_with("name "));
    assert!(
        run.seen
            .iter()
            .any(|line| line.ends_with("rawr: restarting: the source changed")),
        "{}",
        run.seen.join("\n")
    );
    run.until(|line| line == "arg two words");
    stdin.write_all(b"4.5.6\n").unwrap();
    run.until(|line| line == "Major 4");
    drop(stdin);
    run.until(|line| line == "done");
    let status = run.child.wait().unwrap();
    assert!(status.success(), "{}", run.seen.join("\n"));
}

/// A dependency's `macro_rules!` macros expand from its source as rustc
/// expands them, and the program prints what `cargo run` prints: `$crate`
/// paths into a crate the program does not name and to `#[doc(hidden)]`
/// items, repetitions with separators, a macro calling itself or a hidden
/// macro the program never names through `$crate` (#1152), `stringify!`
/// of a fragment, a trait method called by its path,
/// and a local of the macro's own beside the caller's (T215).
#[test]
fn a_dependencys_macro_rules_expand_from_its_source() {
    const MACROS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plain-macros");
    let root = crate::support::fresh("plain-macros");
    copy(Path::new(MACROS), &root);

    let run = rawr_import(&root, &["run"]);

    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(
        text(&run.stdout),
        "0 3 22\n8\n40 8\n116\n208\n(\"0x123\", 5)\n220 220\n"
    );
}

/// A dependency's call where an item goes whose rules match `#[cfg(..)]`
/// attributes, and call themselves through `$crate` with a `#[cfg(..)]`
/// on each call, expands to the items of the branch whose `cfg` holds
/// (#2236). The output is `cargo run`'s.
#[test]
fn a_dependencys_cfg_macro_keeps_the_branch_whose_cfg_holds() {
    const MACROS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/plain-crate-macros"
    );
    let root = crate::support::fresh("plain-crate-macros");
    copy(Path::new(MACROS), &root);

    let run = rawr_import(&root, &["run"]);

    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "unix\n");
}

/// A dependency's `macro_rules!` call where an item goes declares the
/// items it expands to in its module or block, as rustc does (#2183): a
/// struct, its inherent impl and an impl of the crate's trait through
/// `$crate`.
#[test]
fn a_dependencys_macro_call_in_item_position_declares_its_items() {
    const MACROS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plain-macros");
    let root = crate::support::fresh("plain-item-macros");
    copy(Path::new(MACROS), &root);
    fs::write(
        root.join("src/main.rs"),
        "// rawr\n\
         use outer::Measure;\n\
         \n\
         outer::counter!(Ticks, 3);\n\
         \n\
         fn main() {\n\
         \x20   let ticks = Ticks::START.next();\n\
         \x20   println!(\"{} {ticks:?} {}\", ticks.get(), ticks.measure());\n\
         \x20   outer::counter!(Laps, 8);\n\
         \x20   println!(\"{}\", Laps::START.next().get());\n\
         }\n",
    )
    .unwrap();

    let run = rawr_import(&root, &["run"]);

    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "4 Ticks(4) 40\n9\n");
}

/// A dependency's `macro_rules!` call used as an expression is laid out
/// as one where an item goes is (#2196): the `mod` its block declares
/// loads as a module, whose type alias a `let` names through it (#2189).
/// A path through the crate's re-export of a std trait whose module is
/// private names the trait's function.
#[test]
fn a_dependencys_macro_used_as_an_expression_declares_its_blocks_items() {
    const MACROS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plain-macros");
    let root = crate::support::fresh("plain-expression-macros");
    copy(Path::new(MACROS), &root);
    fs::write(
        root.join("src/main.rs"),
        "// rawr\n\
         fn main() {\n\
         \x20   let tally = outer::tally!(5, 6, 7);\n\
         \x20   let items = outer::IntoIterator::into_iter(vec![1, 2]).count();\n\
         \x20   println!(\"{tally} {items}\");\n\
         }\n",
    )
    .unwrap();

    let run = rawr_import(&root, &["run"]);

    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "3 2\n");
}

/// `rawr test` of a program with a Rust dependency runs its tests in its
/// runner, built as `cargo test` builds them, and reports what `cargo
/// test` reports: each test's result, a failure's output and panic, and
/// libtest's status (#1653).
#[test]
fn rawr_test_of_a_program_with_a_dependency_reports_what_cargo_test_reports() {
    let root = crate::support::fresh("plain-tests");
    copy(Path::new(FIXTURE), &root);
    let main = root.join("src/main.rs");
    let mut text_of_main = fs::read_to_string(&main).unwrap();
    text_of_main.push_str(
        "\n#[cfg(test)]\nmod tests {\n    use semver::Version;\n\n    #[test]\n    \
         fn parses() {\n        assert_eq!(Version::parse(\"1.2.3\").unwrap().minor, 2);\n    \
         }\n\n    #[test]\n    fn compares() {\n        println!(\"comparing\");\n        \
         assert_eq!(Version::parse(\"2.0.0\").unwrap().major, 1);\n    }\n\n    #[test]\n    \
         #[should_panic(expected = \"unexpected\")]\n    fn rejects() {\n        \
         Version::parse(\"x\").expect(\"unexpected\");\n    }\n}\n",
    );
    fs::write(&main, text_of_main).unwrap();

    let rawr = rawr_import(&root, &["test"]);
    let cargo = Command::new("cargo")
        .args(["test", "--", "--test-threads=1"])
        .current_dir(&root)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RUSTUP_TOOLCHAIN")
        .output()
        .unwrap();

    let report = libtest_report;
    assert!(
        report(&rawr).contains("test tests::compares ... FAILED"),
        "stdout:\n{}\nstderr:\n{}",
        text(&rawr.stdout),
        text(&rawr.stderr)
    );
    assert_eq!(report(&rawr), report(&cargo), "{}", text(&cargo.stderr));
    assert_eq!(rawr.status.code(), Some(101));
    assert_eq!(rawr.status.code(), cargo.status.code());
    // rustc accepts the tests, so `cargo check` reports nothing.
    assert!(
        !text(&rawr.stderr).contains("cargo check found"),
        "{}",
        text(&rawr.stderr)
    );
}

/// `output`'s report of libtest's, without what differs between two runs
/// of one build: the time taken, and the id a panicking thread's name is
/// printed with.
fn libtest_report(output: &Output) -> String {
    text(&output.stdout)
        .lines()
        .map(|line| match line.split_once(" finished in ") {
            Some((result, _)) => result.to_owned(),
            None => match (line.split_once("' ("), line.split_once(") panicked at ")) {
                (Some((thread, _)), Some((_, place))) => {
                    format!("{thread}' panicked at {place}")
                }
                _ => line.to_owned(),
            },
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// A test that panics in a dependency's code fails alone under `rawr
/// test`, as libtest's test thread catches it (#2254): the panic is
/// printed on a thread named after the test, with the test's output, the
/// tests after it run, a `#[should_panic]` test passes on a dependency's
/// panic, and the report and status are `cargo test`'s.
#[test]
fn rawr_test_catches_a_panic_in_a_dependencys_code_per_test() {
    let root = crate::support::fresh("plain-test-native-panic");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("checked/src")).unwrap();
    fs::copy(
        Path::new(FIXTURE).join("rust-toolchain.toml"),
        root.join("rust-toolchain.toml"),
    )
    .unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"native-panic\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
         publish = false\n\n[dependencies]\nchecked = { path = \"checked\" }\n\n[workspace]\n",
    )
    .unwrap();
    fs::write(
        root.join("checked/Cargo.toml"),
        "[package]\nname = \"checked\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    fs::write(
        root.join("checked/src/lib.rs"),
        "pub fn below_ten(n: u32) -> u32 {\n    assert!(n < 10, \"too big: {n}\");\n    n\n}\n",
    )
    .unwrap();
    fs::write(
        root.join("src/main.rs"),
        "// rawr\nfn main() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    \
         fn a_panics_in_the_dependency() {\n        println!(\"checking\");\n        \
         checked::below_ten(12);\n    }\n\n    #[test]\n    fn b_passes() {\n        \
         assert_eq!(checked::below_ten(3), 3);\n    }\n\n    #[test]\n    \
         #[should_panic(expected = \"too big\")]\n    fn c_expects_the_panic() {\n        \
         checked::below_ten(11);\n    }\n}\n",
    )
    .unwrap();

    // Captured, a test's lines read the same on any number of threads.
    let rawr = rawr_import(&root, &["test"]);
    let cargo = Command::new("cargo")
        .args(["test", "--", "--test-threads=1"])
        .current_dir(&root)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RUSTUP_TOOLCHAIN")
        .output()
        .unwrap();

    assert!(
        libtest_report(&rawr).contains("test result: FAILED. 2 passed; 1 failed;"),
        "stdout:\n{}\nstderr:\n{}",
        text(&rawr.stdout),
        text(&rawr.stderr)
    );
    assert_eq!(
        libtest_report(&rawr),
        libtest_report(&cargo),
        "{}",
        text(&cargo.stderr)
    );
    assert_eq!(rawr.status.code(), Some(101));
    assert_eq!(rawr.status.code(), cargo.status.code());
}

/// A dependency's `#[track_caller]` function or method that panics, as an
/// unwrap-like helper does, names the program's call, as `cargo run`
/// prints it (#1952): a function call at its start, and a method call at
/// the method's name.
#[test]
fn a_dependencys_track_caller_panic_names_the_programs_call() {
    let root = crate::support::fresh("plain-track-caller-panic");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("checked/src")).unwrap();
    fs::copy(
        Path::new(FIXTURE).join("rust-toolchain.toml"),
        root.join("rust-toolchain.toml"),
    )
    .unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"track-caller-panic\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
         publish = false\n\n[dependencies]\nchecked = { path = \"checked\" }\n\n[workspace]\n",
    )
    .unwrap();
    fs::write(
        root.join("checked/Cargo.toml"),
        "[package]\nname = \"checked\"\nversion = \"0.1.0\"\nedition = \"2024\"\npublish = false\n",
    )
    .unwrap();
    fs::write(
        root.join("checked/src/lib.rs"),
        "#[track_caller]\npub fn below_ten(n: u32) -> u32 {\n    assert!(n < 10, \"too big: {n}\");\n    \
         n\n}\n\npub struct Gauge(u32);\n\nimpl Gauge {\n    pub fn new(n: u32) -> Self {\n        \
         Gauge(n)\n    }\n\n    #[track_caller]\n    pub fn read(&self) -> u32 {\n        \
         if self.0 >= 10 {\n            panic!(\"over: {}\", self.0);\n        }\n        \
         self.0\n    }\n}\n",
    )
    .unwrap();
    // The panic Rust's hook prints, without the thread's id, which
    // differs from run to run.
    let panic = |output: &Output| -> Vec<String> {
        text(&output.stderr)
            .lines()
            .skip_while(|line| !line.starts_with("thread 'main' ("))
            .map(|line| match line.split_once(") panicked at ") {
                Some((_, place)) => format!("thread 'main' panicked at {place}"),
                None => line.to_owned(),
            })
            .collect()
    };
    for (main, place) in [
        (
            "// rawr\nfn main() {\n    println!(\"{}\", checked::below_ten(3));\n    \
             checked::below_ten(12);\n}\n",
            "src/main.rs:4:5:",
        ),
        (
            "// rawr\nfn main() {\n    let gauge = checked::Gauge::new(12);\n    \
             println!(\"read\");\n    gauge.read();\n}\n",
            "src/main.rs:5:11:",
        ),
    ] {
        fs::write(root.join("src/main.rs"), main).unwrap();
        let rawr = rawr_import(&root, &["run"]);
        let cargo = Command::new("cargo")
            .args(["run", "-q"])
            .current_dir(&root)
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .env_remove("RUSTUP_TOOLCHAIN")
            .env_remove("RUST_BACKTRACE")
            .output()
            .unwrap();
        assert_eq!(
            panic(&cargo).first().map(String::as_str),
            Some(format!("thread 'main' panicked at {place}").as_str()),
            "{}",
            text(&cargo.stderr)
        );
        assert_eq!(panic(&rawr), panic(&cargo), "{}", text(&rawr.stderr));
        let stderr = text(&rawr.stderr);
        let lines: Vec<&str> = stderr.lines().collect();
        let header = lines
            .iter()
            .position(|line| line.starts_with("thread 'main' ("));
        assert!(
            header.is_some_and(|at| at > 0 && lines[at - 1].is_empty()),
            "a blank line comes before the panic: {stderr}"
        );
        assert_eq!(text(&rawr.stdout), text(&cargo.stdout));
        assert_eq!(rawr.status.code(), Some(101));
    }
}

/// `rawr test` links the package's `[dev-dependencies]` into its tests
/// alone, as `cargo test` links them into the test harness (#1703): a
/// test that uses one runs, and `rawr run` of the same program builds
/// without it.
#[test]
fn rawr_test_links_dev_dependencies_into_the_tests() {
    let root = crate::support::fresh("plain-dev-dependencies");
    copy(Path::new(FIXTURE), &root);
    let manifest = root.join("Cargo.toml");
    let text_of_manifest = fs::read_to_string(&manifest)
        .unwrap()
        .replace("[dependencies]", "[dev-dependencies]");
    fs::write(&manifest, text_of_manifest).unwrap();
    fs::write(
        root.join("src/main.rs"),
        "// rawr\nfn main() {\n    println!(\"no dependency\");\n}\n\n#[cfg(test)]\nmod tests {\n    \
         use semver::Version;\n\n    #[test]\n    fn parses() {\n        \
         assert_eq!(Version::parse(\"1.2.3\").unwrap().minor, 2);\n    }\n}\n",
    )
    .unwrap();

    let tested = rawr_import(&root, &["test"]);
    assert!(
        tested.status.success() && text(&tested.stdout).contains("test tests::parses ... ok"),
        "stdout:\n{}\nstderr:\n{}",
        text(&tested.stdout),
        text(&tested.stderr)
    );
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "no dependency\n");
}

/// A save during `rawr test --features gated` parses the program as the
/// test run's start did, with `cfg(test)` and the feature holding (#2194):
/// the save the runner admits at the next test's call still has that
/// test, so it runs and passes, and no restart runs the program's `main`.
#[test]
fn a_save_during_rawr_test_keeps_the_tests_and_their_features() {
    let root = crate::support::fresh("plain-test-save");
    copy(Path::new(FIXTURE), &root);
    let manifest = root.join("Cargo.toml");
    let text_of_manifest = fs::read_to_string(&manifest)
        .unwrap()
        .replace("[dependencies]", "[features]\ngated = []\n\n[dependencies]");
    fs::write(&manifest, text_of_manifest).unwrap();
    let main = root.join("src/main.rs");
    fs::write(
        &main,
        "// rawr\nconst SAVED: u64 = 1;\n\nfn main() {\n    println!(\"main ran {SAVED}\");\n}\n\n\
         #[cfg(test)]\nmod tests {\n    #[cfg(feature = \"gated\")]\n    mod gated {\n        \
         #[test]\n        fn a_waits_for_the_save() {\n            \
         let go = concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/target/go\");\n            \
         while std::fs::read_to_string(go).is_err() {\n                \
         std::thread::sleep(std::time::Duration::from_millis(10));\n            }\n        }\n\n        \
         #[test]\n        fn b_runs_after_it() {\n            \
         assert_eq!(semver::Version::parse(\"1.2.3\").unwrap().minor, 2);\n        }\n    }\n}\n",
    )
    .unwrap();
    let go = root.join("target/go");
    let events = root.join("target/events.jsonl");
    let _ = fs::remove_file(&go);
    let _ = fs::remove_file(&events);

    let mut child = crate::support::rawr_import()
        .args(["test", "--features", "gated"])
        .arg(&*root)
        .args(["--", "--test-threads=1"])
        .env("RAWR_HOME", crate::support::runtime_home())
        .env("RAWR_RUNTIME_HOME", crate::support::runtime_home())
        .env("RAWR_MCP_EVENTS", &events)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    // Each wait ends with the event it waits on, or with the run.
    let mut heard = |event: &str| {
        while !fs::read_to_string(&events)
            .unwrap_or_default()
            .contains(event)
        {
            if child.try_wait().unwrap().is_some() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    };
    // The first test waits while the save reaches the runner, which
    // admits it at its next call: the second test's.
    heard("\"running\"");
    let text_of_main = fs::read_to_string(&main).unwrap();
    fs::write(
        &main,
        text_of_main.replace("const SAVED: u64 = 1;", "const SAVED: u64 = 2;"),
    )
    .unwrap();
    heard("\"queued\"");
    fs::write(&go, "").unwrap();
    let tested = child.wait_with_output().unwrap();

    let stdout = text(&tested.stdout);
    assert!(
        tested.status.success()
            && stdout.contains("test tests::gated::b_runs_after_it ... ok")
            && !stdout.contains("main ran"),
        "stdout:\n{stdout}\nstderr:\n{}",
        text(&tested.stderr)
    );
}

/// A crate's derive on a program type is expanded by rustc and its items
/// are program code (D740, #593). A local proc-macro crate's derive,
/// re-exported beside its trait as serde's is, runs on a top-level struct
/// and enum, a struct in a function's body and one in an inline module
/// named by its path, and prints what `cargo run` prints. So do serde's
/// `Serialize` and `Deserialize` through serde_json, on the saved state of
/// iced's todos too, and so does a program's own `Deserialize`.
#[test]
fn a_crates_derive_runs_from_its_expansion() {
    const DERIVES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plain-derives");
    let root = crate::support::fresh("plain-derives");
    copy(Path::new(DERIVES), &root);

    // serde's `Serialize` and `Deserialize`, from their expansions, run
    // as `cargo run` runs them.
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(
        text(&run.stdout),
        "{\"description\":\"write\",\"done\":false}\nTask { description: \"write\", done: false }\n"
    );

    // iced's todos' saved state: a field `#[serde(default = "..")]` fills
    // and one `#[serde(skip)]` leaves, uuid's own impls, a unit-variant
    // enum that serializes, a `Vec` of a program struct, and
    // `to_string_pretty`. Each derive's `__Field` is an item of its own.
    // The enum's `Deserialize` names its `VARIANTS` from a nested visitor
    // (#1631), lends `from_utf8_lossy` its bytes in a scope frame, and
    // infers `variant::<V>()`'s `V` from the arm's pattern, so a field of
    // it reads back and an unknown variant is serde's error (#1017).
    fs::copy(root.join("programs/saved.rs"), root.join("src/main.rs")).unwrap();
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(
        text(&run.stdout),
        concat!(
            "{\n",
            "  \"input_value\": \"pie\",\n",
            "  \"filter\": \"Active\",\n",
            "  \"tasks\": [\n",
            "    {\n",
            "      \"id\": \"67e55044-10b1-426f-9247-bb680e5fe0c8\",\n",
            "      \"description\": \"write\",\n",
            "      \"completed\": true\n",
            "    }\n",
            "  ]\n",
            "}\n",
            "SavedState { input_value: \"pie\", filter: Active, tasks: [Task { id: ",
            "67e55044-10b1-426f-9247-bb680e5fe0c8, description: \"write\", completed: true, ",
            "state: Idle }] }\n",
            "true Idle new\n",
            "\"All\"\n",
            "Err(\"unknown variant `Done`, expected one of `All`, `Active`, `Completed` ",
            "at line 1 column 6\")\n",
        )
    );

    // A hand-written `Deserialize` that names its trait through
    // `serde::de`, which serde's facade declares the method's `D` under
    // `serde::Deserialize`: the runner's impl takes `D` and its frame keeps
    // it, whatever the parameter's name (#1711).
    fs::copy(root.join("programs/celsius.rs"), root.join("src/main.rs")).unwrap();
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "Celsius(21.5)\n");

    fs::write(
        root.join("src/main.rs"),
        "// rawr\nuse shapes::Shape;\n\n#[derive(Debug, Shape)]\nstruct Square;\n\n\
         #[derive(Shape)]\nenum Tile {\n    Floor,\n}\n\n\
         mod round {\n    #[derive(shapes::Shape)]\n    pub struct Ring;\n}\n\n\
         fn main() {\n    #[derive(Shape)]\n    struct Circle;\n\n    \
         println!(\"{} {:?}\", Square.name(), Square);\n    \
         println!(\"{}\", Tile::Floor.name());\n    \
         println!(\"{}\", Circle.name());\n    \
         println!(\"{}\", round::Ring.name());\n}\n",
    )
    .unwrap();
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "Square Square\nTile\nCircle\nRing\n");
}

/// A crate derive's helper attributes are the attributes its item and the
/// item's members may carry, as the derive declares them, and any other is
/// rustc's "cannot find attribute" (#2516): `#[serde(..)]` beside serde's
/// derives, but neither `#[bogus]` there nor `#[serde(..)]` beside a derive
/// that declares no helper.
#[test]
fn a_crate_derives_helpers_are_the_attributes_its_item_may_carry() {
    const DERIVES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plain-derives");
    let root = crate::support::fresh("plain-derives-helpers");
    copy(Path::new(DERIVES), &root);
    let program = |derive: &str, attribute: &str| {
        format!(
            "// rawr\n#[allow(unused_imports)]\nuse serde::Serialize;\n\
             #[allow(unused_imports)]\nuse shapes::Shape;\n\n\
             #[derive({derive})]\nstruct Task {{\n    {attribute}\n    done: bool,\n}}\n\n\
             fn main() {{\n    let _ = Task {{ done: true }}.done;\n    println!(\"ran\");\n}}\n"
        )
    };
    fs::write(
        root.join("src/main.rs"),
        program("Serialize", "#[serde(rename = \"finished\")]"),
    )
    .unwrap();
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "ran\n");
    for (derive, attribute, name) in [
        ("Serialize", "#[bogus]", "bogus"),
        ("Shape", "#[serde(rename = \"finished\")]", "serde"),
    ] {
        fs::write(root.join("src/main.rs"), program(derive, attribute)).unwrap();
        let run = rawr_import(&root, &["run"]);
        let output = format!("{}{}", text(&run.stdout), text(&run.stderr));
        assert!(!run.status.success(), "{output}");
        assert!(
            output.contains(&format!("cannot find attribute `{name}` in this scope")),
            "{output}"
        );
        assert!(!output.contains("ran\n"), "{output}");
    }
}

/// A direct dependency that is a proc-macro crate, as `rust_decimal_macros`
/// is, is a host unit Cargo builds as a dylib, with no API to extract: a
/// native module expands its macro through Cargo's build, a marked module
/// beside it runs, and a marked module's call of the macro runs rustc's
/// expansion of it, expanded again when an edit changes its input (#1125).
/// It used to fail as if the manifest changed during the build, and so did
/// a direct `cdylib` or `dylib` dependency (the proc-macro issue).
#[test]
fn a_direct_proc_macro_dependency_expands_in_native_and_marked_code() {
    const PROC_MACRO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/plain-proc-macro"
    );
    let root = crate::support::fresh("plain-proc-macro");
    copy(Path::new(PROC_MACRO), &root);

    let checked = rawr_import(&root, &["check"]);
    assert!(
        checked.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&checked.stdout),
        text(&checked.stderr)
    );
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "42 value 43\n");

    let scale = |input: &str| {
        fs::write(
            root.join("src/scale.rs"),
            format!(
                "// rawr\npub fn label(value: i64) -> String {{\n    \
                 format!(\"value {{}}\", value + numerals::double!({input}))\n}}\n"
            ),
        )
        .unwrap();
    };
    // How many rounds a check of the program takes.
    let rounds = || {
        let checked = crate::support::rawr_import()
            .arg("check")
            .arg(&root)
            .env("RAWR_HOME", crate::support::runtime_home())
            .env("RAWR_RUNTIME_HOME", crate::support::runtime_home())
            .env("RAWR_VERBOSE", "1")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .output()
            .unwrap();
        let stderr = text(&checked.stderr);
        assert!(checked.status.success(), "{stderr}");
        stderr
            .lines()
            .find_map(|line| line.strip_prefix("rawr-import: check rounds "))
            .and_then(|rest| rest.split(',').next()?.parse::<usize>().ok())
            .unwrap_or_else(|| panic!("{stderr}"))
    };
    let calls = || {
        fs::read_dir(root.join("target/rawr/expand"))
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                let name = name.to_string_lossy();
                name.starts_with("call-") && name.ends_with(".rs")
            })
            .count()
    };
    scale("3");
    let one = rounds();
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "42 value 48\n");

    // Two calls an edit adds go to one driver run (#2151), and the call
    // the edit took out is removed once the check passes (#2152).
    fs::write(
        root.join("src/scale.rs"),
        "// rawr\npub fn label(value: i64) -> String {\n    \
         format!(\"value {}\", value + numerals::double!(5) + numerals::double!(6))\n}\n",
    )
    .unwrap();
    assert_eq!(rounds(), one);
    assert_eq!(calls(), 2);
    // An edit to the macro's crate expands each call again (#2152).
    let numerals = root.join("numerals/src/lib.rs");
    let macro_source = fs::read_to_string(&numerals).unwrap();
    fs::write(&numerals, macro_source.replace("* 2", "* 3")).unwrap();
    let run = rawr_import(&root, &["run"]);
    assert_eq!(text(&run.stdout), "63 value 96\n", "{}", text(&run.stderr));
    fs::write(&numerals, &macro_source).unwrap();
    scale("3");
    let run = rawr_import(&root, &["run"]);
    assert_eq!(text(&run.stdout), "42 value 48\n", "{}", text(&run.stderr));
    // An edit to the macro's crate that changes an expansion's type checks
    // the program again, never replaying the check of the old expansion
    // (#2156). The native `main` calls no macro, so only the marked call
    // reads the new type.
    fs::write(
        root.join("src/main.rs"),
        "mod scale;\n\nfn main() {\n    println!(\"{}\", scale::label(42));\n}\n",
    )
    .unwrap();
    let checked = rawr_import(&root, &["check"]);
    assert!(checked.status.success(), "{}", text(&checked.stderr));
    fs::write(&numerals, macro_source.replace("* 2)", "* 2).to_string()")).unwrap();
    let checked = rawr_import(&root, &["check"]);
    let stdout = text(&checked.stdout);
    assert!(!checked.status.success(), "{stdout}");
    assert!(!stdout.contains("Checked "), "{stdout}");
    fs::write(&numerals, &macro_source).unwrap();

    // A save that changes the call's input expands it again, and the
    // running program prints the new expansion's value.
    fs::write(
        root.join("src/main.rs"),
        "mod scale;\n\nfn main() {\n    loop {\n        println!(\"{}\", scale::label(42));\n        \
         std::thread::sleep(std::time::Duration::from_millis(50));\n    }\n}\n",
    )
    .unwrap();
    let mut running = crate::support::start(&root, &[]);
    running.until(|line| line == "value 48");
    scale("4");
    running.until(|line| line == "value 50");
    drop(running);

    // A `cdylib` dependency gets no `--extern` from Cargo, so nothing
    // names it and the check passes. A `dylib` one is an ordinary error
    // that says rawr doesn't build against it, never drift.
    fs::create_dir_all(root.join("foreign/src")).unwrap();
    fs::write(
        root.join("foreign/src/lib.rs"),
        "pub fn one() -> i64 {\n    1\n}\n",
    )
    .unwrap();
    let foreign = |kind: &str| {
        fs::write(
            root.join("foreign/Cargo.toml"),
            format!(
                "[package]\nname = \"foreign\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
                 publish = false\n\n[lib]\ncrate-type = [\"{kind}\"]\n"
            ),
        )
        .unwrap();
    };
    foreign("cdylib");
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        manifest.replace(
            "[dependencies]\n",
            "[dependencies]\nforeign = { path = \"foreign\" }\n",
        ),
    )
    .unwrap();
    let checked = rawr_import(&root, &["check"]);
    assert!(
        checked.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&checked.stdout),
        text(&checked.stderr)
    );
    foreign("dylib");
    let checked = rawr_import(&root, &["check"]);
    let stderr = text(&checked.stderr);
    assert!(!checked.status.success(), "{stderr}");
    assert!(
        stderr.contains("the dependency `foreign` is a `dylib` library"),
        "{stderr}"
    );
    assert!(!stderr.contains("changed during the build"), "{stderr}");
}

/// A `use` of a crate's proc macro, from its own crate or a library's
/// re-export of it, binds the name in the macro namespace, and a call by
/// the name alone is rustc's expansion, as a call by its path is (#2149).
#[test]
fn a_used_crate_macro_expands_by_its_name() {
    const PROC_MACRO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/plain-proc-macro"
    );
    let root = crate::support::fresh("plain-proc-macro-use");
    copy(Path::new(PROC_MACRO), &root);
    fs::write(
        root.join("src/scale.rs"),
        "// rawr\nuse numerals::double;\nuse wrap::double as twice;\n\n\
         pub fn label(value: i64) -> String {\n    \
         format!(\"value {}\", value + double!(3) + twice!(2))\n}\n",
    )
    .unwrap();
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "42 value 52\n");

    // A `use` of a path that holds no macro is rustc's E0432, though no
    // body calls it (#2155).
    fs::write(
        root.join("src/scale.rs"),
        "// rawr\nuse numerals::dobule;\n\n\
         pub fn label(value: i64) -> String {\n    format!(\"value {value}\")\n}\n",
    )
    .unwrap();
    let checked = rawr_import(&root, &["check"]);
    let stderr = text(&checked.stderr);
    assert!(!checked.status.success(), "{stderr}");
    assert!(stderr.contains("E0432"), "{stderr}");
    assert!(stderr.contains("numerals::dobule"), "{stderr}");
}

/// A crate macro's call where a type or a pattern goes is rustc's
/// expansion of the call in that place (#2150).
#[test]
fn a_crate_macro_expands_in_type_and_pattern_position() {
    const PROC_MACRO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/plain-proc-macro"
    );
    let root = crate::support::fresh("plain-proc-macro-places");
    copy(Path::new(PROC_MACRO), &root);
    fs::write(
        root.join("src/scale.rs"),
        "// rawr\npub fn label(value: i64) -> String {\n    \
         let twice: numerals::verbatim!(i64) = value * 2;\n    \
         let name = match twice {\n        \
         numerals::verbatim!(84 | 85) => \"eighty-four\",\n        \
         _ => \"other\",\n    };\n    \
         format!(\"value {name}\")\n}\n",
    )
    .unwrap();
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "42 value eighty-four\n");
}

/// A crate macro's call reads `line!()` and `column!()` where rustc reads
/// them (#2291): one the macro writes at the call, and one the call's
/// input holds where the input writes it, as `cargo run` prints them. An
/// edit that moves the call moves what they read, and the call's kept
/// expansion is the same.
#[test]
fn a_crate_macros_location_calls_read_where_rustc_reads_them() {
    const PROC_MACRO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/plain-proc-macro"
    );
    let root = crate::support::fresh("plain-proc-macro-locations");
    copy(Path::new(PROC_MACRO), &root);
    let scale = |above: &str| {
        fs::write(
            root.join("src/scale.rs"),
            format!(
                "// rawr\n{above}pub fn label(value: i64) -> String {{\n    \
                 let (line, column, inner_line, inner_column) = numerals::located!(\n        \
                 line!(), column!()\n    );\n    \
                 format!(\"value {{value}} {{line}} {{column}} {{inner_line}} {{inner_column}}\")\n}}\n"
            ),
        )
        .unwrap();
    };
    scale("");
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "42 value 42 3 52 4 18\n");
    scale("\n");
    let run = rawr_import(&root, &["run"]);
    assert_eq!(
        text(&run.stdout),
        "42 value 42 4 52 5 18\n",
        "{}",
        text(&run.stderr)
    );
}

/// A library's macro that calls its proc macro through `$crate`, with a
/// `$crate` macro call as its input, from a program that reaches the
/// library only through another crate's re-export, runs as `cargo run`
/// runs it (#2290): rustc names the hidden crate from its own root, in the
/// call's path and its input.
#[test]
fn a_crate_macro_called_through_a_hidden_crate_expands_from_that_crate() {
    const PROC_MACRO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/plain-proc-macro"
    );
    let root = crate::support::fresh("plain-proc-macro-relay");
    copy(Path::new(PROC_MACRO), &root);
    let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        manifest.replace("wrap = { path = \"wrap\" }", "relay = { path = \"relay\" }"),
    )
    .unwrap();
    fs::write(
        root.join("src/scale.rs"),
        "// rawr\npub fn label(value: i64) -> String {\n    \
         format!(\"value {}\", value + relay::relayed!())\n}\n",
    )
    .unwrap();
    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "42 value 49\n");
}

/// An edit that changes only a derive's expansion's bodies, as a new
/// `#[serde(rename)]` does, swaps into the running program (#1040): rustc
/// expands the item again, its expansion's source changes in place, and the
/// loop that serializes keeps counting.
#[test]
fn a_rename_in_a_derived_type_swaps_into_the_running_program() {
    const DERIVES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plain-derives");
    let root = crate::support::fresh("plain-derives-swap");
    copy(Path::new(DERIVES), &root);
    let main = root.join("src/main.rs");
    let program = |attribute: &str| {
        format!(
            "// rawr\nuse serde::{{Deserialize, Serialize}};\n\n\
             #[derive(Debug, Serialize, Deserialize)]\nstruct Task {{\n    {attribute}\n    \
             description: String,\n}}\n\n\
             fn main() {{\n    let mut count = 0;\n    loop {{\n        \
             let task = Task {{ description: \"write\".to_string() }};\n        \
             let json = serde_json::to_string(&task).unwrap();\n        \
             let back: Task = serde_json::from_str(&json).unwrap();\n        \
             count += 1;\n        println!(\"{{count}} {{json}} {{}}\", back.description);\n        \
             std::thread::sleep(std::time::Duration::from_millis(50));\n    }}\n}}\n"
        )
    };
    fs::write(&main, program("")).unwrap();
    let mut run = crate::support::start(&root, &[]);
    let before = run.until(|line| line.ends_with("{\"description\":\"write\"} write"));
    let counted = |line: &str| line.split(' ').next().unwrap().parse::<u64>().unwrap();
    let before = counted(&before);
    fs::write(&main, program("#[serde(rename = \"text\")]")).unwrap();
    let after = run.until(|line| line.ends_with("{\"text\":\"write\"} write"));
    // The loop went on: the edit swapped in, and the program never ran again.
    assert!(counted(&after) > before, "{}", run.seen.join("\n"));
    assert!(
        !run.seen
            .iter()
            .any(|line| line.starts_with("1 ") && !line.contains("description")),
        "{}",
        run.seen.join("\n")
    );
}

/// A program's impl of a crate trait's generic method, `fn visit<V:
/// Visitor>(&self, visitor: V) -> V::Out`, which the crate calls at two
/// visitors (#593): the body reads `V` as an opaque type bounded by its
/// trait and `V::Out` as its associated type, and the runner's impl keeps
/// their values in a frame of its generic function, at each call's types.
/// So do an `Option<V>` input, a bound at the impl's lifetime (`R:
/// Reader<'a>`) over a reader that isn't `'static`, an associated function
/// of a parameter's associated type (`R::Error::custom(..)`), and a
/// borrowed program value where the crate takes `&T` (#993). A crate's
/// re-exports of std's items, as serde's `__private` module has, are those
/// items: `Formatter` and its `write_str` by path, `fmt::Result`, and the
/// variants `Some` and `None` in expressions and patterns. A crate's
/// `&dyn Trait` and `&mut dyn Trait` inputs take a value of any type that
/// implements the trait, coerced as rustc coerces it: a `&&str` through the
/// crate's impl for `&str`, a crate type, and a program type through its
/// proxy, in a free function and in a trait's provided function of an
/// opaque type, as serde's `de::Error::invalid_length` takes `&dyn
/// Expected`. The program's impl writes into the `&mut fmt::Formatter` native
/// code passes it, and passes it on to a function of its own. An opaque
/// parameter's associated type whose bound names it again, as
/// `PartialEq<Self>` of iced's `type Font: Copy + PartialEq` does, is read
/// once, not without end, and a value of it passes from one call to another
/// in the frame, as `painter.fits(painter.font())` (#1022). A member of such
/// a parameter's opaque type whose
/// signature names the trait's own parameter, as tracing-subscriber's
/// `Layer<S>::and_then` gives `Layered<L, Self, S>`, isn't written into the
/// crate's facade, and the rest of the crate runs (#1032). A trait's
/// provided function that takes a crate value whose type has a lifetime the
/// call picks, as serde's `de::Error::invalid_value(Unexpected<'_>, &dyn
/// Expected)` does, is the opaque `R::Error`'s, called through the trait's
/// path where the output fixes `Self`, as serde's derives call it, and
/// through the opaque type (#1031). So is a free function of such a value.
/// A parameter's projection its bounds set to the method's `Self`, as
/// image's `copy_from<O: GenericImageView<Pixel = Self::Pixel>>` sets
/// `O::Pixel`, is an opaque type of its own, not read without end, and the
/// program's impl of such a method runs; a member
/// whose closure names the trait's own parameter, as rayon's
/// `FromParallelIterator<T>::from_par_iter` gives `I::Iter` an `any` of `T`,
/// isn't written, nor are the members of a type no function gives (#1069).
#[test]
fn a_crates_generic_method_runs_the_programs_impl_at_each_type() {
    const VISITS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plain-visits");
    let root = crate::support::fresh("plain-visits");
    copy(Path::new(VISITS), &root);

    let run = rawr_import(&root, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(
        text(&run.stdout),
        "Some(5) a pair\n14 <7> Some(10) None\n<7>\nPair(3, 4)\n1 read, expected two numbers\n\
         expected a str\nexpected 2 numbers\nexpected what I wanted\n6 3\n\
         Counts { odd: 2, even: 1 }\nodd even\n6\ntrue\n2 1\n\
         Small(2) invalid value: integer `7`, expected a number below 3\n\
         invalid value: boolean `false`, expected a number\ninteger `4`\n9 4 3\n"
    );
}

/// A crate's table, made by a program that called none of its macros,
/// grows to answer a later program's macro whose `$crate` names another
/// crate (#281, #1665).
#[test]
fn a_table_grows_for_a_later_macros_crate_root() {
    const MACROS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plain-macros");
    let root = crate::support::fresh("whole-macro-roots");
    copy(Path::new(MACROS), &root);
    let home = crate::support::runtime_home();
    let run = |source: &str, expected: &str| {
        fs::write(root.join("src/main.rs"), source).unwrap();
        let run = rawr_import_with_home(&root, &["run"], &home);
        assert!(
            run.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&run.stdout),
            text(&run.stderr)
        );
        assert_eq!(text(&run.stdout), expected);
    };
    run(
        "// rawr\nfn main() {\n    println!(\"{}\", outer::__offset());\n}\n",
        "100\n",
    );
    run(
        "// rawr\nuse outer::list;\nfn main() {\n    let made = list![1, 2, 3];\n    println!(\"{}\", made.sum());\n}\n",
        // `list!` doubles each element.
        "12\n",
    );
}

/// A macro defined in the selected crate itself, whose `$crate` is that
/// crate, replays from the table a program that called it made, with no
/// nightly process (#404). The crates sit outside the project, so they
/// aren't workspace members and their tables are kept with the project
/// (#398).
#[test]
fn a_table_answers_the_selected_crates_own_macro() {
    const MACROS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plain-macros");
    let base = crate::support::fresh("whole-own-macro");
    let crates = base.join("crates");
    let root = base.join("app");
    for name in ["outer", "inner"] {
        copy(&Path::new(MACROS).join(name), &crates.join(name));
    }
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[workspace]\n[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nouter={{path={:?}}}\n",
            crates.join("outer"),
        ),
    )
    .unwrap();
    fs::copy(
        Path::new(MACROS).join("rust-toolchain.toml"),
        root.join("rust-toolchain.toml"),
    )
    .unwrap();
    let home = crate::support::runtime_home();
    let run = |source: &str, expected: &str| {
        fs::write(root.join("src/main.rs"), source).unwrap();
        let run = rawr_import_with_home(&root, &["run"], &home);
        assert!(
            run.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&run.stdout),
            text(&run.stderr)
        );
        assert_eq!(text(&run.stdout), expected);
    };
    let traces = |since: std::time::SystemTime| {
        fn walk(path: &Path, since: std::time::SystemTime, found: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(path).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, since, found);
                } else if !path.to_string_lossy().ends_with(".lock")
                    && entry
                        .metadata()
                        .and_then(|metadata| metadata.modified())
                        .is_ok_and(|modified| modified > since)
                {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        for directory in [
            root.join("target/rawr/build"),
            kept(&root, Kept::Extraction),
        ] {
            walk(&directory, since, &mut found);
        }
        found
    };
    run(
        "// rawr\nfn main() {\n    println!(\"{} {}\", outer::__offset(), outer::offset!(5));\n}\n",
        "100 105\n",
    );
    assert!(
        kept(&root, Kept::Bindings).is_dir(),
        "outer's table is kept with the project"
    );
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let saved = std::time::SystemTime::now();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    run(
        "// rawr\nfn main() {\n    println!(\"{}\", outer::offset!(7));\n}\n",
        "107\n",
    );
    let traces = traces(saved);
    assert_eq!(traces.len(), 0, "nightly processes ran: {traces:?}");
}

/// Path crates inside the project's directory are workspace members: their
/// tables stay with the project, and a later check whose demand they hold,
/// after another demand grew them, runs no nightly build or probe (#419).
/// Their staying is no news, so the check says nothing of it (#684).
#[test]
fn a_workspace_members_tables_answer_a_later_check() {
    const MACROS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/plain-macros");
    let root = crate::support::fresh("member-tables");
    copy(Path::new(MACROS), &root);
    let home = crate::support::runtime_home();
    // rawr's summary of the check's nightly work, and the rest of its words.
    let check = |source: &str| {
        fs::write(root.join("src/main.rs"), source).unwrap();
        let checked = crate::support::rawr_import()
            .arg("check")
            .arg(&root)
            .env("RAWR_HOME", &home)
            .env("RAWR_RUNTIME_HOME", &home)
            .env("RAWR_VERBOSE", "1")
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("RUSTFLAGS")
            .output()
            .unwrap();
        let stderr = text(&checked.stderr);
        assert!(checked.status.success(), "{stderr}");
        let nightly = stderr
            .lines()
            .find_map(|line| line.strip_prefix("rawr-import: check rounds "))
            .and_then(|rest| rest.split_once(", nightly builds "))
            .map(|(_, rest)| rest.to_owned())
            .unwrap_or_else(|| panic!("{stderr}"));
        (nightly, stderr)
    };
    let (_, cold) = check(
        "// rawr\nfn main() {\n    println!(\"{} {}\", outer::__offset(), outer::offset!(5));\n}\n",
    );
    assert!(
        !cold.contains("rawr: "),
        "the check says nothing of its tables:\n{cold}"
    );
    let (grown, _) = check(
        "// rawr\nuse outer::list;\nfn main() {\n    let made = list![1, 2, 3];\n    println!(\"{}\", made.sum());\n}\n",
    );
    assert_ne!(grown, "0, probes 0", "a new demand grows the tables");
    let (held, _) = check("// rawr\nfn main() {\n    println!(\"{}\", outer::__offset());\n}\n");
    assert_eq!(held, "0, probes 0", "the tables hold the demand");
}

/// A project that depends on a crate the runner also needs under a name of
/// its own, as serde is for a `$crate` path, builds its runner: Cargo takes
/// one name per package, so the runner reaches the project's crate by both.
#[test]
fn a_project_dependency_the_runner_also_needs_coexists() {
    let root = crate::support::fresh("runner-shared-dependency");
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        "[workspace]\n[package]\nname='runner-shared-dependency'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nsemver='1'\nserde='1'\n",
    )
    .unwrap();
    fs::copy(
        Path::new(FIXTURE).join("rust-toolchain.toml"),
        root.join("rust-toolchain.toml"),
    )
    .unwrap();
    fs::write(
        root.join("src/main.rs"),
        "// rawr\nfn main() {\n    println!(\"{}\", semver::Version::new(1, 2, 3));\n}\n",
    )
    .unwrap();
    let home = crate::support::runtime_home();
    let run = rawr_import_with_home(&root, &["run"], &home);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "1.2.3\n");
    let manifest = fs::read_to_string(root.join("target/rawr/runner/Cargo.toml")).unwrap();
    assert_eq!(
        manifest.matches("\"serde\"").count() + manifest.matches("serde =").count(),
        1,
        "the runner depends on serde once:\n{manifest}"
    );
}

/// A save that names other paths of a path dependency, here one function
/// of the two the first program named, replays the crates' tables kept
/// with the project, after checking their files: no nightly build runs
/// (#398). The tables hold what was demanded, never a crate whole (#1665).
#[test]
fn a_save_the_path_dependencys_tables_hold_replays_them() {
    let base = crate::support::fresh("path-tables");
    let crates = base.join("crates");
    let root = base.join("app");
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../importer/tests/fixtures");
    for name in ["a", "b", "c"] {
        copy(
            &fixtures.join(format!("applicability-{name}")),
            &crates.join(format!("applicability-{name}")),
        );
    }
    fs::create_dir_all(root.join("src")).unwrap();
    fs::write(
        root.join("Cargo.toml"),
        format!(
            "[workspace]\n[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n[dependencies]\nfacts-a={{path={:?}}}\nfacts-c={{path={:?}}}\n",
            crates.join("applicability-a"),
            crates.join("applicability-c"),
        ),
    )
    .unwrap();
    fs::copy(
        Path::new(FIXTURE).join("rust-toolchain.toml"),
        root.join("rust-toolchain.toml"),
    )
    .unwrap();
    let home = crate::support::runtime_home();
    let run = |source: &str, expected: &str| {
        fs::write(root.join("src/main.rs"), source).unwrap();
        let run = rawr_import_with_home(&root, &["run"], &home);
        assert!(
            run.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&run.stdout),
            text(&run.stderr)
        );
        assert_eq!(text(&run.stdout), expected);
    };
    // The nightly check build and its extraction leave files where they run.
    let nightly = |since: std::time::SystemTime| {
        fn walk(path: &Path, since: std::time::SystemTime, found: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(path).into_iter().flatten().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, since, found);
                } else if !path.to_string_lossy().ends_with(".lock")
                    && entry
                        .metadata()
                        .and_then(|metadata| metadata.modified())
                        .is_ok_and(|modified| modified > since)
                {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        for directory in [
            root.join("target/rawr/build"),
            kept(&root, Kept::Extraction),
        ] {
            walk(&directory, since, &mut found);
        }
        found
    };
    let bound = "// rawr\nfn main() {\n    let _bound = facts_a::left();\n    let both = facts_a::both();\n    let _ = both;\n    println!(\"{}\", 1);\n}\n";
    run(bound, "1\n");
    run(bound, "1\n");
    assert!(
        kept(&root, Kept::Bindings).is_dir(),
        "the path crates' tables are kept with the project"
    );
    // One copy of each table (#1355): a settled table is its entry's own,
    // with none left where the driver wrote it, and staged/ keeps none.
    for entry in fs::read_dir(kept(&root, Kept::Bindings)).unwrap().flatten() {
        let key = entry.file_name();
        if key.to_string_lossy().starts_with('.') {
            continue;
        }
        assert!(entry.path().join("table.json").is_file());
        assert!(
            !kept(&root, Kept::Extraction).join(&key).exists(),
            "a settled table is copied: {key:?}"
        );
    }
    for entry in fs::read_dir(kept(&root, Kept::Staged))
        .into_iter()
        .flatten()
        .flatten()
    {
        assert!(
            !entry.path().join("table.json").exists(),
            "staged/ copies a table: {:?}",
            entry.path()
        );
    }
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let saved = std::time::SystemTime::now();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    run(
        "// rawr\nfn main() {\n    let both = facts_a::both();\n    let _ = both;\n    println!(\"{}\", 2);\n}\n",
        "2\n",
    );
    let traces = nightly(saved);
    assert_eq!(traces.len(), 0, "nightly processes ran: {traces:?}");
    assert!(
        !home
            .join("bindings")
            .read_dir()
            .into_iter()
            .flatten()
            .flatten()
            .any(|entry| {
                fs::read_to_string(entry.path().join("meta.json"))
                    .is_ok_and(|meta| meta.contains("\"crate_name\":\"facts_a\""))
            }),
        "a path crate never enters rawr's home"
    );
}

/// A cargo script that declares a dependency runs as `cargo -Zscript`
/// runs it (D608 point 6). Nothing is kept beside it: its manifest and
/// lockfile are in rawr's area, keyed by its path, and a second script
/// with the same dependency reuses the crate cargo compiled for the first.
#[test]
fn a_script_with_a_dependency_runs_from_its_frontmatter() {
    let directory = crate::support::fresh("plain-scripts");
    fs::create_dir_all(&directory).unwrap();
    let script = |name: &str, line: &str| {
        let path = directory.join(name);
        fs::write(
            &path,
            format!(
                "#!/usr/bin/env -S cargo +nightly -Zscript\n---cargo\n[dependencies]\n\
                 semver = \"1\"\n---\n// rawr\nuse semver::Version;\n\nfn main() {{\n    \
                 let version = Version::parse(\"1.2.3\").unwrap();\n    {line}\n}}\n"
            ),
        )
        .unwrap();
        path
    };
    let first = script("parse.rs", "println!(\"parsed: {version}\");");
    let second = script("major.rs", "println!(\"major: {}\", version.major);");

    let run = rawr_import(&first, &["run"]);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "parsed: 1.2.3\n");
    let run = rawr_import(&second, &["run"]);
    assert!(run.status.success(), "{}", text(&run.stderr));
    assert_eq!(text(&run.stdout), "major: 1\n");

    let mut beside = fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect::<Vec<_>>();
    beside.sort();
    assert_eq!(beside, ["major.rs", "parse.rs"]);
    let area = crate::support::runtime_home().join("scripts");
    for stem in ["parse", "major"] {
        let own = fs::read_dir(&area)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .find(|path| {
                path.file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(&format!("{stem}-"))
            })
            .unwrap_or_else(|| panic!("no directory for {stem}.rs in {}", area.display()));
        let lock = fs::read_to_string(own.join("Cargo.lock")).unwrap();
        assert!(lock.contains("name = \"semver\""), "{lock}");
    }
    let semver = fs::read_dir(area.join("build/debug/deps"))
        .unwrap()
        .filter(|entry| {
            let name = entry.as_ref().unwrap().file_name();
            let name = name.to_string_lossy();
            name.starts_with("libsemver-") && name.ends_with(".rlib")
        })
        .count();
    assert_eq!(semver, 1);
}

/// A project that shares a dependency with rawr's runtime at fewer
/// features: ahash, which rawr takes with `compile-time-rng` and so with
/// `const-random`. The runner's lockfile is what cargo resolves once rawr
/// is gone, so the runner's `--locked` build runs, and a second run keeps
/// that lockfile.
#[test]
fn a_dependency_rawr_takes_with_more_features_keeps_the_locked_runner_build() {
    const SHARED: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/plain-shared-feature"
    );
    let root = crate::support::fresh("plain-shared-feature");
    copy(Path::new(SHARED), &root);

    for _ in 0..2 {
        let run = rawr_import(&root, &["run"]);
        assert!(
            run.status.success(),
            "stdout:\n{}\nstderr:\n{}",
            text(&run.stdout),
            text(&run.stderr)
        );
        assert_eq!(text(&run.stdout), "seeded\n");
    }
    let lock = fs::read_to_string(root.join("target/rawr/runner/Cargo.lock")).unwrap();
    assert!(lock.contains("name = \"ahash\""), "{lock}");
    assert!(!lock.contains("const-random"), "{lock}");
    let main = fs::read_to_string(root.join("target/rawr/runner/src/main.rs")).unwrap();
    assert!(
        main.contains("extern crate rawr as __rawr_internal;"),
        "{main}"
    );
}

/// Write `files` under a fresh `root`, with the fixture's toolchain.
fn project(root: &Path, files: &[(&str, &str)]) {
    let _ = fs::remove_dir_all(root);
    for (path, source) in files {
        let destination = root.join(path);
        fs::create_dir_all(destination.parent().unwrap()).unwrap();
        fs::write(destination, source).unwrap();
    }
    fs::copy(
        Path::new(FIXTURE).join("rust-toolchain.toml"),
        root.join("rust-toolchain.toml"),
    )
    .unwrap();
}

/// A prerelease no registry publishes, which only the patch provides: an
/// unpatched resolution fails as Cargo's does.
const PATCHED_GAUGE: [(&str, &str); 2] = [
    (
        "gauge/Cargo.toml",
        "[package]\nname='rawr-patched-gauge'\nversion='0.9.0-dev'\nedition='2024'\n",
    ),
    ("gauge/src/lib.rs", "pub fn sides() -> i64 { 6 }\n"),
];

const PATCHED_MAIN: &str =
    "// rawr\nfn main() {\n    println!(\"sides: {}\", rawr_patched_gauge::sides());\n}\n";

/// Run and check `program`, and compare its check with `cargo check`'s.
fn assert_runs_and_checks(program: &Path, home: &Path) {
    let run = rawr_import_with_home(program, &["run"], home);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    assert_eq!(text(&run.stdout), "sides: 6\n");
    let checked = rawr_import_with_home(program, &["check"], home);
    assert!(checked.status.success(), "{}", text(&checked.stderr));
    assert_eq!(
        text(&checked.stdout),
        format!(
            "Checked {}\ncargo check passed\n",
            program.join("src/main.rs").display()
        )
    );
}

/// A registry dependency that the package's own `[patch.crates-io]`
/// replaces with a path crate resolves to the patch, as under Cargo (#668).
#[test]
fn a_registry_dependency_patched_to_a_path_resolves_to_the_patch() {
    let root = crate::support::fresh("patched-dependency");
    let mut files = PATCHED_GAUGE.to_vec();
    files.extend([
        (
            "Cargo.toml",
            "[workspace]\n[package]\nname='patched-dependency'\nversion='0.1.0'\nedition='2024'\n\
             [dependencies]\nrawr-patched-gauge='0.9.0-dev'\n\
             [patch.crates-io]\nrawr-patched-gauge={path='gauge'}\n",
        ),
        ("src/main.rs", PATCHED_MAIN),
    ]);
    project(&root, &files);
    let home = crate::support::runtime_home();
    assert_runs_and_checks(&root, &home);
}

/// `Sides::from(sides)` of a crate type is core's reflexive `impl<T>
/// From<T> for T`, beside the crate's own `From` impls, as `column!`'s
/// `Element::from(element)` is. `Sides::from(6)` beside it is the crate's
/// `From<i64>`.
#[test]
fn a_crate_types_from_of_itself_gives_the_value_back() {
    let root = crate::support::fresh("reflexive-from");
    project(
        &root,
        &[
            (
                "Cargo.toml",
                "[workspace]\n[package]\nname='reflexive-from'\nversion='0.1.0'\nedition='2024'\n\
                 [dependencies]\nsides={path='sides'}\n",
            ),
            (
                "sides/Cargo.toml",
                "[package]\nname='sides'\nversion='0.1.0'\nedition='2024'\n",
            ),
            (
                "sides/src/lib.rs",
                "pub struct Sides(i64);\n\
                 impl Sides { pub fn count(&self) -> i64 { self.0 } }\n\
                 impl From<i64> for Sides { fn from(count: i64) -> Self { Sides(count) } }\n\
                 impl From<&str> for Sides { fn from(name: &str) -> Self { Sides(name.len() as i64) } }\n",
            ),
            (
                "src/main.rs",
                "// rawr\nuse sides::Sides;\nfn main() {\n    let sides = Sides::from(6);\n    \
                 let same = Sides::from(sides);\n    println!(\"sides: {}\", same.count());\n}\n",
            ),
        ],
    );
    let home = crate::support::runtime_home();
    assert_runs_and_checks(&root, &home);
}

/// A literal of a crate's struct, `events::Color { r, g, b }`, builds the
/// crate's value in a plain runner: with shorthand and named fields, nested
/// in another crate struct's literal, passed to a crate function and read
/// back field by field (#325).
#[test]
fn a_literal_of_a_crates_struct_builds_its_value() {
    let root = crate::support::fresh("crate-struct-literal");
    project(
        &root,
        &[
            (
                "Cargo.toml",
                "[workspace]\n[package]\nname='crate-struct-literal'\nversion='0.1.0'\nedition='2024'\n\
                 [dependencies]\nevents={path='events'}\n",
            ),
            (
                "events/Cargo.toml",
                "[package]\nname='events'\nversion='0.1.0'\nedition='2024'\n",
            ),
            (
                "events/src/lib.rs",
                "#[derive(Debug, Clone, Copy, PartialEq)]\n\
                 pub struct Color { pub r: u8, pub g: u8, pub b: u8 }\n\
                 #[derive(Debug)]\n\
                 pub struct Swatch { pub name: String, pub color: Color }\n\
                 pub fn sum(color: Color) -> u32 { color.r as u32 + color.g as u32 + color.b as u32 }\n",
            ),
            (
                "src/main.rs",
                "// rawr\nfn main() {\n    let (r, g, b) = (1, 2, 3);\n    \
                 let color = events::Color { r, g, b };\n    \
                 let named = events::Color { r: 10, g: color.g * 10, b: 30 };\n    \
                 let swatch = events::Swatch { name: \"sea\".to_string(), color: named };\n    \
                 println!(\"{} {} {} sum {}\", color.r, color.g, color.b, events::sum(color));\n    \
                 println!(\"{swatch:?} {}\", swatch.color == named);\n}\n",
            ),
        ],
    );
    let home = crate::support::runtime_home();
    assert_eq!(
        run_ok(&root, &home),
        "1 2 3 sum 6\nSwatch { name: \"sea\", color: Color { r: 10, g: 20, b: 30 } } true\n"
    );
    let checked = rawr_import_with_home(&root, &["check"], &home);
    assert!(checked.status.success(), "{}", text(&checked.stderr));
}

/// A workspace member resolves with the workspace root's `[patch]`, as
/// Cargo resolves every member (#664).
#[test]
fn a_workspace_member_resolves_with_the_roots_patch() {
    let root = crate::support::fresh("patched-workspace");
    let mut files = PATCHED_GAUGE.to_vec();
    files.extend([
        (
            "Cargo.toml",
            "[workspace]\nmembers=['app']\nresolver='3'\n\
             [patch.crates-io]\nrawr-patched-gauge={path='gauge'}\n",
        ),
        (
            "app/Cargo.toml",
            "[package]\nname='app'\nversion='0.1.0'\nedition='2024'\n\
             [dependencies]\nrawr-patched-gauge='0.9.0-dev'\n",
        ),
        ("app/src/main.rs", PATCHED_MAIN),
    ]);
    project(&root, &files);
    let home = crate::support::runtime_home();
    assert_runs_and_checks(&root.join("app"), &home);
}

/// Two members of one workspace build their runners in the workspace's one
/// build directory, and each runner is its own Cargo unit there. When they
/// shared one, a member took the other's build script, which names the
/// shared runtime the other last linked; once that entry was gone, its
/// runner failed with E0463 (#1421).
#[test]
fn each_workspace_members_runner_builds_its_own_units() {
    let root = crate::support::fresh("member-runners");
    let mut members = Vec::new();
    for name in ["left", "right"] {
        members.push((
            format!("{name}/Cargo.toml"),
            format!(
                "[package]\nname='{name}'\nversion='0.1.0'\nedition='2024'\n\
                 [dependencies]\nrawr-patched-gauge={{path='../gauge'}}\n"
            ),
        ));
        members.push((
            format!("{name}/src/main.rs"),
            format!(
                "// rawr\nfn main() {{\n    println!(\"{name}: {{}}\", rawr_patched_gauge::sides());\n}}\n"
            ),
        ));
    }
    let mut files = PATCHED_GAUGE.to_vec();
    files.push((
        "Cargo.toml",
        "[workspace]\nmembers=['left','right','gauge']\nresolver='3'\n",
    ));
    files.extend(
        members
            .iter()
            .map(|(path, text)| (path.as_str(), text.as_str())),
    );
    project(&root, &files);
    let home = crate::support::runtime_home();

    for name in ["left", "right"] {
        assert_eq!(run_ok(&root.join(name), &home), format!("{name}: 6\n"));
    }

    // Each runner is a unit of its own, so each runner binary's dep-info
    // names its own runner's carrier, which it embeds, and no other's.
    let units = fs::read_dir(root.join("target/debug/deps"))
        .unwrap()
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            let name = path.file_name()?.to_str()?;
            (name.starts_with("rawr_generated_runner-") && name.ends_with(".d"))
                .then(|| fs::read_to_string(&path).ok())
                .flatten()
        })
        .collect::<Vec<_>>();
    let carrier = |name: &str| format!("members/{name}/runner/rawr-generated-manifest.carrier");
    for (name, other) in [("left", "right"), ("right", "left")] {
        let (own, other) = (carrier(name), carrier(other));
        assert!(
            units
                .iter()
                .any(|unit| unit.contains(&own) && !unit.contains(&other)),
            "no runner unit names {own} alone: {units:#?}"
        );
    }
}

/// A project as `FIXTURE`, with `main` and, when `events` is given, a path
/// crate `events 0.1.0` at `events/` that returns it.
fn nightly_project(root: &Path, main: &str, events: Option<&str>) {
    let _ = fs::remove_dir_all(root);
    copy(Path::new(FIXTURE), root);
    fs::write(root.join("src/main.rs"), main).unwrap();
    if let Some(word) = events {
        fs::create_dir_all(root.join("events/src")).unwrap();
        fs::write(
            root.join("events/Cargo.toml"),
            "[package]\nname = \"events\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(
            root.join("events/src/lib.rs"),
            format!("pub fn word() -> &'static str {{\n    \"{word}\"\n}}\n"),
        )
        .unwrap();
        let manifest = fs::read_to_string(root.join("Cargo.toml")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            manifest.replace(
                "semver = \"1\"\n",
                "semver = \"1\"\nevents = { path = \"events\" }\n",
            ),
        )
        .unwrap();
    }
}

fn run_ok(root: &Path, home: &Path) -> String {
    let run = rawr_import_with_home(root, &["run"], home);
    assert!(
        run.status.success(),
        "stdout:\n{}\nstderr:\n{}",
        text(&run.stdout),
        text(&run.stderr)
    );
    text(&run.stdout)
}

/// Two projects with a path crate `events 0.1.0` at the same relative path,
/// with different contents, share the pinned nightly's check build. Cargo
/// keys each `events` by its absolute path, so each project prints its
/// own, the first again after the second (D699.2 a and c, D700).
#[test]
fn a_same_named_path_crate_of_another_project_never_stands_in_for_this_ones() {
    let base = crate::support::fresh("nightly-path-crates");
    let home = base.join("home");
    let main = "// rawr\nuse semver::Version;\n\nfn main() {\n    println!(\"{} {}\", events::word(), Version::new(1, 2, 3));\n}\n";
    let [first, second] = ["first", "second"].map(|name| base.join(name));
    nightly_project(&first, main, Some("alpha"));
    nightly_project(&second, main, Some("beta"));

    assert_eq!(run_ok(&first, &home), "alpha 1.2.3\n");
    assert!(nightly_built(&first));

    assert_eq!(run_ok(&second, &home), "beta 1.2.3\n");
    assert!(
        nightly_built(&second),
        "the second project extracts its own `events`"
    );

    // The first project's `events` is still its own.
    fs::remove_dir_all(home_format(&home, "bindings")).unwrap();
    fs::remove_dir_all(first.join("target/rawr")).unwrap();
    assert_eq!(run_ok(&first, &home), "alpha 1.2.3\n");
    assert!(nightly_built(&first));
}

/// Two projects with the same closure and no path crate share the nightly's
/// check build. A binding miss in the second runs the nightly and prints
/// what the first printed; a feature change runs too, and the first still
/// runs beside it (D699.2 b, D700).
#[test]
fn identical_closures_share_a_home_and_read_no_stale_results() {
    let base = crate::support::fresh("nightly-identical");
    let home = base.join("home");
    let main = "// rawr\nuse semver::Version;\n\nfn main() {\n    let version = Version::parse(\"1.2.3\").unwrap();\n    println!(\"{version} {}\", version.major);\n}\n";
    let [first, second] = ["first", "second"].map(|name| base.join(name));
    nightly_project(&first, main, None);
    nightly_project(&second, main, None);

    assert_eq!(run_ok(&first, &home), "1.2.3 1\n");
    assert!(nightly_built(&first));

    // A miss in the second project, as after a change to the bindings'
    // format: the nightly runs.
    fs::remove_dir_all(home_format(&home, "bindings")).unwrap();
    assert_eq!(run_ok(&second, &home), "1.2.3 1\n");
    assert!(
        nightly_built(&second),
        "the second project's miss ran the nightly"
    );

    // Another feature set, beside the first project's.
    let manifest = fs::read_to_string(second.join("Cargo.toml")).unwrap();
    fs::write(
        second.join("Cargo.toml"),
        manifest.replace(
            "semver = \"1\"\n",
            "semver = { version = \"1\", default-features = false }\n",
        ),
    )
    .unwrap();
    assert_eq!(run_ok(&second, &home), "1.2.3 1\n");
    assert_eq!(run_ok(&first, &home), "1.2.3 1\n");
}

/// The runner of a program that calls two crates has a crate of adapters
/// for each, beside the base they share and the runner's own (#1670). The
/// program runs, and runs again with one more call into one crate, and
/// Cargo builds the runner after an edit to that crate's adapters.
#[test]
fn a_runner_has_adapters_per_crate_and_runs_a_new_call_into_one() {
    let root = crate::support::fresh("runner-members");
    let home = crate::support::runtime_home();
    let main = |sum: &str| format!("// rawr\nfn main() {{\n    println!(\"{{}}\", {sum});\n}}\n");
    project(
        &root,
        &[
            (
                "Cargo.toml",
                "[package]\nname = \"members\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n\
                 [dependencies]\nalpha = { path = \"alpha\" }\nbeta = { path = \"beta\" }\n\n[workspace]\n",
            ),
            (
                "alpha/Cargo.toml",
                "[package]\nname = \"alpha\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            ),
            ("alpha/src/lib.rs", "pub fn one() -> i64 {\n    1\n}\n"),
            (
                "beta/Cargo.toml",
                "[package]\nname = \"beta\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
            ),
            (
                "beta/src/lib.rs",
                "pub fn two() -> i64 {\n    2\n}\n\npub fn three() -> i64 {\n    3\n}\n",
            ),
            ("src/main.rs", &main("alpha::one() + beta::two()")),
        ],
    );
    assert_eq!(run_ok(&root, &home), "3\n");
    let runner = root.join("target/rawr/runner");
    for member in ["base", "adapters-alpha", "adapters-beta"] {
        assert!(
            runner
                .join("rawr-crates")
                .join(member)
                .join("Cargo.toml")
                .is_file(),
            "the runner has its {member} crate"
        );
    }

    // One more call into beta.
    fs::write(
        root.join("src/main.rs"),
        main("alpha::one() + beta::two() + beta::three()"),
    )
    .unwrap();
    assert_eq!(run_ok(&root, &home), "6\n");

    // Cargo builds the runner as rawr does, after an edit to one of beta's
    // adapter modules.
    let modules = runner.join("rawr-crates/adapters-beta/src");
    let module = fs::read_dir(&modules)
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("rawr_adapters_beta_"))
        })
        .expect("beta's crate has an adapter module");
    let mut source = fs::read_to_string(&module).unwrap();
    source.push_str("\n// An edit to beta's adapters.\n");
    fs::write(&module, source).unwrap();
    let cargo = Command::new("cargo")
        .current_dir(&root)
        .arg("--config")
        .arg(format!(
            "build.build-dir=\"{}\"",
            root.join("target").display()
        ))
        .args(["build", "--locked", "--manifest-path"])
        .arg(runner.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(runner.join("target"))
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("RAWR_VERBOSE")
        .output()
        .unwrap();
    let stderr = text(&cargo.stderr);
    assert!(cargo.status.success(), "{stderr}");
}

/// Where the project at `root` keeps `kept` for this rawr's protocol.
fn kept(root: &Path, kept: Kept) -> PathBuf {
    rawr_import::bindings::format::project(&root.join("target/rawr"), kept)
}
