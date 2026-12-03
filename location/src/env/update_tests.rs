//! Cargo resolving a project against an installed set, offline, from the
//! packages Rawr's own lock holds, which every checkout has downloaded.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{Env, Installed, Settled};

const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";

/// The version Rawr's own lock holds of `name`.
fn rawrs(name: &str) -> String {
    Installed::parse(include_str!("../../../Cargo.lock"))
        .packages()
        .find(|package| package.name() == name)
        .map(|package| package.version().to_owned())
        .expect("Rawr's lock holds the crates these tests resolve")
}

fn set(packages: &[(&str, &str, &str)]) -> String {
    let mut text = String::from("version = 4\n");
    for (name, version, source) in packages {
        text.push_str(&format!(
            "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"{source}\"\n"
        ));
    }
    text
}

struct Fixture {
    root: PathBuf,
    env: Env,
}

impl Fixture {
    fn new(name: &str, installed: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("rawr-env-update-{name}-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        let home = root.join("home");
        let env = Env::global(&home);
        let directory = env.directory().unwrap();
        fs::create_dir_all(directory).unwrap();
        fs::write(directory.join("installed.lock"), installed).unwrap();
        fs::create_dir_all(root.join("app/src")).unwrap();
        fs::write(root.join("app/src/lib.rs"), "").unwrap();
        Self { root, env }
    }

    fn manifest(&self, dependencies: &str) -> PathBuf {
        let manifest = self.root.join("app/Cargo.toml");
        fs::write(
            &manifest,
            format!("[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[dependencies]\n{dependencies}"),
        )
        .unwrap();
        manifest
    }

    fn lock(&self) -> PathBuf {
        self.root.join("app/Cargo.lock")
    }

    fn update(&self, manifest: &Path) -> Settled {
        self.env.update(manifest, offline).unwrap()
    }

    fn locked(&self) -> Installed {
        Installed::parse(&fs::read_to_string(self.lock()).unwrap())
    }
}

fn offline() -> Command {
    let mut command = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()));
    command.env("CARGO_NET_OFFLINE", "true");
    command
}

#[test]
fn a_lockless_project_resolves_to_the_installed_versions() {
    let (itoa, memchr) = (rawrs("itoa"), rawrs("memchr"));
    let fixture = Fixture::new(
        "lockless",
        &set(&[("itoa", &itoa, REGISTRY), ("memchr", &memchr, REGISTRY)]),
    );
    let manifest = fixture.manifest("itoa = \"1\"\nmemchr = \"2\"\n");
    assert_eq!(fixture.update(&manifest), Settled::Seeded);
    let locked = fixture.locked();
    let installed = fixture.env.installed().unwrap();
    let same = installed
        .packages()
        .filter(|package| {
            locked
                .package(package.name(), package.version())
                .is_some_and(|locked| locked.version() == package.version())
        })
        .count();
    assert_eq!(same, 2);
    // The seeded project's first start grows nothing new, and its marker
    // is spent.
    assert_eq!(fixture.env.grow(&fixture.lock(), |_| {}).unwrap(), 0);
}

#[test]
fn a_stale_lock_keeps_its_versions_and_gains_only_the_new_closure() {
    let memchr = rawrs("memchr");
    let fixture = Fixture::new("stale", &set(&[("memchr", &memchr, REGISTRY)]));
    let manifest = fixture.manifest("itoa = \"1\"\n");
    assert_eq!(fixture.update(&manifest), Settled::Seeded);
    let before = Installed::parse(&fs::read_to_string(fixture.lock()).unwrap());
    let manifest = fixture.manifest("itoa = \"1\"\nmemchr = \"2\"\n");
    assert_eq!(fixture.update(&manifest), Settled::Merged);
    let after = fixture.locked();
    let added = after
        .packages()
        .filter(|package| before.package(package.name(), package.version()).is_none())
        .count();
    assert_eq!(added, 1);
    assert_eq!(after.package("memchr", "2.0.0").unwrap().version(), memchr);
}

#[test]
fn a_lock_that_lacks_nothing_stays_byte_for_byte() {
    let itoa = rawrs("itoa");
    let fixture = Fixture::new("current", &set(&[("itoa", &itoa, REGISTRY)]));
    let manifest = fixture.manifest("itoa = \"1\"\n");
    fixture.update(&manifest);
    let before = fs::read(fixture.lock()).unwrap();
    assert_eq!(fixture.update(&manifest), Settled::Plain);
    assert_eq!(fs::read(fixture.lock()).unwrap(), before);
}

#[test]
fn a_failed_merge_restores_the_lock_byte_for_byte_and_a_failed_seed_leaves_none() {
    let broken = set(&[("memchr", "2.0.0", "nowhere+x")]);
    let fixture = Fixture::new("failed", &broken);
    let manifest = fixture.manifest("itoa = \"1\"\n");
    // The seed Cargo can't read gives way to a plain update.
    assert_eq!(fixture.update(&manifest), Settled::Plain);
    assert!(fixture.locked().package("itoa", "1.0.0").is_some());
    let before = fs::read(fixture.lock()).unwrap();
    assert_eq!(fixture.update(&manifest), Settled::Plain);
    assert_eq!(fs::read(fixture.lock()).unwrap(), before);
}

/// A `.renv` resolves from its own set, never the global one, and a start
/// grows its set alone: the global set keeps its bytes (D1153.4).
#[test]
fn a_renv_resolves_from_its_own_set_and_grows_it_alone() {
    let itoa = rawrs("itoa");
    let fixture = Fixture::new("renv", &set(&[("itoa", &itoa, REGISTRY)]));
    let global = fs::read(fixture.env.directory().unwrap().join("installed.lock")).unwrap();
    let manifest = fixture.manifest("itoa = \"1\"\n");
    let app = fixture.root.join("app");
    let env = Env::create_local(&app).unwrap();
    assert_eq!(env.directory(), Some(app.join(".renv").as_path()));
    assert_eq!(env.update(&manifest, offline).unwrap(), Settled::Plain);
    assert_eq!(env.grow(&fixture.lock(), |_| {}).unwrap(), 1);
    assert_eq!(env.installed().unwrap().len(), 1);
    fs::remove_file(fixture.lock()).unwrap();
    assert_eq!(env.update(&manifest, offline).unwrap(), Settled::Seeded);
    let local = env.installed().unwrap();
    let local = local.package("itoa", "1.0.0").unwrap().version().to_owned();
    assert_eq!(
        fixture.locked().package("itoa", "1.0.0").unwrap().version(),
        local
    );
    let after = fs::read(fixture.env.directory().unwrap().join("installed.lock")).unwrap();
    assert_eq!(after, global);
}

/// A local env that a variable places has no set: it is never seeded, and
/// grows nothing.
#[test]
fn a_placed_local_env_is_never_seeded() {
    let fixture = Fixture::new("placed", &set(&[("itoa", "1.0.0", REGISTRY)]));
    let manifest = fixture.manifest("itoa = \"1\"\n");
    let env = Env::new(
        &fixture.root.join("app"),
        |key| (key == "CARGO_TARGET_DIR").then_some("elsewhere"),
        None,
        &fixture.root.join("home"),
    );
    assert_eq!(env.directory(), None);
    assert_eq!(env.update(&manifest, offline).unwrap(), Settled::Plain);
    assert_eq!(env.grow(&fixture.lock(), |_| {}).unwrap(), 0);
}
