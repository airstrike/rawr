use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::Path;

use toml_edit::DocumentMut;

use super::{Env, Error, RustVersion};

/// An env's installed set: one locked registry or git package for each
/// name and compatible range (D1153.2). Path packages are the project's
/// own, and are never in it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Installed {
    packages: BTreeMap<Pair, Package>,
}

/// A package's name and its compatible range, as Cargo's `^` requirement
/// draws it: the major version, or the minor for `0.y`, or the patch for
/// `0.0.z`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Pair {
    name: Box<str>,
    range: Box<str>,
}

/// One locked package of an installed set.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Package {
    name: Box<str>,
    version: Box<str>,
    source: Box<str>,
    checksum: Option<Box<str>>,
    rust_version: Option<RustVersion>,
}

/// How the lock a project started from came about, which decides what it
/// may change in the set.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Growth {
    /// Rawr seeded it from the set: a package Cargo had to pick outside the
    /// set adds its entry or replaces the one for its name and range.
    Lockless,
    /// The project's own: it adds entries only for the names and ranges the
    /// set lacks, and never replaces one.
    Locked,
}

/// The installed set's file in an env's directory.
pub(super) const FILE: &str = "installed.lock";
/// The file whose lock guards a change to [`FILE`].
const GUARD: &str = ".lock";
/// The directory in an env that names the locks Rawr seeded, by the
/// directory that holds each.
const SEEDED: &str = "seeded";

impl Package {
    /// The package's name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The package's exact version.
    #[must_use]
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Set the `rust-version` the package declares.
    pub fn set_rust_version(&mut self, rust_version: Option<RustVersion>) {
        self.rust_version = rust_version;
    }

    fn pair(&self) -> Pair {
        Pair {
            name: self.name.clone(),
            range: range(&self.version).into(),
        }
    }

    fn same_lock(&self, other: &Self) -> bool {
        self.version == other.version && self.source == other.source
    }

    /// The package as a Cargo lock's `[[package]]` table, with its
    /// `rust-version` when `kept`.
    fn render(&self, out: &mut String, rust_version: RustVersionLine) {
        let _ = write!(
            out,
            "\n[[package]]\nname = {}\nversion = {}\nsource = {}\n",
            quoted(&self.name),
            quoted(&self.version),
            quoted(&self.source)
        );
        if let Some(checksum) = &self.checksum {
            let _ = writeln!(out, "checksum = {}", quoted(checksum));
        }
        if let (RustVersionLine::Kept, Some(rust_version)) = (rust_version, self.rust_version) {
            let _ = writeln!(out, "rust-version = \"{rust_version}\"");
        }
    }
}

/// Whether a rendered package keeps its `rust-version`, which only the
/// set's own file holds.
#[derive(Clone, Copy)]
enum RustVersionLine {
    Kept,
    Dropped,
}

impl Installed {
    /// The registry and git packages `text` locks: an installed set's file
    /// or a Cargo lock. Text that doesn't parse locks none.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut installed = Self::default();
        let Ok(document) = text.parse::<DocumentMut>() else {
            return installed;
        };
        let Some(tables) = document
            .get("package")
            .and_then(|packages| packages.as_array_of_tables())
        else {
            return installed;
        };
        for table in tables {
            let field = |key: &str| table.get(key).and_then(|value| value.as_str());
            let (Some(name), Some(version), Some(source)) =
                (field("name"), field("version"), field("source"))
            else {
                continue;
            };
            let package = Package {
                name: name.into(),
                version: version.into(),
                source: source.into(),
                checksum: field("checksum").map(Into::into),
                rust_version: field("rust-version").and_then(|version| version.parse().ok()),
            };
            installed.packages.insert(package.pair(), package);
        }
        installed
    }

    /// How many packages the set holds.
    #[must_use]
    pub fn len(&self) -> usize {
        self.packages.len()
    }

    /// Whether the set holds no package.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.packages.is_empty()
    }

    /// The set's packages, by name and range.
    pub fn packages(&self) -> impl Iterator<Item = &Package> {
        self.packages.values()
    }

    /// The package the set holds for `name` at `version`'s compatible range.
    #[must_use]
    pub fn package(&self, name: &str, version: &str) -> Option<&Package> {
        self.packages.get(&Pair {
            name: name.into(),
            range: range(version).into(),
        })
    }

    /// Whether the set holds the package whose Cargo package id is `id`:
    /// `<source>#<name>@<version>`, `<source>#<version>` for a package
    /// named as its source's last segment, or Cargo's older
    /// `<name> <version> (<source>)`. A git package's id names its source
    /// without the commit its lock pins.
    #[must_use]
    pub fn holds(&self, id: &str) -> bool {
        let Some((source, name, version)) = id_parts(id) else {
            return false;
        };
        self.package(name, version).is_some_and(|package| {
            *package.version == *version && package.source.starts_with(source)
        })
    }

    /// The set as a Cargo lock that seeds a project with none, without the
    /// packages whose `rust-version` `toolchain` doesn't meet: Cargo would
    /// prefer them over the versions it can build.
    #[must_use]
    pub fn seed(&self, toolchain: Option<RustVersion>) -> String {
        let mut seed = String::from("version = 4\n");
        for package in self.buildable(toolchain) {
            package.render(&mut seed, RustVersionLine::Dropped);
        }
        seed
    }

    /// The lock `lock` with the set's packages for each name and range it
    /// lacks appended, so Cargo picks them for what the manifest added
    /// (D1153.2). `None` when it lacks none. The lock's own text is kept as
    /// it is, ahead of them.
    #[must_use]
    pub fn merged(&self, lock: &str, toolchain: Option<RustVersion>) -> Option<String> {
        let locked: BTreeSet<Pair> = lock_pairs(lock);
        let mut merged = lock.to_owned();
        if !merged.ends_with('\n') {
            merged.push('\n');
        }
        let before = merged.len();
        for package in self.buildable(toolchain) {
            if !locked.contains(&package.pair()) {
                package.render(&mut merged, RustVersionLine::Dropped);
            }
        }
        (merged.len() != before).then_some(merged)
    }

    /// Keep only the packages whose `rust-version` `toolchain` meets.
    pub fn retain_buildable(&mut self, toolchain: Option<RustVersion>) {
        self.packages
            .retain(|_, package| buildable(package, toolchain));
    }

    fn buildable(&self, toolchain: Option<RustVersion>) -> impl Iterator<Item = &Package> {
        self.packages
            .values()
            .filter(move |package| buildable(package, toolchain))
    }

    /// What the lock `lock` changes in the set under `growth`: the packages
    /// for names and ranges the set lacks, and under [`Growth::Lockless`]
    /// those that replace the set's.
    #[must_use]
    pub fn changes(&self, lock: &Self, growth: Growth) -> Vec<Package> {
        lock.packages
            .iter()
            .filter(|(pair, package)| match self.packages.get(pair) {
                None => true,
                Some(installed) => growth == Growth::Lockless && !installed.same_lock(package),
            })
            .map(|(_, package)| package.clone())
            .collect()
    }

    /// Apply `changes` under `growth`. How many packages changed.
    fn apply(&mut self, changes: &[Package], growth: Growth) -> usize {
        let mut changed = 0;
        for package in changes {
            let pair = package.pair();
            let replace = match self.packages.get(&pair) {
                None => true,
                Some(installed) => growth == Growth::Lockless && !installed.same_lock(package),
            };
            if replace {
                self.packages.insert(pair, package.clone());
                changed += 1;
            }
        }
        changed
    }

    pub(super) fn render(&self) -> String {
        let mut text = String::from(
            "# The packages Rawr's env installed: one for each name and compatible\n\
             # range, which seed a project's lock (D1153). Rawr writes this file.\n\
             version = 4\n",
        );
        for package in self.packages.values() {
            package.render(&mut text, RustVersionLine::Kept);
        }
        text
    }
}

/// The source, name and version a Cargo package id names.
fn id_parts(id: &str) -> Option<(&str, &str, &str)> {
    if let Some((source, rest)) = id.rsplit_once('#') {
        let (name, version) = rest.split_once('@').or_else(|| {
            let path = source.split(['?', '#']).next()?;
            let name = path.trim_end_matches('/').rsplit('/').next()?;
            Some((name, rest))
        })?;
        return Some((source, name, version));
    }
    let (name, rest) = id.split_once(' ')?;
    let (version, source) = rest.split_once(' ')?;
    let source = source.strip_prefix('(')?.strip_suffix(')')?;
    Some((source, name, version))
}

impl Env {
    /// The env's installed set: the global env's, or a `.renv`'s own. A
    /// local env that Cargo's settings place has an empty one, and so does
    /// an env no project has grown.
    pub fn installed(&self) -> Result<Installed, Error> {
        let Some(directory) = self.directory() else {
            return Ok(Installed::default());
        };
        read(&directory.join(FILE))
    }

    /// Grow the installed set from the lock at `lock`, after the project it
    /// locks started (D1153.2, D1153.10): under [`Growth::Lockless`] when
    /// Rawr seeded it and Cargo hasn't changed it since, and under
    /// [`Growth::Locked`] otherwise. `rust_versions` gives the
    /// `rust-version` of each package that changes, and runs only when one
    /// does. How many packages changed. A `.renv` grows its own set, and
    /// a local env that Cargo's settings place grows nothing.
    pub fn grow(
        &self,
        lock: &Path,
        rust_versions: impl FnOnce(&mut [Package]),
    ) -> Result<usize, Error> {
        let Some(directory) = self.directory() else {
            return Ok(0);
        };
        let text = fs::read_to_string(lock).map_err(|error| Error::io("read", lock, error))?;
        let marker = directory.join(SEEDED).join(seeded_name(lock));
        let growth = match fs::read_to_string(&marker) {
            Ok(digest) if digest == lock_digest(&text) => Growth::Lockless,
            _ => Growth::Locked,
        };
        let locked = Installed::parse(&text);
        let mut changes = self.installed()?.changes(&locked, growth);
        let mut changed = 0;
        if !changes.is_empty() {
            rust_versions(&mut changes);
            // Another start may have grown the set since it was read: the
            // changes apply again to the set as it is under the guard.
            fs::create_dir_all(directory).map_err(|error| Error::io("create", directory, error))?;
            let guard_path = directory.join(GUARD);
            let guard = fs::File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&guard_path)
                .map_err(|error| Error::io("open", &guard_path, error))?;
            guard
                .lock()
                .map_err(|error| Error::io("lock", &guard_path, error))?;
            let file = directory.join(FILE);
            let mut installed = read(&file)?;
            changed = installed.apply(&changes, growth);
            if changed != 0 {
                super::atomic::write(&file, &installed.render())?;
            }
        }
        if growth == Growth::Lockless {
            fs::remove_file(&marker).map_err(|error| Error::io("remove", &marker, error))?;
        }
        Ok(changed)
    }

    /// Note that Rawr seeded the lock at `lock`, whose text Cargo wrote as
    /// `text`, so the project's first start grows the set as
    /// [`Growth::Lockless`].
    pub(super) fn mark_seeded(&self, lock: &Path, text: &str) -> Result<(), Error> {
        let Some(directory) = self.directory() else {
            return Ok(());
        };
        let seeded = directory.join(SEEDED);
        fs::create_dir_all(&seeded).map_err(|error| Error::io("create", &seeded, error))?;
        super::atomic::write(&seeded.join(seeded_name(lock)), &lock_digest(text))
    }
}

/// Whether `toolchain` meets `package`'s `rust-version`. An unknown
/// toolchain or version meets it, and Cargo then says what it can't build.
fn buildable(package: &Package, toolchain: Option<RustVersion>) -> bool {
    match (package.rust_version, toolchain) {
        (Some(needed), Some(toolchain)) => needed <= toolchain,
        _ => true,
    }
}

fn read(file: &Path) -> Result<Installed, Error> {
    match fs::read_to_string(file) {
        Ok(text) => Ok(Installed::parse(&text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Installed::default()),
        Err(error) => Err(Error::io("read", file, error)),
    }
}

/// Every name and range the Cargo lock `lock` holds, path packages too.
fn lock_pairs(lock: &str) -> BTreeSet<Pair> {
    let Ok(document) = lock.parse::<DocumentMut>() else {
        return BTreeSet::new();
    };
    document
        .get("package")
        .and_then(|packages| packages.as_array_of_tables())
        .into_iter()
        .flatten()
        .filter_map(|table| {
            Some(Pair {
                name: table.get("name")?.as_str()?.into(),
                range: range(table.get("version")?.as_str()?).into(),
            })
        })
        .collect()
}

/// `version`'s compatible range: its major version, or `0.y`, or `0.0.z`.
fn range(version: &str) -> &str {
    let release = version.split(['-', '+']).next().unwrap_or(version);
    let mut dots = release.match_indices('.').map(|(at, _)| at);
    let (Some(first), second) = (dots.next(), dots.next()) else {
        return release;
    };
    let major = &release[..first];
    if major != "0" {
        return major;
    }
    let Some(second) = second else {
        return release;
    };
    if &release[first + 1..second] != "0" {
        return &release[..second];
    }
    release
}

/// The marker's name for the lock at `lock`: its directory's digest.
fn seeded_name(lock: &Path) -> String {
    let directory = lock.parent().unwrap_or(lock);
    let directory = fs::canonicalize(directory).unwrap_or_else(|_| directory.to_path_buf());
    format!(
        "{:016x}",
        crate::fnv(directory.as_os_str().as_encoded_bytes())
    )
}

fn lock_digest(text: &str) -> String {
    format!("{:016x}", crate::fnv(text.as_bytes()))
}

/// `text` as a TOML basic string.
fn quoted(text: &str) -> String {
    let mut quoted = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            character => quoted.push(character),
        }
    }
    quoted.push('"');
    quoted
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::Barrier;

    use super::{range, Env, Growth, Installed};

    const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";

    fn lock(packages: &[(&str, &str)]) -> String {
        let mut text =
            String::from("version = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n");
        for (name, version) in packages {
            text.push_str(&format!(
                "\n[[package]]\nname = \"{name}\"\nversion = \"{version}\"\nsource = \"{REGISTRY}\"\nchecksum = \"00\"\n"
            ));
        }
        text
    }

    #[test]
    fn a_range_is_the_major_or_the_first_nonzero_part() {
        assert_eq!(range("1.2.3"), "1");
        assert_eq!(range("0.4.1"), "0.4");
        assert_eq!(range("0.0.7"), "0.0.7");
        assert_eq!(range("2.0.0-rc.1"), "2");
    }

    /// A package id names an installed package by its source, name and
    /// exact version, in each of Cargo's spellings.
    #[test]
    fn a_package_id_names_an_installed_package() {
        let git = "git+https://github.com/example/tool?branch=main";
        let text = format!(
            "{}\n[[package]]\nname = \"tool\"\nversion = \"0.2.0\"\nsource = \"{git}#0abc\"\n",
            lock(&[("itoa", "1.0.18")])
        );
        let installed = Installed::parse(&text);
        assert!(installed.holds(&format!("{REGISTRY}#itoa@1.0.18")));
        assert!(installed.holds(&format!("itoa 1.0.18 ({REGISTRY})")));
        assert!(installed.holds(&format!("{git}#0.2.0")));
        assert!(installed.holds(&format!("{git}#tool@0.2.0")));
        assert!(!installed.holds(&format!("{REGISTRY}#itoa@1.0.17")));
        assert!(!installed.holds("sparse+https://index.crates.io/#itoa@1.0.18"));
        assert!(!installed.holds("path+file:///work/itoa#1.0.18"));
    }

    #[test]
    fn path_packages_and_unused_patches_stay_out_of_the_set() {
        let text = format!(
            "{}\n[[patch.unused]]\nname = \"gone\"\nversion = \"1.0.0\"\n",
            lock(&[("itoa", "1.0.18"), ("syn", "1.0.109"), ("syn", "2.0.1")])
        );
        let installed = Installed::parse(&text);
        assert_eq!(installed.len(), 3);
        assert!(installed.package("app", "0.1.0").is_none());
        assert!(installed.package("gone", "1.0.0").is_none());
    }

    #[test]
    fn a_locked_project_adds_only_what_the_set_lacks_and_a_lockless_one_replaces() {
        let installed = Installed::parse(&lock(&[("itoa", "1.0.11"), ("memchr", "2.8.2")]));
        let project = Installed::parse(&lock(&[("itoa", "1.0.18"), ("ryu", "1.0.23")]));
        let locked = installed.changes(&project, Growth::Locked);
        assert_eq!(locked.len(), 1);
        assert_eq!(locked[0].name(), "ryu");
        let lockless = installed.changes(&project, Growth::Lockless);
        assert_eq!(lockless.len(), 2);
        let mut grown = installed.clone();
        assert_eq!(grown.apply(&lockless, Growth::Lockless), 2);
        assert_eq!(grown.len(), 3);
        assert_eq!(grown.package("itoa", "1.0.0").unwrap().version(), "1.0.18");
    }

    #[test]
    fn a_merge_appends_only_the_ranges_the_lock_lacks_after_its_own_text() {
        let installed = Installed::parse(&lock(&[("itoa", "1.0.11"), ("memchr", "2.8.2")]));
        let own = lock(&[("itoa", "1.0.18")]);
        let merged = installed.merged(&own, None).unwrap();
        assert!(merged.starts_with(&own));
        let merged = Installed::parse(&merged);
        assert_eq!(merged.len(), 2);
        assert_eq!(merged.package("itoa", "1.0.0").unwrap().version(), "1.0.18");
        assert_eq!(
            installed.merged(&lock(&[("itoa", "1.0.18"), ("memchr", "2.0.0")]), None),
            None
        );
    }

    #[test]
    fn a_seed_leaves_out_what_the_toolchain_cannot_build() {
        let text = format!(
            "{}rust-version = \"1.200\"\n",
            lock(&[("itoa", "1.0.11"), ("memchr", "2.8.2")])
        );
        let installed = Installed::parse(&text);
        let old = "1.90".parse().ok();
        assert_eq!(Installed::parse(&installed.seed(old)).len(), 1);
        assert_eq!(Installed::parse(&installed.seed(None)).len(), 2);
        assert_eq!(Installed::parse(&installed.render()), installed);
    }

    #[test]
    fn concurrent_growth_loses_no_entry() {
        let root = std::env::temp_dir().join(format!("rawr-env-grow-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        let env = Env::global(&root.join("home"));
        let names = 8;
        let barrier = Arc::new(Barrier::new(names));
        let threads: Vec<_> = (0..names)
            .map(|index| {
                let project = root.join(format!("project-{index}"));
                std::fs::create_dir_all(&project).unwrap();
                let lock = project.join("Cargo.lock");
                std::fs::write(&lock, lock_text(index)).unwrap();
                let env = env.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    env.grow(&lock, |_| {}).unwrap()
                })
            })
            .collect();
        let grown: usize = threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .sum();
        assert_eq!(grown, names);
        assert_eq!(env.installed().unwrap().len(), names);
        // A warm locked start that adds nothing writes nothing.
        assert_eq!(
            env.grow(&root.join("project-0/Cargo.lock"), |_| panic!(
                "nothing changes"
            ))
            .unwrap(),
            0
        );
    }

    fn lock_text(index: usize) -> String {
        lock(&[(&format!("crate{index}"), "1.0.0")])
    }
}
