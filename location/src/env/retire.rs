//! The rawr half retires by reference, never by age (D1153.6, D986).
//!
//! A wheel lives while one of these reaches it:
//! - a registration whose project's path still exists;
//! - the global env's installed set, through a registration of a global
//!   project that resolved the wheel's package;
//! - a lease: a process holding the wheel's guard, or a reader holding an
//!   entry's.
//!
//! A wheel nothing reaches goes with each store entry its fields name that
//! no live wheel's fields name too. Removal never waits: a busy guard keeps
//! its wheel or entry for a later retirement.
//!
//! A runner's prepared set lives while a registration names its key. It is
//! recomputed when missing, so one a project names in the moment after the
//! registry was read may go, and that project prepares it again.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::store::{
    BINDINGS, CALLS, CLASSIFIED, CRATE_INDEX, EDGES, FORMATS, INVENTORIES, PREPARED, TEMPLATES,
};
use super::wheel::{Held, WHEELS};
use super::{Entry, Env, Id, Registration, Registry, Wheel};

/// What a retirement removed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Retired {
    /// The wheels removed.
    pub wheels: usize,
    /// The store entries removed.
    pub entries: usize,
    /// The registrations removed, whose projects are gone and which keep
    /// no installed package's wheel.
    pub registrations: usize,
    /// The prepared sets removed, which no registration names any more.
    pub prepared: usize,
}

/// How many wheels a retirement holds at once before it reads the
/// registry again, which bounds the files it keeps open.
const CHUNK: usize = 64;

/// The wheels the registry keeps alive.
struct Live {
    ids: BTreeSet<Id>,
    /// The files of the registrations that keep nothing.
    spent: Vec<PathBuf>,
}

/// The store entries the live wheels' fields name.
#[derive(Default)]
struct Kept {
    counted: BTreeSet<Id>,
    entries: BTreeSet<Entry>,
}

impl Kept {
    /// Count the entries of each of `ids` not counted yet.
    fn grow(&mut self, home: &Path, ids: &BTreeSet<Id>) {
        for id in ids {
            if self.counted.insert(id.clone()) {
                let fields = Wheel::new(home, id).fields().unwrap_or_default();
                self.entries.extend(fields.entries(home));
            }
        }
    }
}

impl Registry {
    /// The wheels reached by the registry as it is now.
    fn live(&self) -> Live {
        let installed = Env::global(&self.home).installed().unwrap_or_default();
        let mut live = Live {
            ids: BTreeSet::new(),
            spent: Vec::new(),
        };
        for (file, registration) in self.registrations() {
            if registration.project().exists() {
                live.ids
                    .extend(registration.wheels().map(|(id, _)| id.clone()));
                continue;
            }
            let installed = registration
                .wheels()
                .filter(|(_, package)| !registration.is_local() && installed.holds(package))
                .map(|(id, _)| id.clone())
                .collect::<Vec<_>>();
            if installed.is_empty() {
                live.spent.push(file);
            }
            live.ids.extend(installed);
        }
        live
    }

    /// Retire the wheels `replaced` named that `registration`, which
    /// replaced it, no longer names and nothing else reaches (the D986.1
    /// pattern): the registration's own rewrite supersedes them.
    #[must_use]
    pub fn retire_replaced(&self, replaced: &Registration, registration: &Registration) -> Retired {
        let dropped = replaced
            .wheels()
            .map(|(id, _)| id)
            .filter(|id| !registration.holds(id))
            .cloned()
            .collect::<Vec<_>>();
        let mut retired = self.retire(&dropped);
        if replaced.prepared() != registration.prepared() {
            retired.prepared += self.retire_prepared(replaced.prepared());
        }
        retired
    }

    /// Remove the prepared sets `keys`, each with its refusals, that no
    /// registration names. How many went.
    fn retire_prepared<'k>(&self, keys: impl IntoIterator<Item = &'k str>) -> usize {
        let keys = keys.into_iter().collect::<BTreeSet<_>>();
        if keys.is_empty() {
            return 0;
        }
        let registrations = self.registrations();
        let named = registrations
            .iter()
            .filter_map(|(_, registration)| registration.prepared())
            .collect::<BTreeSet<_>>();
        let directory = self.home.join(PREPARED);
        let mut retired = 0;
        for key in keys.difference(&named) {
            if fs::remove_file(directory.join(key)).is_ok() {
                retired += 1;
            }
            let beside = format!("{key}.");
            for file in names(&directory) {
                let name = file.file_name().map(|name| name.to_string_lossy());
                if name.is_some_and(|name| name.starts_with(&beside)) {
                    drop(fs::remove_file(file));
                }
            }
        }
        retired
    }

    /// Retire every wheel nothing reaches, then the registrations that
    /// keep nothing.
    #[must_use]
    pub fn sweep(&self) -> Retired {
        let wheels = self.home.join(WHEELS);
        reclaim(&wheels);
        let live = self.live();
        let candidates = fs::read_dir(&wheels)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| Id::new(&entry.file_name().to_string_lossy()))
            .filter(|id| !live.ids.contains(id))
            .collect::<Vec<_>>();
        let mut retired = self.retire(&candidates);
        let mut prepared = Vec::new();
        for file in live.spent {
            // The project may have come back since the registry was read.
            let spent = fs::read_to_string(&file)
                .ok()
                .and_then(|text| Registration::parse(&text))
                .filter(|registration| !registration.project().exists());
            if let Some(spent) = spent
                && fs::remove_file(&file).is_ok()
            {
                retired.registrations += 1;
                prepared.extend(spent.prepared().map(str::to_owned));
            }
        }
        retired.prepared += self.retire_prepared(prepared.iter().map(String::as_str));
        retired
    }

    /// `rawr cache clean`: [`Registry::sweep`], then every entry of the
    /// stores the rawr half keeps that no live wheel's fields name, as one
    /// left by a project that never recorded its wheels.
    #[must_use]
    pub fn clean(&self) -> Retired {
        let mut retired = self.sweep();
        let mut kept = Kept::default();
        kept.grow(&self.home, &self.live().ids);
        for entry in self.stored() {
            if !kept.entries.contains(&entry) && remove(&entry) == Removal::Removed {
                retired.entries += 1;
            }
        }
        retired
    }

    /// Every entry the rawr half's stores hold under Rawr's home.
    fn stored(&self) -> Vec<Entry> {
        let home = &self.home;
        let mut stored = Vec::new();
        for store in [EDGES, CALLS, TEMPLATES] {
            stored.extend(names(&home.join(store)).map(Entry::File));
        }
        for protocol in names(&home.join(FORMATS)) {
            stored.extend(names(&protocol.join(CRATE_INDEX)).map(Entry::File));
            let mut guarded = vec![protocol.join(BINDINGS), protocol.join(INVENTORIES)];
            guarded.extend(names(&protocol.join(CLASSIFIED)));
            for store in guarded {
                stored.extend(guarded_keys(&store).into_iter().map(|key| Entry::Guarded {
                    store: store.clone(),
                    key,
                }));
            }
        }
        stored
    }

    /// Retire each of `candidates` that nothing reaches, with each store
    /// entry its fields name that no live wheel's fields name. A wheel
    /// whose guard is busy stays. The registry is read again after each
    /// chunk of wheels is held, so a project that registered one since
    /// keeps it.
    fn retire(&self, candidates: &[Id]) -> Retired {
        let home = &self.home;
        let mut retired = Retired::default();
        let mut kept = Kept::default();
        for chunk in candidates.chunks(CHUNK) {
            let held = chunk
                .iter()
                .filter_map(|id| Some((id, Wheel::new(home, id).try_hold()?)))
                .collect::<Vec<_>>();
            if held.is_empty() {
                continue;
            }
            let live = self.live();
            kept.grow(home, &live.ids);
            for (id, _guard) in held {
                if live.ids.contains(id) {
                    continue;
                }
                let wheel = Wheel::new(home, id);
                let mut busy = false;
                for entry in wheel.fields().unwrap_or_default().entries(home) {
                    if kept.entries.contains(&entry) {
                        continue;
                    }
                    match remove(&entry) {
                        Removal::Removed => retired.entries += 1,
                        Removal::Absent => {}
                        Removal::Busy => busy = true,
                    }
                }
                // A wheel with a busy entry stays, so a later retirement
                // takes the entry once its reader lets it go.
                let directory = Entry::Tree(wheel.directory().to_path_buf());
                if !busy && remove(&directory) == Removal::Removed {
                    retired.wheels += 1;
                }
            }
        }
        retired
    }
}

/// What became of an entry a retirement removes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Removal {
    Removed,
    /// It wasn't there.
    Absent,
    /// A reader or writer holds its guard.
    Busy,
}

/// Remove `entry`, unless a reader or writer holds its guard, and then the
/// guard. A directory is first renamed aside, so no reader takes a part of
/// it for the entry.
fn remove(entry: &Entry) -> Removal {
    let gone = |removed: bool| {
        if removed {
            Removal::Removed
        } else {
            Removal::Absent
        }
    };
    match entry {
        Entry::File(path) => gone(fs::remove_file(path).is_ok()),
        Entry::Tree(path) => gone(aside(path)),
        Entry::Guarded { store, key } => {
            let path = store.join(&**key);
            let guard = store.join(format!(".lock-{key}"));
            if !path.exists() && !guard.exists() {
                return Removal::Absent;
            }
            let Some(held) = Held::try_exclusive(&guard) else {
                return Removal::Busy;
            };
            let removed = aside(&path);
            // Unlinked while held: a process that opened it before locks
            // an inode no path names, which it finds and opens the path
            // again (`guard::lock`).
            drop(fs::remove_file(&guard));
            drop(held);
            gone(removed)
        }
    }
}

/// Rename the directory at `path` aside in its parent, then remove it.
/// Whether it was there.
fn aside(path: &Path) -> bool {
    static ASIDE: AtomicU64 = AtomicU64::new(0);
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return false;
    };
    let retired = parent.join(format!(
        ".retired-{}.{}-{}",
        name.to_string_lossy(),
        std::process::id(),
        ASIDE.fetch_add(1, Ordering::Relaxed)
    ));
    if fs::rename(path, &retired).is_err() {
        return false;
    }
    drop(fs::remove_dir_all(&retired));
    true
}

/// Finish the removals under `directory` that an earlier retirement
/// renamed aside and didn't end.
fn reclaim(directory: &Path) {
    for entry in fs::read_dir(directory).into_iter().flatten().flatten() {
        if entry.file_name().to_string_lossy().starts_with(".retired-") {
            drop(fs::remove_dir_all(entry.path()));
        }
    }
}

/// The keys of the guarded store `store`: each entry's, and each guard's
/// whose entry is gone.
fn guarded_keys(store: &Path) -> BTreeSet<Box<str>> {
    fs::read_dir(store)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            match name.strip_prefix(".lock-") {
                Some(key) => Some(key.into()),
                None => (!name.starts_with('.')).then(|| name.into()),
            }
        })
        .collect()
}

/// The paths of the entries under `directory`, but its hidden ones.
fn names(directory: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::super::guard::{self, Lock};
    use super::super::{Fields, Id, Registration, Registry, Wheel};
    use super::Retired;

    const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";

    fn scratch(test: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("rawr-retire-{test}-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        fs::create_dir_all(&root).unwrap();
        root
    }

    fn id(text: &str) -> Id {
        Id::new(text).unwrap()
    }

    /// The package id of `name` at 1.0.0 from crates.io.
    fn package(name: &str) -> String {
        format!("{REGISTRY}#{name}@1.0.0")
    }

    /// The wheel `wheel` of the crate `name` in `home`, whose table's
    /// extraction key is each of `tables`, with its cells and tables on
    /// disk under protocol 7.
    fn wheel(home: &Path, wheel: &str, name: &str, tables: &[&str]) {
        let mut fields = Fields::default();
        fields.insert("cell", wheel);
        fields.insert("name", name);
        fields.insert("format", "protocol 7");
        for table in tables {
            fields.insert("extraction", table);
        }
        Wheel::new(home, &id(wheel)).record(&fields).unwrap();
        for entry in fields.entries(home) {
            let path = entry.path();
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            if path.extension().is_some() {
                fs::write(&path, b"cell").unwrap();
            } else {
                fs::create_dir_all(&path).unwrap();
                fs::write(path.join("table.json"), b"{}").unwrap();
            }
        }
    }

    /// Register the project `project` with the wheels `wheels`, each of
    /// the crate of its own name.
    fn register(home: &Path, project: &Path, wheels: &[&str], local: bool) -> Registration {
        let registration = registration(project, wheels, local);
        Registry::new(home).register(&registration).unwrap();
        registration
    }

    /// The registration of the project `project` with the wheels `wheels`,
    /// each of the crate of its own name.
    fn registration(project: &Path, wheels: &[&str], local: bool) -> Registration {
        let ids = wheels.iter().map(|wheel| (id(wheel), package(wheel)));
        let ids = ids.collect::<Vec<_>>();
        Registration::new(
            project,
            ids.iter().map(|(id, package)| (id, package.as_str())),
            "k",
            local,
        )
    }

    /// The prepared set `key` in `home`, with a refusal beside it.
    fn prepare(home: &Path, key: &str) {
        let prepared = home.join("prepared");
        fs::create_dir_all(&prepared).unwrap();
        fs::write(prepared.join(key), b"set").unwrap();
        fs::write(prepared.join(format!("{key}.build.refused")), b"").unwrap();
    }

    /// The names under `directory` that start with `.lock-`.
    fn guards(directory: &Path) -> Vec<String> {
        let mut guards = fs::read_dir(directory)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".lock-"))
            .collect::<Vec<_>>();
        guards.sort();
        guards
    }

    /// The names under `directory`, but its hidden ones, in order.
    fn names(directory: &Path) -> Vec<String> {
        let mut names = fs::read_dir(directory)
            .map(|entries| {
                entries
                    .flatten()
                    .map(|entry| entry.file_name().to_string_lossy().into_owned())
                    .filter(|name| !name.starts_with('.'))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// A project's rewritten registration retires the wheels only its old
    /// one held, with their entries, and keeps an entry another live wheel
    /// names and every wheel another project holds.
    #[test]
    fn a_rewritten_registration_retires_the_wheels_only_it_held() {
        let root = scratch("rewrite");
        let home = root.join("home");
        let (p, q) = (root.join("p"), root.join("q"));
        fs::create_dir_all(&p).unwrap();
        fs::create_dir_all(&q).unwrap();
        wheel(&home, "0a", "x", &["ea", "shared"]);
        wheel(&home, "0b", "y", &["eb"]);
        wheel(&home, "0c", "z", &["shared"]);
        let old = register(&home, &p, &["0a", "0b"], false);
        register(&home, &q, &["0b", "0c"], false);
        let registry = Registry::new(&home);
        let new = Registration::new(&p, [(&id("0b"), package("0b").as_str())], "k", false);
        let replaced = registry.register(&new).unwrap().unwrap();
        assert_eq!(replaced, old);
        let retired = registry.retire_replaced(&replaced, &new);
        assert_eq!(
            retired,
            Retired {
                wheels: 1,
                entries: 4,
                registrations: 0,
                prepared: 0,
            }
        );
        assert_eq!(names(&home.join("wheels")), ["0b", "0c"]);
        assert_eq!(names(&home.join("edges")), ["y-0b.edges", "z-0c.edges"]);
        assert_eq!(names(&home.join("calls")), ["y-0b.calls", "z-0c.calls"]);
        assert_eq!(
            names(&home.join("template-rows")),
            ["y-0b.templates", "z-0c.templates"]
        );
        let bindings = home.join("formats/7/bindings");
        assert_eq!(names(&bindings), ["eb", "shared"]);
        assert!(bindings.join("shared/table.json").is_file());
        drop(fs::remove_dir_all(&root));
    }

    /// A sweep keeps the wheels of a project that exists, and of a gone
    /// global project's installed packages, and a leased wheel or entry.
    /// It retires the rest, and the registrations that keep nothing. Once
    /// the lease ends, the next sweep takes the wheel.
    #[test]
    fn a_sweep_keeps_what_a_project_the_installed_set_or_a_lease_reaches() {
        let root = scratch("sweep");
        let home = root.join("home");
        let live = root.join("live");
        fs::create_dir_all(&live).unwrap();
        fs::create_dir_all(home.join("envs/global")).unwrap();
        fs::write(
            home.join("envs/global/installed.lock"),
            format!(
                "version = 4\n\n[[package]]\nname = \"0e\"\nversion = \"1.0.0\"\n\
                 source = \"{REGISTRY}\"\n\n[[package]]\nname = \"0f\"\n\
                 version = \"1.0.0\"\nsource = \"{REGISTRY}\"\n"
            ),
        )
        .unwrap();
        for (name, table) in [
            ("0a", "ea"),
            ("0d", "ed"),
            ("0e", "ee"),
            ("0f", "ef"),
            ("01", "e1"),
            ("02", "e2"),
        ] {
            wheel(&home, name, "c", &[table]);
        }
        register(&home, &live, &["0a"], false);
        // Gone projects: a global one, whose installed package's wheel
        // stays, and a local one, which the installed set never keeps.
        register(&home, &root.join("gone"), &["0e", "0d"], false);
        register(&home, &root.join("gone-local"), &["0f"], true);
        // 01 is registered by no one, and leased; 02's table is read.
        let lease = Wheel::new(&home, &id("01")).try_hold().unwrap();
        let bindings = home.join("formats/7/bindings");
        let reader = fs::File::create(bindings.join(".lock-e2")).unwrap();
        reader.try_lock_shared().unwrap();
        let registry = Registry::new(&home);
        assert_eq!(
            registry.sweep(),
            Retired {
                wheels: 2,
                entries: 2 * 4 + 3,
                registrations: 1,
                prepared: 0,
            }
        );
        // 02 stays for its read table, its cells gone.
        assert_eq!(names(&home.join("wheels")), ["01", "02", "0a", "0e"]);
        assert_eq!(names(&bindings), ["e1", "e2", "ea", "ee"]);
        assert_eq!(names(&home.join("envs/global/users")).len(), 2);
        // The reader unlocks, not only drops: a process another test
        // starts may hold a copy of its descriptor for a moment.
        reader.unlock().unwrap();
        drop((lease, reader));
        let retired = registry.sweep();
        assert_eq!((retired.wheels, retired.entries), (2, 4 + 1));
        assert_eq!(names(&home.join("wheels")), ["0a", "0e"]);
        assert_eq!(names(&bindings), ["ea", "ee"]);
        drop(fs::remove_dir_all(&root));
    }

    /// `rawr cache clean` takes every entry of the rawr half's stores that
    /// no live wheel names, and keeps the live ones.
    #[test]
    fn cache_clean_takes_every_entry_no_live_wheel_names() {
        let root = scratch("clean");
        let home = root.join("home");
        let live = root.join("live");
        fs::create_dir_all(&live).unwrap();
        wheel(&home, "0a", "x", &["ea"]);
        register(&home, &live, &["0a"], false);
        for orphan in [
            "edges/w-ff.edges",
            "calls/w-ff.calls",
            "template-rows/w-ff.templates",
            "formats/6/crate-index/w-00.index",
        ] {
            let path = home.join(orphan);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"orphan").unwrap();
        }
        for orphan in [
            "formats/7/bindings/orphan",
            "formats/7/inventories/orphan",
            "formats/7/classified/1-2-3-4/w-00",
        ] {
            fs::create_dir_all(home.join(orphan)).unwrap();
        }
        let retired = Registry::new(&home).clean();
        assert_eq!((retired.wheels, retired.entries), (0, 7));
        assert_eq!(names(&home.join("edges")), ["x-0a.edges"]);
        assert_eq!(names(&home.join("calls")), ["x-0a.calls"]);
        assert_eq!(names(&home.join("template-rows")), ["x-0a.templates"]);
        assert_eq!(names(&home.join("formats/7/bindings")), ["ea"]);
        assert!(names(&home.join("formats/7/classified/1-2-3-4")).is_empty());
        drop(fs::remove_dir_all(&root));
    }

    /// A project's prepared set goes when its registration is rewritten to
    /// another set, or when a sweep drops the registration. One another
    /// registration names stays.
    #[test]
    fn a_prepared_set_goes_with_the_last_registration_that_names_it() {
        let root = scratch("prepared");
        let home = root.join("home");
        let (p, q, gone) = (root.join("p"), root.join("q"), root.join("gone"));
        fs::create_dir_all(&p).unwrap();
        fs::create_dir_all(&q).unwrap();
        fs::create_dir_all(&gone).unwrap();
        for key in ["a0", "b0", "c0", "d0"] {
            prepare(&home, key);
        }
        let registry = Registry::new(&home);
        let named = |project: &Path, key: &str| {
            let registration = registration(project, &[], false).with_prepared(key);
            let replaced = registry.register(&registration).unwrap();
            (replaced, registration)
        };
        named(&p, "a0");
        named(&q, "b0");
        named(&gone, "c0");
        let prepared = home.join("prepared");
        assert_eq!(names(&prepared).len(), 4 * 2);
        // p moves to q's set: its own goes, q's stays.
        let (replaced, registration) = named(&p, "b0");
        let retired = registry.retire_replaced(&replaced.unwrap(), &registration);
        assert_eq!(retired.prepared, 1);
        assert_eq!(names(&prepared).len(), 3 * 2);
        // q moves on: b0 stays for p.
        let (replaced, registration) = named(&q, "d0");
        let retired = registry.retire_replaced(&replaced.unwrap(), &registration);
        assert_eq!(retired.prepared, 0);
        assert_eq!(names(&prepared).len(), 3 * 2);
        // gone's project goes, and the sweep drops it with its set.
        fs::remove_dir_all(&gone).unwrap();
        let retired = registry.sweep();
        assert_eq!((retired.registrations, retired.prepared), (1, 1));
        assert_eq!(
            names(&prepared),
            ["b0", "b0.build.refused", "d0", "d0.build.refused"]
        );
        drop(fs::remove_dir_all(&root));
    }

    /// A retired entry's guard goes with it, unless a reader holds it,
    /// and `rawr cache clean` takes a guard left with no entry.
    #[test]
    fn a_retired_entrys_guard_goes_once_nobody_holds_it() {
        let root = scratch("guards");
        let home = root.join("home");
        wheel(&home, "0a", "x", &["ea"]);
        wheel(&home, "0b", "y", &["eb"]);
        let bindings = home.join("formats/7/bindings");
        for key in ["ea", "eb", "orphan"] {
            fs::write(bindings.join(format!(".lock-{key}")), b"").unwrap();
        }
        let reader = guard::lock(&bindings.join(".lock-eb"), Lock::Shared).unwrap();
        let registry = Registry::new(&home);
        let retired = registry.sweep();
        assert_eq!(retired.wheels, 1);
        assert_eq!(guards(&bindings), [".lock-eb", ".lock-orphan"]);
        reader.unlock().unwrap();
        drop(reader);
        let retired = registry.clean();
        assert_eq!(retired.wheels, 1);
        assert!(guards(&bindings).is_empty());
        assert!(names(&bindings).is_empty());
        drop(fs::remove_dir_all(&root));
    }
}
