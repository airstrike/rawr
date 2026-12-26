//! The crate modules a load opens, as it found them (D1152.1, D1167.2):
//! each module's file, its text and what selects its items. Finding them
//! locates each module in Cargo's package graph, reads its file and keys
//! its selected text by a digest of that text, for every module, on
//! every load. A runner's kept load whose program kept its structure
//! reuses the last load's list while what it was found from holds: the
//! seeds, the prepared set, the package's dependencies and the files read
//! from outside the snapshot.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use rawr_runtime::ImmutableString;

use super::{fs, made, manifest, Builder, CrateModule, Id};
use crate::crate_source::Prepared;

/// A seed of what runs from source: an item and its module
/// (`crate_source::seeds_carrying`).
pub(super) type Seed = (String, Box<[ImmutableString]>);

/// When a file was last changed and how long it is, `None` when it can't
/// be read.
type Stamp = Option<(std::time::SystemTime, u64)>;

/// The stamp of `file`.
fn stamp(file: &Path) -> Stamp {
    let metadata = std::fs::metadata(file).ok()?;
    Some((metadata.modified().ok()?, metadata.len()))
}

/// What a load found its opened modules from, besides the program's
/// structure, its manifests and its snapshot's files, which a kept load
/// that patched the program keeps (`kept`).
pub(super) struct Listing {
    /// The seeds, which the program's items and calls, the records and
    /// what the runner carries make.
    pub(super) seeds: Vec<Seed>,
    /// The prepared set. A set read from rawr's home is read once per
    /// state of its files (`prepared::kept`), so its identity is checked
    /// first; one computed again is equal or not.
    pub(super) prepared: Arc<Prepared>,
    /// The package's dependencies before the modules added their crates'.
    pub(super) dependencies: Box<[manifest::rust::Dependency]>,
}

impl Listing {
    /// Whether `other` lists what this one listed.
    fn same(&self, other: &Self) -> bool {
        self.seeds == other.seeds
            && (Arc::ptr_eq(&self.prepared, &other.prepared) || self.prepared == other.prepared)
            && self.dependencies == other.dependencies
    }
}

/// One crate module a load opens.
#[derive(Clone)]
pub(super) struct Opening {
    /// The program's path to it.
    pub(super) path: Box<[ImmutableString]>,
    pub(super) found: CrateModule,
    /// Its file's text.
    pub(super) text: String,
    /// The digest of what selects its items, and the text they select.
    pub(super) selecting: [u8; 32],
    pub(super) selected: Arc<String>,
    /// Whether its generic items run from source.
    pub(super) from_source: bool,
    /// The prepared items it binds.
    pub(super) bound: BTreeSet<String>,
    /// Its path in the prepared set, when it has prepared items.
    pub(super) at: Option<Box<[ImmutableString]>>,
    /// The module whose refusals it keeps.
    pub(super) refusing: Option<Box<[ImmutableString]>>,
    /// The names an instance includes from source.
    pub(super) reached: BTreeSet<String>,
    /// Its file's stamp when its text was read from outside the snapshot.
    stamp: Option<Stamp>,
}

/// The modules a load opened and what it found them from.
pub(crate) struct Listed {
    listing: Listing,
    pub(super) opened: Arc<[Opening]>,
    /// The package's dependencies once the modules added their crates'.
    dependencies: Box<[manifest::rust::Dependency]>,
    /// Whether the load reused the last load's list.
    pub(super) reused: bool,
}

impl Listed {
    /// Whether a load of `listing` opens what this load opened: it lists
    /// the same, and each file read from outside the snapshot is as it
    /// was read.
    fn holds(&self, listing: &Listing) -> bool {
        self.listing.same(listing)
            && self.opened.iter().all(|opening| {
                opening
                    .stamp
                    .is_none_or(|was| stamp(&opening.found.file) == was)
            })
    }
}

/// How many times a load found its opened modules rather than reusing
/// the last load's.
#[cfg(test)]
pub(crate) fn found_count() -> usize {
    FOUND.get()
}

#[cfg(test)]
thread_local! {
    static FOUND: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What [`Builder::list`] needs of what the load derived from the seeds.
pub(super) struct Derived<'p> {
    /// The modules of the seeds, which run from source.
    pub(super) modules: Vec<Box<[ImmutableString]>>,
    pub(super) prepared: &'p Prepared,
    /// The names each module's instances include from source.
    pub(super) included: BTreeMap<Box<[ImmutableString]>, BTreeSet<String>>,
}

impl Builder<'_> {
    /// The modules `package` opens, `previous`'s when it holds for
    /// `listing`, else found from `derived`.
    pub(super) fn list(
        &mut self,
        package: Id,
        listing: Listing,
        derived: Derived<'_>,
        previous: Option<&Listed>,
    ) -> Listed {
        if let Some(previous) = previous.filter(|previous| previous.holds(&listing)) {
            if let Some(config) = self.packages[package.0].rust.as_mut() {
                config.dependencies.clone_from(&previous.dependencies);
            }
            return Listed {
                listing,
                opened: Arc::clone(&previous.opened),
                dependencies: previous.dependencies.clone(),
                reused: true,
            };
        }
        #[cfg(test)]
        FOUND.set(FOUND.get() + 1);
        let opened = self.find(package, derived).into();
        let dependencies = self.packages[package.0]
            .rust
            .as_ref()
            .map(|config| config.dependencies.clone())
            .unwrap_or_default();
        Listed {
            listing,
            opened,
            dependencies,
            reused: false,
        }
    }

    /// The kept modules, whose generic items a round runs from source,
    /// then each module the prepared walk reaches a from-source body in, a
    /// routing shell from the start that holds generic items only once an
    /// instance includes some (D1130.1), then each other module with a
    /// prepared item, whose generic items stay native.
    fn find(&mut self, package: Id, derived: Derived<'_>) -> Vec<Opening> {
        let Derived {
            modules,
            prepared,
            included,
        } = derived;
        let kept = modules.len();
        let shells = prepared.kept.len();
        let modules = modules
            .into_iter()
            .chain(prepared.kept.iter().cloned())
            // A crate's root is a prepared module too (D1123.4), though no
            // kept module is one (`crate_source::modules_in`).
            .chain(prepared.modules.keys().cloned())
            .collect::<Vec<_>>();
        // Each prepared module's items, by its file and its path in its
        // crate, which a kept module of it shares whatever path the
        // program reaches it by.
        // Each module's file, found once while the package's dependencies
        // are as they were: a module found later may add one of them.
        let mut files = BTreeMap::<Box<[ImmutableString]>, Option<CrateModule>>::new();
        let dependencies = |builder: &Self| {
            builder.packages[package.0]
                .rust
                .as_ref()
                .map_or(0, |config| config.dependencies.len())
        };
        let found_with = dependencies(self);
        let mut prepared_at = BTreeMap::new();
        for (path, names) in &prepared.modules {
            let found = files
                .entry(path.clone())
                .or_insert_with(|| self.crate_module_file(package, path));
            if let Some(found) = found {
                prepared_at.insert(
                    (found.file.clone(), found.module.clone()),
                    (path.clone(), names.clone()),
                );
            }
        }
        // The names each kept module's program module includes from
        // source, by its file and its path in its crate, whatever path
        // the program reaches it by: an instance's item and what its typed
        // edges reach, never a name another module's text writes
        // (D1130.1).
        let mut included_at = BTreeMap::<_, BTreeSet<String>>::new();
        for (path, names) in included {
            let found = files
                .entry(path.clone())
                .or_insert_with(|| self.crate_module_file(package, &path));
            if let Some(found) = found {
                included_at
                    .entry((found.file.clone(), found.module.clone()))
                    .or_default()
                    .extend(names);
            }
        }
        // The target every module's items are selected for, read of Cargo's
        // configuration files once.
        let target = crate::crate_source::built_for();
        let mut opened = Vec::new();
        let mut places = BTreeSet::new();
        let mut names = BTreeSet::new();
        for (index, path) in modules.into_iter().enumerate() {
            let found = match files.get(&path) {
                Some(found) if dependencies(self) == found_with => found.clone(),
                _ => self.crate_module_file(package, &path),
            };
            let Some(found) = found else {
                continue;
            };
            let place = (found.file.clone(), found.module.clone());
            if places.contains(&place) {
                continue;
            }
            // A shell no instance included an item of yet, with no
            // prepared item and no parent it stands for, opens later:
            // opened now, it would demand items an API holds no generic
            // alias of (rangemap's `inclusive_set::Intersection`). One with prepared items, or
            // globbed into its parent, opens now as a prepared module.
            if (kept..kept + shells).contains(&index)
                && found.mount.is_none()
                && !prepared_at.contains_key(&place)
                && included_at.get(&place).is_none_or(BTreeSet::is_empty)
            {
                continue;
            }
            // A kept module globbed into its parent stands for the
            // parent's path, so it holds the program module of a prepared
            // parent, whose items stay native through its glob. Kept
            // modules come first.
            let name = rawr_runtime::naming::name(
                found
                    .mount
                    .as_deref()
                    .or(found.hidden.as_deref())
                    .unwrap_or(&path[..]),
            );
            if !names.insert(name) {
                continue;
            }
            let reached = included_at.remove(&place).unwrap_or_default();
            let (at, bound) = match prepared_at.get(&place) {
                Some((at, bound)) => (Some(at.clone()), bound.clone()),
                None => (None, BTreeSet::new()),
            };
            places.insert(place);
            // A crate's sources are an immutable checkout, so a module a
            // save's snapshot lacks, one its edit opens, is read from there:
            // it is never a native miss (D1152.1, D1152.4). One read from
            // there keeps its stamp, which a kept list is valid by.
            let (text, stamp) = match self.read_to_string(&found.file) {
                Ok(text) => (text, None),
                Err(_) => match fs::read_to_string(&found.file) {
                    Ok(text) => (text, Some(stamp(&found.file))),
                    Err(_) => continue,
                },
            };
            // The crate's items as its own features select them, kept by
            // what selects them (`made`). The file stays a reload input
            // with its text on disk.
            let selecting = made::Key::new("selected")
                .text(&text)
                .debug(&(
                    &found.features,
                    found.module.is_empty(),
                    &found.inline,
                    &target,
                ))
                .finish();
            let selected = made::selected(selecting, || made::selected_text(&text, &found));
            if let Some(config) = self.packages[package.0].rust.as_mut() {
                // The module's crate, and each crate its text starts a
                // path at by a dependency of its own, by the program's
                // hidden name: a dependency it never names, as a platform's
                // crate on another platform, is none of the program's.
                // The text is searched only for a crate the program has no
                // dependency on yet.
                let written = |dependency: &manifest::rust::Dependency| {
                    found.externs.iter().any(|(name, alias)| {
                        *alias == dependency.alias && super::starts_path(&selected, name)
                    })
                };
                for (dependency, own) in found
                    .dependency
                    .iter()
                    .map(|dependency| (dependency, true))
                    .chain(
                        found
                            .extern_dependencies
                            .iter()
                            .map(|dependency| (dependency, false)),
                    )
                {
                    if config
                        .dependencies
                        .iter()
                        .any(|known| known.alias == dependency.alias)
                        || !own && !written(dependency)
                    {
                        continue;
                    }
                    let mut dependencies = std::mem::take(&mut config.dependencies).into_vec();
                    dependencies.push(dependency.clone());
                    config.dependencies = dependencies.into_boxed_slice();
                }
            }
            let from_source = index < kept || !reached.is_empty();
            // The module whose refusals a check of this one keeps
            // (D1120.4): its prepared module's, else a kept module's own
            // path, as futures-util's `stream` keeps `pub use
            // futures_core::stream::{BoxStream, LocalBoxStream};` and binds
            // no prepared item.
            let refusing = at.clone().or_else(|| from_source.then(|| path.clone()));
            opened.push(Opening {
                path,
                found,
                text,
                selecting,
                selected,
                from_source,
                bound,
                at,
                refusing,
                reached,
                stamp,
            });
        }
        opened
    }
}
