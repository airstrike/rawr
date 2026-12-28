//! The program's Rust side: the demand it seeds, the shadow crate rawr
//! writes for it, and the layout that a request for it declares.

use std::path::{Path, PathBuf};

use rawr_import_model::crate_demand::{Demanded, Level};
use rawr_import_vocabulary::limits::Limits;

use super::graph::Graph;
use super::manifest;
use super::manifest::rust::Config;

/// What [`Graph::rust_layout`] lays the program's Rust side out for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    /// The dependencies the program's manifest declares, with its own
    /// crate: no layout when it declares none.
    Declared,
    /// The program's runner: a package that declares no dependency still
    /// links its own crate, and each linked crate is named to the
    /// authoritative build for its calls.
    Runner,
}

/// The program's Rust side as [`Graph::rust_layout`] wrote it: the
/// project, its Cargo authority and profile, the dependencies it declares,
/// the packages rawr generated for its own crate, and the directories
/// whose builds record and are called.
/// It proves nothing: a request built from it validates its aliases, its
/// paths and its cache root again.
#[derive(Clone, Debug)]
pub struct Layout {
    root: PathBuf,
    profile: String,
    cargo_authority: PathBuf,
    dependencies: Vec<Dependency>,
    crates: Vec<Dependency>,
    recorded: Vec<PathBuf>,
    called: Vec<PathBuf>,
}

impl Layout {
    /// The project's root.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The Cargo profile the program builds with.
    #[must_use]
    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// The manifest whose profiles and patches Cargo reads.
    #[must_use]
    pub fn cargo_authority(&self) -> &Path {
        &self.cargo_authority
    }

    /// The dependencies the program's manifest declares.
    #[must_use]
    pub fn dependencies(&self) -> &[Dependency] {
        &self.dependencies
    }

    /// The packages rawr generated for the program's own crate: its
    /// library and, for a native binary, the binary's.
    #[must_use]
    pub fn crates(&self) -> &[Dependency] {
        &self.crates
    }

    /// The generated packages whose check records the native instances of
    /// marked generics (D866).
    #[must_use]
    pub fn recorded(&self) -> &[PathBuf] {
        &self.recorded
    }

    /// The linked crates' package directories, named to the authoritative
    /// build for their calls (D1135.1); none outside [`Scope::Runner`].
    #[must_use]
    pub fn called(&self) -> &[PathBuf] {
        &self.called
    }
}

/// One dependency a [`Layout`] declares, as the program's manifest or rawr's
/// generated package names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Dependency {
    alias: String,
    package: Option<String>,
    source: Source,
    features: Vec<String>,
    default_features: bool,
}

impl Dependency {
    /// The name the program uses it by.
    #[must_use]
    pub fn alias(&self) -> &str {
        &self.alias
    }

    /// The package's own name, when the alias renames it.
    #[must_use]
    pub fn package(&self) -> Option<&str> {
        self.package.as_deref()
    }

    /// Where it comes from.
    #[must_use]
    pub const fn source(&self) -> &Source {
        &self.source
    }

    /// The features it enables.
    #[must_use]
    pub fn features(&self) -> &[String] {
        &self.features
    }

    /// Whether it keeps its default features.
    #[must_use]
    pub const fn default_features(&self) -> bool {
        self.default_features
    }
}

/// Where a [`Dependency`] comes from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Source {
    /// A directory.
    Path(PathBuf),
    /// The registry, at a version requirement.
    Registry {
        /// The version requirement.
        version: String,
    },
    /// A git repository; the program's `Cargo.lock` pins the commit.
    Git {
        /// The repository.
        url: String,
        /// What it names in the repository.
        reference: Reference,
        /// A `version` beside `git`, which Cargo checks against the package.
        version: Option<String>,
    },
}

/// What a git [`Source`] names in its repository.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reference {
    /// A branch.
    Branch(String),
    /// A tag.
    Tag(String),
    /// A revision.
    Rev(String),
    /// The repository's default branch.
    DefaultBranch,
}

/// Why the program's Rust side could not be laid out.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A file of the layout could not be read or written.
    #[error("failed to {operation} `{path}`: {source}")]
    Io {
        /// What was being done.
        operation: &'static str,
        /// The file or directory.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
    /// A script's manifest could not be written out as its project.
    #[error("{reason}")]
    Script {
        /// Why, as the script's manifest reader says.
        reason: Box<str>,
    },
    /// A Rust module in a project whose root has no `[package]`.
    #[error(
        "`{path}` is a Rust module, so the project root needs a Cargo.toml with a `[package]`"
    )]
    UnpackagedModule {
        /// The module's file.
        path: PathBuf,
    },
    /// Native code sees a marked function rawr can't call it through yet.
    #[error("{reason}")]
    Island {
        /// The island's refusal, rendered.
        reason: Box<str>,
    },
    /// A dependency inherits from a workspace Cargo didn't resolve.
    #[error("Rust dependency `{alias}` inherits from a workspace that Cargo did not resolve")]
    WorkspaceInheritance {
        /// The dependency.
        alias: String,
    },
}

impl Graph {
    /// The importer limits profile: `Limits::standard()`. Every owner,
    /// resident and fallback route must use this same profile.
    #[must_use]
    pub fn rust_limits(&self) -> Limits {
        Limits::standard()
    }

    /// Write the program's shadow crate for `scope` and lay out what a
    /// request for its Rust side declares. `None` when the program has
    /// nothing to import for `scope`. The shadow crate's files are written
    /// as `copies` last saw them.
    ///
    /// # Errors
    ///
    /// [`Error::Io`] when a copy can't be read or written,
    /// [`Error::Script`] when a script's project can't be written,
    /// [`Error::UnpackagedModule`] for a Rust module with no `[package]`,
    /// [`Error::Island`] when native code sees a marked function rawr can't
    /// call it through yet, and [`Error::WorkspaceInheritance`] for a
    /// dependency Cargo didn't resolve.
    pub fn rust_layout(&self, scope: Scope, copies: &mut Copies) -> Result<Option<Layout>, Error> {
        let entry = self.entry_package();
        // A crate whose manifest declares no dependency and that has no
        // Rust module imports nothing: its runner is rawr and std alone.
        let config = match (entry.rust.as_ref(), entry.cargo(), scope) {
            (Some(config), _, _) => std::borrow::Cow::Borrowed(config),
            (None, Some(cargo), Scope::Runner) => {
                std::borrow::Cow::Owned(Config::from_cargo(&cargo.path, Box::default()))
            }
            (None, _, _) => return Ok(None),
        };
        script_project(entry)?;
        linked_crates(self, &config, copies);
        let app = app_crate(self, copies)?;
        let called = match scope {
            Scope::Declared => Vec::new(),
            Scope::Runner => copies.named_calls(),
        };
        let dependencies = dependencies(&config)?;
        Ok(Some(Layout {
            root: entry.root().to_path_buf(),
            profile: config.profile.clone(),
            cargo_authority: config.cargo_authority.clone(),
            dependencies,
            crates: app.crates,
            recorded: app.recorded,
            called,
        }))
    }

    /// The Rust edition of the entry crate's source, `2015` when its Cargo
    /// manifest names none, as Cargo reads it.
    #[doc(hidden)]
    #[must_use]
    pub fn rust_edition(&self) -> String {
        self.entry_package()
            .cargo()
            .and_then(|cargo| cargo.edition.clone())
            .unwrap_or_else(|| "2015".to_owned())
    }
}

impl Graph {
    /// Whether `alias` names a crate the Rust import selects: a Cargo
    /// dependency of the entry package, its own crate or its binary's.
    #[doc(hidden)]
    #[must_use]
    pub fn rust_declares(&self, alias: &str) -> bool {
        let entry = self.entry_package();
        let Some(config) = entry.rust.as_ref() else {
            return false;
        };
        config
            .dependencies
            .iter()
            .any(|dependency| dependency.alias.as_str() == alias)
            || entry.rust_crate() == Some(alias)
            || (entry.bin().is_some() && alias == super::island::BIN)
    }

    /// The file that keeps the paths the program's prepared set's bindings
    /// demand past the seed, kept by the configuration as its refusals are
    /// (D1156.4). `None` for a program with no prepared set.
    #[must_use]
    pub fn rust_prepared_demand_file(&self) -> Option<std::path::PathBuf> {
        self.entry_package()
            .crate_source_refusals()
            .map(super::crate_source::prepared::demand_beside)
    }

    /// Keep, as records of the program items that call them, the crate
    /// functions a check would run from source at the program's types,
    /// decided from their signatures before any check
    /// (`crate_source::interpreted::by_signature`, D1156.4), so the first
    /// round runs their modules from source rather than finding them by
    /// failing. The crates' indexes are kept where `store` finds. Whether
    /// the records grew, which a load of the program reads.
    pub fn rust_from_source_by_signature(
        &self,
        store: impl FnOnce() -> Option<std::path::PathBuf>,
    ) -> bool {
        use super::crate_source::{interpreted, keep_in};
        let entry = self.entry_package();
        if entry.rust.is_none() {
            return false;
        }
        let Some(program) = interpreted::Program::of(self) else {
            return false;
        };
        let sources = self.sources();
        let origins = entry.crate_source_origins(sources);
        // Each path a program item calls, with where it calls it.
        let mut called = Vec::new();
        let mut places = Vec::new();
        for (index, source) in sources.iter().enumerate() {
            let own = source.package() == entry.name()
                && !source
                    .modules()
                    .first()
                    .is_some_and(|module| rawr_runtime::naming::is_name(module));
            if !own {
                continue;
            }
            let text = source.text();
            for path in seed::paths(text) {
                if path.len() < 2 || !self.rust_declares(&path[0]) {
                    continue;
                }
                let Some(at) = call_of(text, path.last().map_or("", String::as_str)) else {
                    continue;
                };
                called.push(path);
                places.push((index, at));
            }
        }
        let found = interpreted::by_signature(&program, &called, store);
        let rawr = self.rawr_directory();
        let items = self.crate_source_items();
        let mut grew = false;
        for (at, module, seed) in found {
            let (index, byte) = places[at];
            let (Some(origin), Some(source)) = (origins.get(index), sources.get(index)) else {
                continue;
            };
            let Some(cause) = origin.cause(source.text(), byte) else {
                continue;
            };
            grew |= keep_in(&rawr, &items, &cause, &[(module, seed)]);
        }
        grew
    }

    /// The Rust paths the Rawr source names, found by a cheap
    /// syntactic pass (`use` items and qualified paths, with `use` bindings
    /// expanded). Only paths below a Cargo dependency alias or the package's
    /// own crate are kept, and a path that only
    /// qualifies a longer one at its level or above is dropped: demanding
    /// the longer path extracts every item on the way. A crate module's
    /// paths are demanded at the middle level and the program's at
    /// `Selected` (D1127.1). Sorted and joined, so the same source gives the
    /// same demand. An empty result when the crate imports no Rust.
    #[doc(hidden)]
    #[must_use]
    pub fn rust_demand_seed(&self) -> Vec<Demanded> {
        self.rust_demand_seed_scanned(&mut Scans::default())
    }

    /// [`Self::rust_demand_seed`], taking from `scans` what an earlier
    /// seed's scan found in each source of the same text, where a round
    /// that loaded the program again tokenized every source again. The
    /// graph's aliases and mounts route each scanned path as they are now.
    /// `scans` keeps only this graph's sources after.
    #[doc(hidden)]
    #[must_use]
    pub fn rust_demand_seed_scanned(&self, scans: &mut Scans) -> Vec<Demanded> {
        if self.entry_package().rust.is_none() {
            return Vec::new();
        }
        scans.generation = scans.generation.wrapping_add(1);
        let entry = self.entry_package();
        let app = entry.rust_crate();
        let declared = |path: &[&str]| path.len() >= 2 && self.rust_declares(path[0]);
        let mut paths = Vec::new();
        for source in self.sources() {
            // A crate module's program module names its own crate by
            // `crate` and `super`, which are the defining crate's paths
            // (`crate_source`), so they are demanded with the program's.
            let opened = source
                .modules()
                .first()
                .filter(|module| rawr_runtime::naming::is_name(module));
            // The types a crate module's program module declares, read
            // once rather than per path.
            let scanned = scans.of(source, opened.is_some());
            let own = &scanned.declared;
            // What a crate module's program module names, it names for its
            // prepared items, which need no more than the middle level.
            let level = match opened {
                Some(_) => Level::Headers,
                None => Level::Selected,
            };
            for path in scanned.paths.iter() {
                // A crate module's appended glob would demand every public
                // item of its module. What it
                // names below them is demanded instead, below.
                if opened.is_some() && path.last().is_some_and(|last| last == "*") {
                    continue;
                }
                if let Some(module) = opened {
                    let own = path
                        .first()
                        .filter(|first| path.len() >= 2 && own.contains(first.as_str()));
                    let segments = match own {
                        Some(_) => entry.crate_source_own(
                            module,
                            &path
                                .iter()
                                .map(|segment| {
                                    rawr_runtime::ImmutableString::from(segment.as_str())
                                })
                                .collect::<Vec<_>>(),
                        ),
                        None => crate_source_seed(entry, module, path),
                    };
                    if let Some(segments) = segments {
                        let segments = segments
                            .iter()
                            .map(|segment| segment.as_str())
                            .collect::<Vec<_>>();
                        if declared(&segments) {
                            paths.push(Demanded::new(segments.join("::"), level));
                        }
                        continue;
                    }
                }
                let segments = match app {
                    Some(app) if source.package() == entry.name() => {
                        app_crate_path(entry, app, source.modules(), path)
                            .unwrap_or_else(|| path.iter().map(String::as_str).collect())
                    }
                    _ => path.iter().map(String::as_str).collect::<Vec<_>>(),
                };
                if declared(&segments) {
                    paths.push(Demanded::new(segments.join("::"), level));
                }
            }
        }
        scans.keep_current();
        // What each crate module's program module names below its globs,
        // read from its prepared form, so a module demands the same paths
        // whether it is prepared or runs from source (D1122.2).
        for (module, demand) in entry.crate_source_demands() {
            // A glob is the program's path its module's own resolves to:
            // `use backend_dispatch::*;` is the child the module declares,
            // and `use super::*;` its parent (`crate_source_seed`).
            // A glob of a crate's root, as a module of a path crate behind
            // another ends with (`pub use __rawr_source_rawr_reload::*;`),
            // is a declared crate's path too.
            let globbed =
                |path: &[&str]| path.first().is_some_and(|first| self.rust_declares(first));
            let globs = demand.globs.iter().filter_map(|glob| {
                let written = glob.split("::").collect::<Vec<_>>();
                if globbed(&written) {
                    return Some(glob.clone());
                }
                let written = written.into_iter().map(str::to_owned).collect::<Vec<_>>();
                let routed = crate_source_seed(entry, module, &written)?;
                let routed = routed
                    .iter()
                    .map(|segment| segment.as_str())
                    .collect::<Vec<_>>();
                declared(&routed).then(|| routed.join("::"))
            });
            for glob in globs {
                // The glob's module itself, which rustc resolves the glob
                // to though no name below it is used, as a module whose
                // every binding was refused (D1120.4). A crate's root is
                // reached through the names below it, never whole.
                if glob.contains("::") {
                    paths.push(Demanded::new(glob.clone(), Level::Headers));
                }
                paths.extend(
                    demand
                        .names
                        .iter()
                        .map(|name| Demanded::new(format!("{glob}::{name}"), Level::Headers)),
                );
                // A prepared impl member through a type the module names
                // by no `use` of its own, as its own `Size` of a private
                // `mod size`, which the program reaches only below the
                // registry's glob: the check names `Size::add` there.
                paths.extend(
                    demand
                        .relative
                        .iter()
                        .chain(&demand.members)
                        .filter(|path| {
                            path.split("::").next().is_some_and(|first| {
                                !matches!(
                                    first,
                                    "crate" | "self" | "super" | "std" | "core" | "alloc"
                                ) && !self.rust_declares(first)
                            })
                        })
                        .map(|path| Demanded::new(format!("{glob}::{path}"), Level::Headers)),
                );
            }
        }
        // Each path a module's re-exports name, where rustc resolves it
        // from the module: its crate's extern prelude, `crate`, `super` or
        // a child it declares (D1122.2).
        for (module, demand) in entry.crate_source_demands() {
            for reexport in &demand.reexports {
                let written = reexport.split("::").map(str::to_owned).collect::<Vec<_>>();
                let Some(routed) = crate_source_seed(entry, module, &written) else {
                    continue;
                };
                let routed = routed
                    .iter()
                    .map(|segment| segment.as_str())
                    .collect::<Vec<_>>();
                if declared(&routed) {
                    paths.push(Demanded::new(routed.join("::"), Level::Headers));
                }
            }
        }
        // Each prepared impl member through its type, where rustc
        // resolves the type from the module (D1127.2).
        for (module, demand) in entry.crate_source_demands() {
            for member in &demand.members {
                let written = member.split("::").map(str::to_owned).collect::<Vec<_>>();
                let path = match crate_source_seed(entry, module, &written) {
                    Some(routed) => routed
                        .iter()
                        .map(|segment| segment.as_str())
                        .collect::<Vec<_>>()
                        .join("::"),
                    None => format!(
                        "{}::{}",
                        demand.own,
                        member.strip_prefix("self::").unwrap_or(member)
                    ),
                };
                // A member of a type whose module is private is demanded
                // through the type's re-export too, where the program
                // reaches it: `Pixels::into`, which iced_core's `impl
                // From<Pixels> for f32` gives, at
                // `__rawr_source_iced_core::Pixels`, beside its private
                // `pixels::Pixels`.
                let routed = path.rsplit_once("::").and_then(|(owner, name)| {
                    entry
                        .crate_source_spelling(owner)
                        .map(|spelled| format!("{spelled}::{name}"))
                });
                for path in std::iter::once(path).chain(routed) {
                    if declared(&path.split("::").collect::<Vec<_>>()) {
                        paths.push(Demanded::new(path, Level::Headers));
                    }
                }
            }
        }
        // Each generic item the linked crates' generic bodies reach, so a
        // save that runs one of their modules from source names no path
        // the runner's API wasn't resolved for (D1120.5).
        paths.extend(
            entry
                .crate_source_demand()
                .iter()
                .filter(|path| declared(&path.split("::").collect::<Vec<_>>()))
                .map(|path| Demanded::new(path.to_string(), Level::Headers)),
        );
        // Each member the program's adapters hold for a recorded call of a
        // trait impl's body (D1157.2, D1159.1). Its type alone, read at
        // the middle level, reads no inherent member. A field is read with
        // the type's shape.
        paths.extend(
            entry
                .crate_source_held_calls()
                .iter()
                .filter(|(_, _, member, _)| {
                    !member.starts_with(super::crate_source::prepared::FIELD)
                })
                .map(|(_, owner, member, _)| format!("{owner}::{member}"))
                .filter(|path| declared(&path.split("::").collect::<Vec<_>>()))
                .map(|path| Demanded::new(path, Level::Headers)),
        );
        // An async `main`'s entry, whose registration the compiler writes
        // (D513.4).
        if let (Some(app), Some(_)) = (app, entry.entry()) {
            paths.push(Demanded::selected(format!(
                "{app}::{}::start",
                rawr_lower::ENTRY_MODULE
            )));
        }
        // Each marked static native code holds, which marked code reads
        // where it is (#1291).
        if let Some(app) = app {
            for path in self.native_statics() {
                paths.push(Demanded::selected(
                    std::iter::once(app)
                        .chain(path.iter().map(rawr_runtime::ImmutableString::as_str))
                        .collect::<Vec<_>>()
                        .join("::"),
                ));
            }
        }
        // Each type of the crate's own an instance native code calls a
        // marked generic at names, which the resolver reads (D869).
        if let Some(app) = app {
            for instance in self.native_instances() {
                for ty in &instance.types {
                    paths.extend(
                        crate_paths(ty).map(|path| Demanded::selected(format!("{app}::{path}"))),
                    );
                }
            }
        }
        rawr_import_model::crate_demand::join(&mut paths);
        rawr_import_model::crate_demand::drop_qualifiers(&paths)
    }
}

/// The paths below `crate::` that `ty`, a type rustc wrote from the
/// crate's root, names: `grid::Message` of `Option<crate::grid::Message>`.
fn crate_paths(ty: &str) -> impl Iterator<Item = String> + '_ {
    ty.split(|character: char| {
        !(character.is_alphanumeric() || character == '_' || character == ':')
    })
    .filter_map(|path| path.strip_prefix("crate::"))
    .filter(|path| !path.is_empty())
    .map(str::to_owned)
}

/// What a crate module's program module demands below the globs its text
/// ends with (`crate_source::generic::text`), read from its prepared form,
/// which binds the module's prepared items and holds none of its generic
/// items: each glob's module, each prepared item's name and each name its
/// bindings write, and each path it writes from a name of its own, as
/// `cache::LookupCache` goes through a child module. Computed once per
/// load, the same for the module run from source as prepared.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct CrateModuleDemand {
    globs: Box<[String]>,
    names: Box<[String]>,
    relative: Box<[String]>,
    /// The program's path to the module itself.
    own: String,
    /// Each prepared impl member as its impl writes its type,
    /// `Ty::name`.
    members: Box<[String]>,
    /// Each path the module's public `use` declarations name but a glob,
    /// as the module writes it: the module run from source resolves them,
    /// so its prepared form demands them too, and a save that opens it
    /// demands nothing its start didn't.
    reexports: Box<[String]>,
}

impl CrateModuleDemand {
    /// The demand of `text`, a crate module's prepared program text, whose
    /// prepared items are `prepared`, and whose prepared impl members
    /// are `members` (`Ty::name`, `bound::impl_members`) at the
    /// module's path `own`, and whose public `use` declarations are
    /// `reexports`, beside all its `use` declarations, `scope`
    /// (`generic::reexports`), of a crate's root where `root`. An impl's
    /// member, `impl#N::name`, names no path of its own.
    pub(crate) fn of<'a, S: AsRef<str>>(
        text: &'a str,
        prepared: impl Iterator<Item = &'a str>,
        own: &[S],
        members: Vec<String>,
        (reexports, scope): (&str, &str),
        root: bool,
    ) -> Self {
        let mut reexported = seed::reexported(reexports, scope, root)
            .into_iter()
            .filter(|path| path.last().is_some_and(|last| last != "*"))
            .map(|path| path.join("::"))
            .collect::<Vec<_>>();
        // Each member's type as the module's own `use` declarations name
        // it: `Vector::from` of `impl From<Size> for Vector` after `use
        // crate::Vector;` is `crate::Vector::from`, which no module of the
        // program declares at the module's own path.
        let members = members
            .into_iter()
            .map(|member| {
                seed::reexported(&format!("use {member};"), scope, root)
                    .into_iter()
                    .next()
                    .map_or(member, |path| path.join("::"))
            })
            .collect::<Vec<_>>();
        reexported.sort_unstable();
        reexported.dedup();
        let mut globs = Vec::new();
        let mut relative = Vec::new();
        for path in seed::paths(text) {
            if path.last().is_some_and(|last| last == "*") {
                globs.push(path[..path.len() - 1].join("::"));
            } else if path
                .first()
                .is_some_and(|first| !matches!(first.as_str(), "crate" | "super" | "self"))
            {
                relative.push(path.join("::"));
            }
        }
        let names = prepared
            .filter(|name| !name.contains('#'))
            .chain(seed::names(text))
            .map(str::to_owned)
            .collect::<std::collections::BTreeSet<_>>();
        globs.sort_unstable();
        globs.dedup();
        relative.sort_unstable();
        relative.dedup();
        Self {
            globs: globs.into_boxed_slice(),
            names: names.into_iter().collect(),
            relative: relative.into_boxed_slice(),
            own: own.iter().map(AsRef::as_ref).collect::<Vec<_>>().join("::"),
            members: members.into_boxed_slice(),
            reexports: reexported.into_boxed_slice(),
        }
    }
}

/// Each type or trait `text` declares at any depth, as a crate module's
/// program module declares its own (`struct Style`): the name after
/// `struct`, `enum`, `trait`, `type` or `union` and one space, where the
/// keyword starts a word.
/// What the demand seed's scans found in each source's text, kept for a
/// later seed of the same text ([`Graph::rust_demand_seed_scanned`]): a
/// round that loads the program again after a refusal changes a few
/// sources of thousands (#2904).
#[derive(Default)]
pub struct Scans {
    /// Each source's scan, by its path and module path, with the text it
    /// is of.
    by_source: std::collections::HashMap<(PathBuf, Box<[rawr_runtime::ImmutableString]>), Scanned>,
    /// The seed that last read the scans, which keeps only what it read.
    generation: u64,
}

/// What one source's text gives the demand seed.
struct Scanned {
    /// The source's evidence, which holds the text scanned, and how long
    /// its file's own text is.
    evidence: rawr_runtime::diagnostic::Source,
    file: usize,
    /// The paths its text names (`seed::paths`).
    paths: std::rc::Rc<[Vec<String>]>,
    /// The types it declares, when its seed asked (`declared_types`).
    declared: std::collections::BTreeSet<Box<str>>,
    declares: bool,
    generation: u64,
}

impl Scans {
    /// The scan of `source`'s text, taken from the one kept for its path
    /// when that was of the same text and read its declared types if
    /// `declares` asks; else made, and kept.
    fn of(&mut self, source: &super::source::Source, declares: bool) -> &Scanned {
        let text = source.text();
        let key = (source.path().to_path_buf(), Box::from(source.modules()));
        let current = |scanned: &Scanned| {
            let held = &scanned.evidence.text()[..scanned.file];
            (std::ptr::eq(held, text) || held == text) && (scanned.declares || !declares)
        };
        let generation = self.generation;
        let scanned = match self.by_source.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) if current(entry.get()) => {
                entry.into_mut()
            }
            entry => {
                let scanned = Scanned {
                    evidence: source.diagnostic().clone(),
                    file: text.len(),
                    paths: seed::paths(text).into(),
                    declared: if declares {
                        declared_types(text).into_iter().map(Box::from).collect()
                    } else {
                        std::collections::BTreeSet::new()
                    },
                    declares,
                    generation,
                };
                match entry {
                    std::collections::hash_map::Entry::Occupied(mut entry) => {
                        entry.insert(scanned);
                        entry.into_mut()
                    }
                    std::collections::hash_map::Entry::Vacant(entry) => entry.insert(scanned),
                }
            }
        };
        scanned.generation = generation;
        scanned
    }

    /// Let go of each scan the last seed didn't read: a source no longer
    /// in the program, or one whose text changed.
    fn keep_current(&mut self) {
        let generation = self.generation;
        self.by_source
            .retain(|_, scanned| scanned.generation == generation);
    }

    /// The paths kept for the source at `path` and `modules`, when there
    /// is a scan of it.
    #[cfg(test)]
    fn paths_of(
        &self,
        path: &Path,
        modules: &[rawr_runtime::ImmutableString],
    ) -> Option<&std::rc::Rc<[Vec<String>]>> {
        self.by_source
            .get(&(path.to_path_buf(), Box::from(modules)))
            .map(|scanned| &scanned.paths)
    }
}

fn declared_types(text: &str) -> std::collections::BTreeSet<&str> {
    let word = |c: char| c.is_alphanumeric() || c == '_';
    let mut names = std::collections::BTreeSet::new();
    for keyword in ["struct ", "enum ", "trait ", "type ", "union "] {
        for (at, _) in text.match_indices(keyword) {
            if text[..at].chars().next_back().is_some_and(word) {
                continue;
            }
            let rest = &text[at + keyword.len()..];
            let end = rest.find(|c: char| !word(c)).unwrap_or(rest.len());
            if end > 0 {
                names.insert(&rest[..end]);
            }
        }
    }
    names
}

/// The program's path that `path`, written in the program module `module`
/// of a crate module's generic items, names by `crate` or `super`
/// (`Package::crate_source_path`), by a crate the defining crate depends
/// on, or by a module the crate module declares. `None` for a path that
/// starts otherwise.
fn crate_source_seed(
    entry: &super::graph::Package,
    module: &str,
    path: &[String],
) -> Option<Vec<rawr_runtime::ImmutableString>> {
    let supers = path
        .iter()
        .take_while(|segment| *segment == "super")
        .count();
    let rest = match path.first()?.as_str() {
        "crate" => &path[1..],
        _ if supers > 0 => &path[supers..],
        // A crate the defining crate names by a dependency of its own, or
        // a module the crate module declares.
        first => {
            let tail = path[1..]
                .iter()
                .map(|segment| rawr_runtime::ImmutableString::from(segment.as_str()))
                .collect::<Vec<_>>();
            if let Some(alias) = entry.crate_source_extern(module, first) {
                return Some(std::iter::once(alias.clone()).chain(tail).collect());
            }
            return entry
                .crate_source_child(module, first, &tail)
                .map(|(_, routed)| routed);
        }
    };
    let rest = rest
        .iter()
        .map(|segment| rawr_runtime::ImmutableString::from(segment.as_str()))
        .collect::<Vec<_>>();
    entry
        .crate_source_path(module, supers, &rest)
        .map(|spelled| entry.crate_source_routed(spelled))
}

/// A script path (`crate::model::Thing`, `super::model::Thing`, or
/// `model::Thing` from the module declaring `model`) that lands in a `.rs`
/// module, spelled through the app's crate name (`app::model::Thing`).
fn app_crate_path<'a>(
    entry: &super::graph::Package,
    app: &'a str,
    modules: &'a [rawr_runtime::ImmutableString],
    path: &'a [String],
) -> Option<Vec<&'a str>> {
    let first = path.first()?;
    let supers = path
        .iter()
        .take_while(|segment| *segment == "super")
        .count();
    let mut absolute = Vec::new();
    let rest = if first == "crate" {
        &path[1..]
    } else if supers > 0 {
        absolute.extend(
            modules[..modules.len().checked_sub(supers)?]
                .iter()
                .map(|module| module.as_str()),
        );
        &path[supers..]
    } else {
        absolute.extend(modules.iter().map(|module| module.as_str()));
        path
    };
    absolute.extend(rest.iter().map(String::as_str));
    entry
        .is_native_path(&absolute)
        .then(|| std::iter::once(app).chain(absolute).collect())
}

/// Where `text` first calls a function named `name`: the name, then `(`
/// or a turbofish, as a word of its own.
/// Each path `text`, a program source, calls into a crate `declares` names
/// by its first segment, by its segments: what `seed::paths` finds there
/// whose last segment is called (D1187.5).
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
pub(crate) fn called_crate_paths(text: &str, declares: impl Fn(&str) -> bool) -> Vec<Vec<String>> {
    seed::paths(text)
        .into_iter()
        .filter(|path| {
            path.len() >= 2
                && declares(&path[0])
                && call_of(text, path.last().map_or("", String::as_str)).is_some()
        })
        .collect()
}

fn call_of(text: &str, name: &str) -> Option<usize> {
    if name.is_empty() {
        return None;
    }
    let word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(name).map(|(at, _)| at).find(|&at| {
        let before = text[..at].chars().next_back().is_none_or(|c| !word(c));
        let after = text[at + name.len()..].trim_start();
        before && (after.starts_with('(') || after.starts_with("::<"))
    })
}

/// A script's expanded manifest and its lockfile, in its directory in
/// rawr's area: the project Cargo builds the script's runner in (D608
/// point 6).
fn script_project(entry: &super::graph::Package) -> Result<(), Error> {
    match entry.cargo() {
        Some(cargo) if entry.is_script() => {
            super::manifest::script::materialize(cargo).map_err(|reason| Error::Script {
                reason: reason.into_boxed_str(),
            })
        }
        _ => Ok(()),
    }
}

/// The app's own crate as a Cargo path dependency. Rawr writes a
/// generated package under `crate/` in the project's Rawr directory
/// (`target/rawr/crate/` for a crate of its own): the app's `[package]` and
/// `[dependencies]`, a copy of each `.rs` module under `target/rawr/crate/src/`
/// with crate-wide visibility made public (`polyglot::widened`), and a
/// library root that declares each `.rs` module a marked module declares, in
/// the same tree (`#[path]` on one private inline module rooted at the
/// copies), re-exported at the crate root. Rust follows the `.rs` modules'
/// own `mod` declarations. The marked modules are absent, so the crate
/// builds without them. Files are rewritten only when they change.
///
/// A crate whose root is native (D501) is laid out as Cargo has it: its
/// root and native modules copied under `target/rawr/crate/src/`, the root
/// with the island's runtime support at its end, and in place of each
/// marked file its generated trampolines (`island::shadow`). A save that
/// changes no trampoline rewrites nothing, so nothing is built again. A
/// marked root whose native modules use marked code is laid out the same
/// way, its root a generated file too, with the support at its end: native
/// code calls the marked items it names through their trampolines.
///
/// A program that runs from the package's library has a native binary
/// beside it (#1107): the library is laid out with trampolines, as a
/// native root's crate is, and the binary gets a generated package of its
/// own under `bin/`, a library named [`island::BIN`] whose root is a copy
/// of `src/main.rs` with the island's runtime support at its end. It
/// depends on the library by the library's crate name, as Cargo builds the
/// binary, so the binary reaches the marked modules through the library.
///
/// [`island::BIN`]: super::island::BIN
/// The generated packages of the program's own crate, as [`app_crate`]
/// lays them out.
struct App {
    /// Each package, as a path dependency of the request.
    crates: Vec<Dependency>,
    /// The directories of those whose check records the native instances
    /// of marked generics (D866): a native root's crate and its binary's.
    recorded: Vec<std::path::PathBuf>,
}

/// The shadow crate's files as this process last wrote or linked them, so
/// a round writes and reads again only the files whose text changed. An
/// owner keeps one across its saves; one check makes its own (#1849).
#[derive(Default)]
pub struct Copies {
    /// The project root and its Rawr directory, resolved once.
    directory: Option<(std::path::PathBuf, std::path::PathBuf)>,
    /// Each copy as this process last saw it hold its text.
    written: std::collections::HashMap<std::path::PathBuf, Written>,
    /// Each linked asset's original as it was linked: its length and its
    /// modification time.
    linked: std::collections::HashMap<std::path::PathBuf, (u64, std::time::SystemTime)>,
    /// Every linked crate's package directory the program's last load
    /// found, each named to the authoritative build for its calls
    /// (D1135.1).
    named: Vec<std::path::PathBuf>,
    /// Each linked crate whose cell of calls was missing when the program
    /// was last loaded (D1132.2).
    called: Vec<Called>,
    /// Whether one of `called` may still stop the authoritative build for
    /// its rows in this process.
    calls_missing: bool,
}

/// A linked crate whose cell of calls is missing (D1132.2): its package
/// directory, its package id when it is a registry or git package, whose
/// id names no directory, and the cell's file.
struct Called {
    directory: std::path::PathBuf,
    id: Option<String>,
    file: std::path::PathBuf,
}

/// How many times each crate whose cell of calls was missing has stopped
/// an authoritative build in this process. A unit checked before its entry
/// was tracked writes no rows, so its first stop invalidates it and a
/// second one reads them (D1135.2); a crate never stops a third time.
static CALLS_STOPS: std::sync::Mutex<std::collections::BTreeMap<std::path::PathBuf, u8>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// The stops a crate whose cell of calls is missing may make (D1135.2).
const CALLS_STOPS_PER_CRATE: u8 = 2;

impl Copies {
    /// Every linked crate, named for its calls whenever a start has linked
    /// crates, so each unit's tracked entry never changes between processes
    /// (D1135.1). Whether the build stops for missing rows is
    /// [`Self::calls_missing`].
    fn named_calls(&mut self) -> Vec<std::path::PathBuf> {
        let mut stops = CALLS_STOPS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.calls_missing = false;
        for called in &self.called {
            let stopped = stops.entry(called.directory.clone()).or_default();
            if *stopped < CALLS_STOPS_PER_CRATE {
                *stopped += 1;
                self.calls_missing = true;
            }
        }
        if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
            eprintln!(
                "rawr: the authoritative build names {} linked crates for their calls, {} of them \
                 without a cell{}",
                self.named.len(),
                self.called.len(),
                if self.calls_missing {
                    ", and stops for their rows"
                } else {
                    ""
                }
            );
        }
        self.named.clone()
    }

    /// Whether the last layout named a crate whose cell of calls is
    /// missing and may still stop, so its build is to stop for the rows.
    #[must_use]
    pub fn calls_missing(&self) -> bool {
        self.calls_missing
    }

    /// Keeps each of `rows`, by its unit's package id, in the cell of the
    /// crate it was built from (D1132.2), and says how many cells it wrote.
    ///
    /// A crate that made its last stop (D1135.2) and still has no rows
    /// gets an empty cell: its unit was invalidated at the first stop and
    /// checked at the second, so it calls nothing the build records. Its
    /// cell was never written, and every later process stopped twice more
    /// for rows that never came.
    ///
    /// # Errors
    ///
    /// A cell can't be written.
    pub fn keep_calls(&self, rows: &[(Box<str>, String)]) -> std::io::Result<usize> {
        let mut kept = 0;
        let mut answered = vec![false; self.called.len()];
        for (package, text) in rows {
            let directory = rawr_import_model::record::package_directory(package);
            let Some(at) = self.called.iter().position(|called| {
                called.id.as_deref() == Some(&**package)
                    || directory.as_ref().is_some_and(|directory| {
                        std::fs::canonicalize(&called.directory)
                            .is_ok_and(|named| named == *directory)
                    })
            }) else {
                continue;
            };
            write_cell(&self.called[at].file, text)?;
            answered[at] = true;
            kept += 1;
        }
        let stops = CALLS_STOPS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        for (called, answered) in self.called.iter().zip(answered) {
            let last = stops
                .get(&called.directory)
                .is_some_and(|stopped| *stopped >= CALLS_STOPS_PER_CRATE);
            if !answered && last {
                write_cell(&called.file, "")?;
                kept += 1;
            }
        }
        Ok(kept)
    }
}

/// Write `text` to the cell of calls `file`, through a partial file beside
/// it, so a reader never sees half a cell.
fn write_cell(file: &Path, text: &str) -> std::io::Result<()> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let partial = file.with_extension("partial");
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, file)
}

/// One copy as [`Copies`] last saw it hold its text: the text's digest and
/// length, and the file's modification time then.
#[derive(Clone, Copy, Eq, PartialEq)]
struct Written {
    digest: u64,
    len: u64,
    modified: std::time::SystemTime,
}

impl Copies {
    /// The Rawr directory of the project at `root` under this process's
    /// environment, resolved the first time and kept.
    pub fn rawr_directory_here(&mut self, root: &Path) -> std::path::PathBuf {
        match &self.directory {
            Some((kept, directory)) if kept == root => directory.clone(),
            _ => {
                let directory = rawr_location::rawr_directory_here(root);
                self.directory = Some((root.to_path_buf(), directory.clone()));
                directory
            }
        }
    }
}

/// Each crate whose generic code the program's items reach
/// (`crate_source::modules_in`) or whose generic items the
/// configuration's reach touches (`crate_source::linked`), by its own
/// package directory: the source Cargo resolved, which every build
/// compiles unchanged (D1197.1). Each is named to the authoritative build
/// for its calls (D1135.1), and each whose cell of calls is missing is
/// kept with the cell's file (D1132.2).
fn linked_crates(graph: &Graph, config: &Config, copies: &mut Copies) {
    let entry = graph.entry_package();
    let rawr = copies.rawr_directory_here(entry.root());
    let modules = super::crate_source::modules_in(&rawr, &graph.crate_source_items());
    let mut crates = super::crate_source::crates(&modules);
    let path_dependencies = config
        .dependencies
        .iter()
        .filter(|dependency| matches!(dependency.source, manifest::rust::Source::Path(_)))
        .map(|dependency| dependency.alias.clone())
        .collect::<Vec<_>>();
    let program = entry.cargo_manifest().map(|(manifest, _)| {
        super::crate_source::interpreted::Program::own(manifest, graph.sources(), entry.name())
    });
    let linked = super::crate_source::linked::linked_in(
        &rawr,
        &graph.crate_source_key(),
        program.as_ref(),
        !config.dependencies.is_empty(),
        &path_dependencies,
    );
    for name in linked.path {
        if !crates.contains(&name) {
            crates.push(name);
        }
    }
    copies.called.clear();
    copies.named.clear();
    if crates.is_empty() && linked.trees.is_empty() {
        return;
    }
    let missing = entry.crate_source_called();
    let canonical = |directory: &Path| {
        std::fs::canonicalize(directory).unwrap_or_else(|_| directory.to_path_buf())
    };
    let mut directories = Vec::new();
    for dependency in &config.dependencies {
        if let manifest::rust::Source::Path(directory) = &dependency.source
            && crates.contains(&dependency.alias)
        {
            directories.push((canonical(directory), None));
        }
    }
    // A registry or git package: the one Cargo unpacked or checked out.
    let located = program
        .as_ref()
        .and_then(|program| super::crate_source::located::graph(program.manifest()));
    if let Some(located) = &located {
        for id in &linked.trees {
            if let Some(index) = located.index_of(id) {
                let package = located.package(index);
                directories.push((canonical(&package.directory), Some(package.id.clone())));
            }
        }
    }
    for path in &modules {
        let direct = config.dependencies.iter().any(|dependency| {
            matches!(dependency.source, manifest::rust::Source::Path(_))
                && path.first() == Some(&dependency.alias)
        });
        if direct {
            continue;
        }
        if let Some(found) = super::crate_source::located::locate(&config.cargo_authority, path)
            && found.package.source.is_some()
        {
            directories.push((
                canonical(&found.package.directory),
                Some(found.package.id.clone()),
            ));
        }
    }
    for (directory, id) in directories {
        if copies.named.contains(&directory) {
            continue;
        }
        if let Some((_, file)) = missing
            .iter()
            .find(|(original, _)| canonical(original) == directory)
        {
            copies.called.push(Called {
                directory: directory.clone(),
                id,
                file: file.clone(),
            });
        }
        copies.named.push(directory);
    }
}

/// The digest [`Copies`] keeps of a copy's text.
fn digest(text: &str) -> u64 {
    ahash::RandomState::with_seeds(0x7261_7772, 0x636f_7079, 0x7368_6164, 0x6f77).hash_one(text)
}

fn app_crate(graph: &Graph, copies: &mut Copies) -> Result<App, Error> {
    let entry = graph.entry_package();
    let (Some(alias), Some(cargo)) = (entry.rust_crate(), entry.cargo()) else {
        if let Some(module) = entry.native_root().or_else(|| entry.rust_modules().first()) {
            return Err(Error::UnpackagedModule {
                path: module.path().to_path_buf(),
            });
        }
        return Ok(App {
            crates: Vec::new(),
            recorded: Vec::new(),
        });
    };
    let module_root = graph
        .entry_source()
        .path()
        .parent()
        .unwrap_or(entry.root())
        .to_path_buf();
    let directory = copies.rawr_directory_here(entry.root()).join("crate");
    let package = cargo.path.parent().unwrap_or(entry.root());
    let sources = directory.join("src");
    let mut instances = Vec::new();
    let mut files = if entry.has_trampolines() {
        let mut shadow = graph
            .island_shadow()
            .unwrap_or_else(|| super::island::Shadow {
                files: Vec::new(),
                shape: super::island::Shape::default(),
                refused: Vec::new(),
                objects: Vec::new(),
                handles: Vec::new(),
                generic: std::collections::BTreeMap::new(),
            });
        // The program reads the reports from the graph
        // ([`super::graph::Graph::island_refusal`]); its text is the reason.
        if let Some(refusal) = super::island::refusal(std::mem::take(&mut shadow.refused)) {
            return Err(Error::Island {
                reason: rawr_runtime::diagnostic::render(&refusal).trim_end().into(),
            });
        }
        let root_path = entry
            .native_root()
            .map_or(graph.entry_source().path(), super::graph::RustModule::path);
        let relative = root_path
            .strip_prefix(&module_root)
            .unwrap_or(root_path)
            .to_path_buf();
        instances = graph.instance_entries(&shadow.generic);
        // A native root is copied; a marked root's generated file stands
        // for it, as each marked module's does, and the program's `main`
        // is Rawr's, with its runtime's entry when it is async (D513.4).
        let root_text = match entry.native_root() {
            Some(root) => native_root(
                root,
                package,
                !entry.is_library(),
                Some(&shadow),
                &instances,
            ),
            None => {
                let at = shadow.files.iter().position(|(path, _)| *path == relative);
                let mut text = at.map_or_else(String::new, |at| shadow.files.remove(at).1);
                text.push_str(&super::island::support(
                    false,
                    &shadow.objects,
                    &shadow.handles,
                    &instances,
                ));
                if let Some(attribute) = entry.entry() {
                    text.push_str(&super::entry::source(attribute));
                }
                text
            }
        };
        let mut files = support_package(&directory);
        files.extend([
            (
                directory.join("Cargo.toml"),
                with_support(
                    app_manifest(cargo, &Path::new("src").join(&relative)),
                    &directory,
                ),
            ),
            (sources.join(&relative), root_text),
        ]);
        files.extend(
            shadow
                .files
                .into_iter()
                .map(|(path, text)| (sources.join(path), text)),
        );
        files
    } else {
        let mut library = app_library(entry, &sources);
        if let Some(attribute) = entry.entry() {
            library.push_str(&super::entry::source(attribute));
        }
        vec![
            (
                directory.join("Cargo.toml"),
                app_manifest(cargo, Path::new("lib.rs")),
            ),
            (directory.join("lib.rs"), library),
        ]
    };
    let named = named_by_instances(&instances);
    for module in entry.rust_modules() {
        let Ok(relative) = module.path().strip_prefix(&module_root) else {
            continue;
        };
        let declared_by_rawr = !declared_by_rust(entry, module.modules());
        let widened = rawr_resolve::project::polyglot::widened(
            module.text(),
            declared_by_rawr,
            module.path(),
            package,
        );
        // A native module on the way to a marked one is the marked one's
        // ancestor, whose every item rustc lets it name, as the root's
        // (#1467).
        let copy = if entry.is_bridge(module.modules()) {
            rawr_resolve::project::polyglot::root_items_public(&widened)
        } else if let Some(names) = named.get(
            &module
                .modules()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
        ) {
            rawr_resolve::project::polyglot::named_items_public(&widened, names)
        } else {
            widened
        };
        // Under a marked root, a native type is named by its path whatever
        // module declares it (#1932).
        let copy = if entry.native_root().is_none() {
            rawr_resolve::project::polyglot::modules_public(&copy)
        } else {
            copy
        };
        files.push((sources.join(relative), copy));
    }
    if !entry.is_script() {
        files.extend(build_script(cargo, &directory, entry.features())?);
    }
    write_changed(files, &mut copies.written)?;
    if entry.has_trampolines() || !entry.rust_modules().is_empty() {
        link_assets(&module_root, &sources, &mut copies.linked)?;
    }
    // The features Cargo enabled for the package under the command's
    // feature flags, and no others: `default` among them when it is on.
    let mut crates = vec![Dependency {
        alias: alias.to_string(),
        package: Some(cargo.package.clone()),
        source: Source::Path(directory.clone()),
        features: entry.features().names().map(str::to_owned).collect(),
        default_features: false,
    }];
    let mut recorded = Vec::new();
    if entry.has_trampolines() || entry.bin().is_some() {
        recorded.push(directory.clone());
    }
    if let Some(bin) = entry.bin() {
        crates.push(bin_crate(
            bin,
            cargo,
            &directory,
            &module_root,
            entry.features(),
            &mut copies.written,
        )?);
        recorded.push(directory.with_file_name("bin"));
    }
    Ok(App { crates, recorded })
}

/// What the support table names below the crate's root, by the module
/// that declares it: each module on the way to an item its instances'
/// types and entries name, and the item itself (D869). The root's own
/// items are its descendants' to name, the table's included.
fn named_by_instances(
    instances: &[super::instances::Entry],
) -> std::collections::BTreeMap<Vec<String>, std::collections::BTreeSet<String>> {
    let mut named = std::collections::BTreeMap::<_, std::collections::BTreeSet<_>>::new();
    let texts = instances.iter().flat_map(|instance| {
        instance
            .types
            .iter()
            .chain(std::iter::once(&instance.function))
    });
    for text in texts {
        for path in crate_paths(text) {
            let segments = path.split("::").map(str::to_owned).collect::<Vec<_>>();
            for end in 1..segments.len() {
                named
                    .entry(segments[..end].to_vec())
                    .or_default()
                    .insert(segments[end].clone());
            }
        }
    }
    named
}

/// The generated package of a native binary that runs the program from the
/// library in `library`: [`app_crate`] says how it is laid out. Its build
/// script's `cfg`s read `features`, the package's, which it enables.
fn bin_crate(
    bin: &super::graph::Bin,
    cargo: &super::manifest::cargo::Cargo,
    library: &Path,
    module_root: &Path,
    features: &rawr_runtime::features::Enabled,
    written: &mut std::collections::HashMap<std::path::PathBuf, Written>,
) -> Result<Dependency, Error> {
    let directory = library.with_file_name("bin");
    let package = cargo.path.parent().unwrap_or(module_root);
    let copies = directory.join("src");
    let mut files = support_package(&directory);
    files.extend([
        (
            directory.join("Cargo.toml"),
            with_support(bin_manifest(cargo, library), &directory),
        ),
        (
            copies.join("main.rs"),
            native_root(bin.root(), package, true, None, &[]),
        ),
    ]);
    // The binary's modules are beside its root, wherever Cargo finds it.
    let module_root = bin.root().path().parent().unwrap_or(module_root);
    for module in bin.modules() {
        let Ok(relative) = module.path().strip_prefix(module_root) else {
            continue;
        };
        files.push((
            copies.join(relative),
            rawr_resolve::project::polyglot::widened(module.text(), false, module.path(), package),
        ));
    }
    files.extend(build_script(cargo, &directory, features)?);
    write_changed(files, written)?;
    Ok(Dependency {
        alias: super::island::BIN.to_owned(),
        package: Some(bin_package(cargo)),
        source: Source::Path(directory),
        features: features.names().map(str::to_owned).collect(),
        default_features: false,
    })
}

/// The files of the island's support package (`island::package`), beside
/// `directory`, a generated package of a crate with marked modules: the
/// same for every crate and every save, so Cargo builds it once (#1808).
fn support_package(directory: &Path) -> Vec<(std::path::PathBuf, String)> {
    let package = directory.with_file_name(super::island::PACKAGE_DIRECTORY);
    super::island::package()
        .into_iter()
        .map(|(path, text)| (package.join(path), text))
        .collect()
}

/// `manifest`, a generated package's beside the support package, with the
/// dependency its island module re-exports the package by.
fn with_support(manifest: String, directory: &Path) -> String {
    let package = directory.with_file_name(super::island::PACKAGE_DIRECTORY);
    let line = format!(
        "{} = {{ package = {:?}, path = {:?} }}\n",
        super::island::PACKAGE_CRATE,
        super::island::PACKAGE_NAME,
        package.display().to_string()
    );
    manifest.replacen(
        "\n[dependencies]\n",
        &format!("\n[dependencies]\n{line}"),
        1,
    )
}

/// Where in a generated package the copy of the build script `script`
/// lives: [`BUILD_DIRECTORY`] holds it and its modules.
fn build_copy(script: &Path) -> Option<std::path::PathBuf> {
    script
        .file_name()
        .map(|name| Path::new(BUILD_DIRECTORY).join(name))
}

/// The directory of a generated package that holds the build script's copy
/// and the copies of its modules, laid out as they are beside the script.
const BUILD_DIRECTORY: &str = "build-script";

/// The package's build script copied into `directory`, the generated
/// package standing in for it (#1136), at [`build_copy`], with the modules
/// it declares copied beside it as they are beside the script, so a `mod`
/// resolves as it does for Cargo (#1143). A module's file is found by
/// Rust's rules (`name.rs` or `name/mod.rs` under its parent's directory);
/// one under `#[path]` is read from where that path names. Paths through
/// a source file and `CARGO_MANIFEST_DIR` are absolute
/// (`polyglot::widened`), and the script's `main` runs as
/// [`BUILD_SCRIPT`] has it: in the package's own directory, with
/// `CARGO_MANIFEST_DIR` naming it, so what it reads at run time is the
/// package's, and with its relative `rerun-if-changed` paths made
/// absolute, so Cargo watches the package's files and runs it again
/// exactly when Cargo's build of the package would. A module a `cfg`
/// leaves out under `features`, the package's on the host Cargo builds
/// the script for, is not copied.
fn build_script(
    cargo: &super::manifest::cargo::Cargo,
    directory: &Path,
    features: &rawr_runtime::features::Enabled,
) -> Result<Vec<(std::path::PathBuf, String)>, Error> {
    let (Some(script), Some(copy)) = (
        cargo.build.as_deref(),
        cargo.build.as_deref().and_then(build_copy),
    ) else {
        return Ok(Vec::new());
    };
    let package = cargo.path.parent().unwrap_or(directory);
    let read = |path: &Path| {
        std::fs::read_to_string(path).map_err(|source| Error::Io {
            operation: "read build script",
            path: path.to_path_buf(),
            source,
        })
    };
    let original = read(script)?;
    let text = rawr_resolve::project::polyglot::widened(&original, false, script, package);
    let text = match rawr_resolve::project::polyglot::main_renamed(&text, "__rawr_package_main") {
        Some(renamed) => format!(
            "{renamed}\n{}",
            BUILD_SCRIPT.replace(
                "\"{package}\"",
                &format!("{:?}", package.display().to_string())
            )
        ),
        None => text,
    };
    let mut files = vec![(directory.join(&copy), text)];
    let here = script.parent().unwrap_or(package);
    let there = directory.join(BUILD_DIRECTORY);
    let mut pending = vec![(Vec::<String>::new(), original)];
    while let Some((modules, text)) = pending.pop() {
        for declaration in rawr_resolve::project::polyglot::declarations(&text, features) {
            if declaration.explicit_path || declaration.disabled {
                continue;
            }
            let mut relative = modules.iter().collect::<std::path::PathBuf>();
            relative.extend(&declaration.path);
            let found = [relative.with_extension("rs"), relative.join("mod.rs")]
                .into_iter()
                .filter(|relative| here.join(relative).is_file())
                .collect::<Vec<_>>();
            // With neither file or both, rustc reports the copy's
            // declaration as it would the script's.
            let [file] = found.as_slice() else {
                continue;
            };
            let path = here.join(file);
            let text = read(&path)?;
            files.push((
                there.join(file),
                rawr_resolve::project::polyglot::widened(&text, false, &path, package),
            ));
            let mut child = modules.clone();
            child.extend(declaration.path);
            pending.push((child, text));
        }
    }
    Ok(files)
}

/// The `main` of a build script's copy: it runs the package's own `main`
/// (renamed `__rawr_package_main`) again as a child, in the package's
/// directory `"{package}"`, and passes on what it prints with each relative
/// `rerun-if-changed` path made absolute against that directory.
const BUILD_SCRIPT: &str = r#"
// Generated by Rawr: the package's build script runs in its own directory.
fn main() -> ::std::process::ExitCode {
    use ::std::io::{BufRead as _, Write as _};
    const PACKAGE: &str = "{package}";
    const CHILD: &str = "__RAWR_PACKAGE_BUILD_SCRIPT";
    if ::std::env::var_os(CHILD).is_some() {
        return ::std::process::Termination::report(__rawr_package_main());
    }
    let mut child = ::std::process::Command::new(::std::env::current_exe().unwrap())
        .current_dir(PACKAGE)
        .env("CARGO_MANIFEST_DIR", PACKAGE)
        .env(CHILD, "1")
        .stdout(::std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let output = ::std::io::BufReader::new(child.stdout.take().unwrap());
    let mut stdout = ::std::io::stdout().lock();
    for line in output.split(b'\n') {
        let line = line.unwrap();
        let text = ::std::str::from_utf8(&line).ok();
        let watched = text.and_then(|text| {
            ["cargo::rerun-if-changed=", "cargo:rerun-if-changed="]
                .into_iter()
                .find_map(|key| Some((key, text.strip_prefix(key)?)))
        });
        match watched {
            Some((key, path)) if ::std::path::Path::new(path).is_relative() => {
                let path = ::std::path::Path::new(PACKAGE).join(path);
                writeln!(stdout, "{key}{}", path.display()).unwrap();
            }
            _ => {
                stdout.write_all(&line).unwrap();
                stdout.write_all(b"\n").unwrap();
            }
        }
    }
    let status = child.wait().unwrap();
    ::std::process::ExitCode::from(status.code().map_or(1, |code| code as u8))
}
"#;

/// The package name of a binary's generated package.
fn bin_package(cargo: &super::manifest::cargo::Cargo) -> String {
    format!("{}-rawr-bin", cargo.package)
}

/// Write each file whose text differs from what it holds, so a file that
/// stays the same is not built again.
/// Each file of the module tree at `from` that isn't Rust source, at its
/// place under `to` beside the copied modules, so a macro that reads one
/// relative to its module reads what the original reads: a crate's macro
/// that expands to `include_str!("shader/vert.wgsl")` in the copy, as
/// wgpu's `include_wgsl!` does. A file is
/// linked where it can be and copied otherwise, and kept while it is as
/// new as the original. Hidden directories, `target` and the copies' own
/// tree are passed over.
fn link_assets(
    from: &Path,
    to: &Path,
    linked: &mut std::collections::HashMap<std::path::PathBuf, (u64, std::time::SystemTime)>,
) -> Result<(), Error> {
    let io = |operation, path: &Path| {
        let path = path.to_path_buf();
        move |source| Error::Io {
            operation,
            path,
            source,
        }
    };
    let mut pending = vec![from.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = std::fs::read_dir(&directory).map_err(io("read directory", &directory))?;
        for entry in entries {
            let entry = entry.map_err(io("read directory", &directory))?;
            let path = entry.path();
            let name = entry.file_name();
            let kind = entry.file_type().map_err(io("read file type", &path))?;
            if kind.is_dir() {
                let passed = name.to_string_lossy().starts_with('.')
                    || name == "target"
                    || to.starts_with(&path);
                if !passed {
                    pending.push(path);
                }
                continue;
            }
            if !kind.is_file() || path.extension().is_some_and(|extension| extension == "rs") {
                continue;
            }
            let Ok(relative) = path.strip_prefix(from) else {
                continue;
            };
            let target = to.join(relative);
            let original = entry.metadata().map_err(io("read metadata", &path))?;
            let seen = original
                .modified()
                .ok()
                .map(|modified| (original.len(), modified));
            // An original as this process last linked it is linked still.
            if seen.is_some() && linked.get(&target) == seen.as_ref() {
                continue;
            }
            let current = std::fs::metadata(&target).ok().is_some_and(|copy| {
                copy.len() == original.len()
                    && copy
                        .modified()
                        .ok()
                        .zip(original.modified().ok())
                        .is_some_and(|(copy, original)| copy >= original)
            });
            if !current {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).map_err(io("create directory", parent))?;
                }
                let _ = std::fs::remove_file(&target);
                if std::fs::hard_link(&path, &target).is_err() {
                    std::fs::copy(&path, &target).map_err(io("copy", &target))?;
                }
            }
            if let Some(seen) = seen {
                linked.insert(target, seen);
            }
        }
    }
    Ok(())
}

/// How many of the shadow crate's files this process read to compare.
static COMPARED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// How many of the shadow crate's files this process read to compare them
/// with what it would write, for `RAWR_VERBOSE`'s account of a save.
#[doc(hidden)]
#[must_use]
pub fn compare_reads() -> usize {
    COMPARED.load(std::sync::atomic::Ordering::Relaxed)
}

fn write_changed(
    files: Vec<(std::path::PathBuf, String)>,
    written: &mut std::collections::HashMap<std::path::PathBuf, Written>,
) -> Result<(), Error> {
    let io = |operation, path: &Path| {
        let path = path.to_path_buf();
        move |source| Error::Io {
            operation,
            path,
            source,
        }
    };
    // The copy at `path` as it is now, holding a text of `digest` and `len`.
    let seen = |path: &Path, digest, len| {
        let metadata = std::fs::metadata(path).ok()?;
        (metadata.len() == len).then_some(())?;
        Some(Written {
            digest,
            len,
            modified: metadata.modified().ok()?,
        })
    };
    for (path, text) in files {
        let digest = digest(&text);
        let len = text.len() as u64;
        // A copy as this process last saw it, by its length and
        // modification time, holds this text when the digests agree: it
        // is neither read nor written.
        if let Some(kept) = written.get(&path)
            && kept.digest == digest
            && seen(&path, digest, len).as_ref() == Some(kept)
        {
            continue;
        }
        COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(io("create directory", parent))?;
            }
            std::fs::write(&path, text).map_err(io("write", &path))?;
        }
        match seen(&path, digest, len) {
            Some(copy) => written.insert(path, copy),
            None => written.remove(&path),
        };
    }
    Ok(())
}

/// A native crate root as the shadow crate's root: its own items public
/// (`polyglot::root_items_public`), so the runner reaches every native
/// module and every root item a marked module may name, `#[path]` and
/// `include_str!` paths absolute, and the island's runtime support at the
/// end. A `forbid(unsafe_code)` becomes `deny`, which the support module's
/// own `allow` can lift for its two calls into the runner. A binary's
/// root (`main`) has the `main` the support runs, and the support
/// registers the makers of the crate's stand-ins and the structs native
/// code holds by their handle, of the marked modules' `shadow` when the
/// crate has any (`island::Shadow::objects`, `handles`).
fn native_root(
    root: &super::graph::RustModule,
    package: &Path,
    main: bool,
    shadow: Option<&super::island::Shadow>,
    instances: &[super::instances::Entry],
) -> String {
    let text = rawr_resolve::project::polyglot::widened(root.text(), false, root.path(), package);
    let public = rawr_resolve::project::polyglot::root_items_public(&text);
    let public = public.replace("#![forbid(unsafe_code)]", "#![deny(unsafe_code)]");
    let (objects, handles) = shadow.map_or((&[][..], &[][..]), |shadow| {
        (&shadow.objects[..], &shadow.handles[..])
    });
    format!(
        "{public}\n{}",
        super::island::support(main, objects, handles, instances)
    )
}

pub(super) fn app_manifest(cargo: &super::manifest::cargo::Cargo, library: &Path) -> String {
    let mut text = manifest_head(
        cargo,
        "the crate without its marked modules",
        &cargo.package,
        &cargo.crate_name,
        library,
    );
    text.push_str(&dependency_table(cargo));
    text
}

/// A native binary's generated manifest: a library of the binary's root,
/// with the package's dependencies and the package's own library in
/// `library`, by its crate name.
fn bin_manifest(cargo: &super::manifest::cargo::Cargo, library: &Path) -> String {
    let mut text = manifest_head(
        cargo,
        "the binary, which runs the program from its library",
        &bin_package(cargo),
        super::island::BIN,
        Path::new("src/main.rs"),
    );
    // The library's features are the ones the runner gives it.
    text.push_str(&format!(
        "{} = {{ package = {:?}, path = {:?}, default-features = false }}\n",
        cargo.crate_name,
        cargo.package,
        library.display().to_string()
    ));
    text.push_str(&dependency_table(cargo));
    text
}

/// A generated manifest up to its `[dependencies]` header: `package`, a
/// library named `library` at `path`, and `cargo`'s version, edition and
/// build script. The library is the package's one target, so a library
/// at `src/main.rs` is not Cargo's binary too (#1135).
fn manifest_head(
    cargo: &super::manifest::cargo::Cargo,
    what: &str,
    package: &str,
    library: &str,
    path: &Path,
) -> String {
    use std::fmt::Write as _;
    let mut text = format!(
        "# Generated by Rawr from {:?}: {what}.\n\
         [package]\nname = {package:?}\nversion = {:?}\n",
        cargo.path.display().to_string(),
        cargo.version.as_deref().unwrap_or("0.0.0"),
    );
    if let Some(edition) = &cargo.edition {
        let _ = writeln!(text, "edition = {edition:?}");
    }
    // The build script's copy ([`build_script`]), if the package has one.
    match cargo.build.as_deref().and_then(build_copy) {
        Some(copy) => {
            let _ = writeln!(text, "build = {:?}", copy.display().to_string());
        }
        None => text.push_str("build = false\n"),
    }
    // Two packages may not link one native library, so only the package's
    // own library says it does.
    if package == cargo.package
        && let Some(links) = &cargo.links
    {
        let _ = writeln!(text, "links = {links}");
    }
    let _ = write!(
        text,
        "autobins = false\npublish = false\n\n[lib]\nname = {library:?}\npath = {:?}\n\n[dependencies]\n",
        path.display().to_string(),
    );
    text
}

/// `cargo`'s dependencies as `[dependencies]` lines, its
/// `[build-dependencies]`, its `[features]` (#1144), then the empty
/// `[workspace]` that keeps a generated package out of any other. A
/// generated package is a path dependency with the features Cargo enabled
/// for the package and no default ones, so it builds with the features
/// `cargo build` gives the package under the command's feature flags.
fn dependency_table(cargo: &super::manifest::cargo::Cargo) -> String {
    let mut text = dependency_lines(&cargo.dependencies);
    if !cargo.build_dependencies.is_empty() {
        text.push_str("\n[build-dependencies]\n");
        text.push_str(&dependency_lines(&cargo.build_dependencies));
    }
    let declared = cargo
        .dependencies
        .iter()
        .chain(&cargo.build_dependencies)
        .collect::<Vec<_>>();
    text.push_str(&cargo.features.manifest(&declared));
    text.push_str("\n[workspace]\n");
    text
}

/// One `key = { .. }` line per dependency, by the key the package's
/// manifest declares it by, which its features name.
fn dependency_lines(dependencies: &[super::manifest::rust::Dependency]) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for dependency in dependencies {
        let mut fields = Vec::new();
        if let Some(package) = &dependency.package {
            fields.push(format!("package = {package:?}"));
        }
        match &dependency.source {
            manifest::rust::Source::Path(path) => {
                fields.push(format!("path = {:?}", path.display().to_string()));
            }
            manifest::rust::Source::Registry { version } => {
                fields.push(format!("version = {version:?}"));
            }
            manifest::rust::Source::Git {
                url,
                reference,
                version,
            } => {
                fields.push(format!("git = {url:?}"));
                if let Some((key, name)) = reference.key_value() {
                    fields.push(format!("{key} = {name:?}"));
                }
                if let Some(version) = version {
                    fields.push(format!("version = {version:?}"));
                }
            }
            // Only a runner's snapshot keeps an unresolved inheritance.
            manifest::rust::Source::Workspace => fields.push("workspace = true".to_owned()),
        }
        if !dependency.features.is_empty() {
            fields.push(format!("features = {:?}", dependency.features));
        }
        if !dependency.default_features {
            fields.push("default-features = false".to_owned());
        }
        if dependency.optional {
            fields.push("optional = true".to_owned());
        }
        let _ = writeln!(text, "{} = {{ {} }}", dependency.key, fields.join(", "));
    }
    text
}

/// A `.rs` module some other `.rs` module declares: a proper prefix of its
/// path is itself a `.rs` module, and not one on the way to a marked module
/// (#1467), whose children's `pub(super)` items marked code sees as rustc
/// lets the marked module's ancestors' descendants see them.
fn declared_by_rust(entry: &super::graph::Package, path: &[rawr_runtime::ImmutableString]) -> bool {
    (1..path.len()).any(|length| {
        let parent = &path[..length];
        !entry.is_bridge(parent)
            && entry
                .rust_modules()
                .iter()
                .any(|other| other.modules() == parent)
    })
}

fn app_library(entry: &super::graph::Package, module_root: &std::path::Path) -> String {
    use std::collections::BTreeMap;
    // The native modules a marked module declares, and the `use`
    // declarations of its that native paths go through (#1932).
    #[derive(Default)]
    struct Node<'a> {
        file: bool,
        /// The program's macros in a file's textual scope, which its
        /// declaration comes after, as rustc has them in scope there.
        macros: &'a [rawr_runtime::ImmutableString],
        uses: Vec<String>,
        children: BTreeMap<String, Node<'a>>,
    }
    let mut root = Node::default();
    for re_export in entry.re_exports() {
        let mut node = &mut root;
        for segment in re_export.modules() {
            node = node.children.entry(segment.to_string()).or_default();
        }
        node.uses.push(re_export.declaration().to_owned());
    }
    for module in entry.rust_modules() {
        let path = module.modules();
        if declared_by_rust(entry, path) {
            continue;
        }
        let mut node = &mut root;
        for segment in path {
            node = node.children.entry(segment.to_string()).or_default();
        }
        node.file = true;
        node.macros = module.macros();
    }
    fn render(node: &Node<'_>, depth: usize, text: &mut String) {
        let indent = "    ".repeat(depth);
        for declaration in &node.uses {
            text.push_str(&format!("{indent}{declaration}"));
        }
        for (name, child) in &node.children {
            for definition in child.macros {
                text.push_str(&format!(
                    "{indent}#[allow(unused_macros)]\n{indent}{definition}\n"
                ));
            }
            if child.file {
                text.push_str(&format!("{indent}pub mod {name};\n"));
            } else {
                text.push_str(&format!("{indent}pub mod {name} {{\n"));
                render(child, depth + 1, text);
                text.push_str(&format!("{indent}}}\n"));
            }
        }
    }
    let mut text = format!(
        "// Generated by Rawr: the .rs modules of {:?} in their module tree.\n\
         #[path = {:?}]\nmod __rawr_src {{\n",
        entry.name(),
        module_root.display().to_string(),
    );
    let uses = std::mem::take(&mut root.uses);
    render(&root, 1, &mut text);
    text.push_str("}\n");
    // The root's own, where the crate's paths start.
    for declaration in uses {
        text.push_str(&declaration);
    }
    // A package with no `.rs` modules re-exports none.
    let names = root.children.keys().cloned().collect::<Vec<_>>();
    if !names.is_empty() {
        text.push_str(&format!("pub use __rawr_src::{{{}}};\n", names.join(", ")));
    }
    text
}

/// A syntactic scan of Rawr source for the Rust paths it names. It needs no
/// parse: comments and string literals are skipped, `use` trees bind local
/// names, and every `a::b` sequence is a path. Imprecision only widens or
/// narrows demand; resolution still decides, and a miss is demanded later.
mod seed {
    #[derive(Clone, Copy, Eq, PartialEq)]
    enum Token<'a> {
        Ident(&'a str),
        Path,
        Star,
        Open,
        Close,
        Comma,
        End,
        Dot,
        Call,
        Colon,
        Other,
    }

    /// What is not code at `index` of `bytes`, as the tokens skip it: a
    /// comment, `None` after it, or a string or character literal, `Some`
    /// after it. Each gives the index after it; `None` when code starts at
    /// `index`.
    fn skipped(bytes: &[u8], mut index: usize) -> Option<(usize, bool)> {
        let byte = bytes[index];
        match byte {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                while index < bytes.len() && bytes[index] != b'\n' {
                    index += 1;
                }
                Some((index, false))
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                let mut depth = 0_usize;
                while index < bytes.len() {
                    if bytes[index..].starts_with(b"/*") {
                        depth += 1;
                        index += 2;
                    } else if bytes[index..].starts_with(b"*/") {
                        depth -= 1;
                        index += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        index += 1;
                    }
                }
                Some((index, false))
            }
            b'"' | b'`' => {
                index += 1;
                while index < bytes.len() && bytes[index] != byte {
                    index += if bytes[index] == b'\\' { 2 } else { 1 };
                }
                Some((index + 1, true))
            }
            b'\'' => {
                // A character literal; nothing else in Rawr opens with `'`.
                index += 1;
                if bytes.get(index) == Some(&b'\\') {
                    index += 1;
                }
                while index < bytes.len() && bytes[index] != b'\'' && bytes[index] != b'\n' {
                    index += 1;
                }
                Some((index + 1, true))
            }
            _ => None,
        }
    }

    /// `text`'s bytes with each comment and literal blanked, at the same
    /// offsets: only code is left to find a path in.
    fn code(text: &str) -> Vec<u8> {
        let mut bytes = text.as_bytes().to_vec();
        let mut index = 0;
        while index < bytes.len() {
            match skipped(&bytes, index) {
                Some((end, _)) => {
                    let end = end.min(bytes.len());
                    bytes[index..end].fill(b' ');
                    index = end;
                }
                None => index += 1,
            }
        }
        bytes
    }

    fn tokens(text: &str) -> Vec<Token<'_>> {
        let bytes = text.as_bytes();
        let mut tokens = Vec::new();
        let mut index = 0;
        while index < bytes.len() {
            if let Some((end, literal)) = skipped(bytes, index) {
                index = end;
                if literal {
                    tokens.push(Token::Other);
                }
                continue;
            }
            let byte = bytes[index];
            match byte {
                b':' if bytes.get(index + 1) == Some(&b':') => {
                    tokens.push(Token::Path);
                    index += 2;
                }
                b':' => {
                    tokens.push(Token::Colon);
                    index += 1;
                }
                b'{' => {
                    tokens.push(Token::Open);
                    index += 1;
                }
                b'*' => {
                    tokens.push(Token::Star);
                    index += 1;
                }
                b'}' => {
                    tokens.push(Token::Close);
                    index += 1;
                }
                b',' => {
                    tokens.push(Token::Comma);
                    index += 1;
                }
                b';' => {
                    tokens.push(Token::End);
                    index += 1;
                }
                b'.' => {
                    tokens.push(Token::Dot);
                    index += 1;
                }
                b'(' => {
                    tokens.push(Token::Call);
                    index += 1;
                }
                _ if byte == b'_' || byte.is_ascii_alphabetic() => {
                    let start = index;
                    while index < bytes.len()
                        && (bytes[index] == b'_' || bytes[index].is_ascii_alphanumeric())
                    {
                        index += 1;
                    }
                    tokens.push(Token::Ident(&text[start..index]));
                }
                _ if byte.is_ascii_whitespace() => index += 1,
                _ => {
                    // Digits run with their suffixes (`1u8`) as one token.
                    if byte.is_ascii_digit() {
                        while index < bytes.len()
                            && (bytes[index] == b'_' || bytes[index].is_ascii_alphanumeric())
                        {
                            index += 1;
                        }
                    } else {
                        index += 1;
                    }
                    tokens.push(Token::Other);
                }
            }
        }
        tokens
    }

    /// Rust's keywords that no path segment is: a `::` after one starts a
    /// path of its own, as `match ::image::load_from_memory(..)` does.
    /// `crate`, `self`, `super` and `Self` start paths, so they aren't here.
    const KEYWORDS: &[&str] = &[
        "as", "async", "await", "break", "const", "continue", "dyn", "else", "enum", "extern",
        "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod", "move", "mut",
        "pub", "ref", "return", "static", "struct", "trait", "true", "type", "unsafe", "use",
        "where", "while", "yield",
    ];

    /// Every name the text writes that its module's scope resolves, as
    /// rustc reads it: each identifier that starts a path, but a keyword,
    /// a path's own start, or one of rawr's own, which start with `__rawr`
    /// or are a binding's argument (`__a0`). A name after `.` or `::` is
    /// its receiver's or its path's, and a name before `:` is a field, an
    /// argument or a parameter, so none of them is the scope's.
    pub(super) fn names(text: &str) -> impl Iterator<Item = &str> {
        let own = |name: &str| {
            name.starts_with("__rawr")
                || name
                    .strip_prefix("__a")
                    .is_some_and(|rest| rest.bytes().all(|byte| byte.is_ascii_digit()))
        };
        let tokens = tokens(text);
        (0..tokens.len()).filter_map(move |at| match tokens[at] {
            Token::Ident(name)
                if !KEYWORDS.contains(&name)
                    && !matches!(name, "crate" | "self" | "super" | "Self")
                    && !own(name)
                    && scoped(&tokens, at) =>
            {
                Some(name)
            }
            _ => None,
        })
    }

    /// Whether the identifier at `at` is one its module's scope resolves:
    /// no `.` or `::` before it, and no `:` after it.
    fn scoped(tokens: &[Token<'_>], at: usize) -> bool {
        let qualified = at
            .checked_sub(1)
            .is_some_and(|before| matches!(tokens[before], Token::Dot | Token::Path));
        !qualified && tokens.get(at + 1) != Some(&Token::Colon)
    }

    /// One `a::b::c` run starting at `index`, and the index after it.
    fn path<'a>(tokens: &[Token<'a>], mut index: usize) -> (Vec<&'a str>, usize) {
        let mut segments = Vec::new();
        while let Some(Token::Ident(name)) = tokens.get(index) {
            segments.push(*name);
            index += 1;
            if !KEYWORDS.contains(name)
                && tokens.get(index) == Some(&Token::Path)
                && matches!(tokens.get(index + 1), Some(Token::Ident(_)))
            {
                index += 1;
            } else {
                break;
            }
        }
        (segments, index)
    }

    /// Every path the text names, `use` bindings expanded. A path with a
    /// leading `::` names a crate, as rustc's does, never a name a `use`
    /// binds: `::image::ColorType` beside `use iced::widget::image;`.
    pub(super) fn paths(text: &str) -> Vec<Vec<String>> {
        let tokens = tokens(text);
        // Each binding's name, its path, and whether that path is global.
        let mut bindings: Vec<(&str, Vec<&str>, bool)> = Vec::new();
        let mut qualified: Vec<(Vec<&str>, bool)> = Vec::new();
        // `mod download;`: a path `download::Progress` names the module,
        // even beside `use download::download;`, a function of the same
        // name in the value namespace.
        let mut modules: Vec<&str> = Vec::new();
        let mut index = 0;
        while index < tokens.len() {
            match tokens[index] {
                Token::Ident("mod") => {
                    if let Some(Token::Ident(name)) = tokens.get(index + 1) {
                        modules.push(name);
                    }
                    index += 2;
                }
                // `extern crate serde as _serde;`: `_serde` names the crate,
                // as a derive's expansion writes it.
                Token::Ident("extern")
                    if tokens.get(index + 1) == Some(&Token::Ident("crate"))
                        && let Some(Token::Ident(name)) = tokens.get(index + 2) =>
                {
                    let mut local = *name;
                    index += 3;
                    if tokens.get(index) == Some(&Token::Ident("as"))
                        && let Some(Token::Ident(alias)) = tokens.get(index + 1)
                    {
                        local = alias;
                        index += 2;
                    }
                    if local != *name {
                        bindings.push((local, vec![*name], true));
                    }
                }
                Token::Ident("use") => {
                    let global = tokens.get(index + 1) == Some(&Token::Path);
                    let start = index + 1 + usize::from(global);
                    if !matches!(tokens.get(start), Some(Token::Ident(_))) {
                        index = start;
                        continue;
                    }
                    let mut tree = Tree {
                        global,
                        bindings: &mut bindings,
                        qualified: &mut qualified,
                    };
                    index = tree.walk(&tokens, start, &[]);
                }
                Token::Ident(_) => {
                    let (segments, next) = path(&tokens, index);
                    index = next;
                    if segments.len() >= 2 {
                        qualified.push((segments, false));
                    }
                }
                // `::parts::Point`, which no `use` binding starts.
                Token::Path if matches!(tokens.get(index + 1), Some(Token::Ident(_))) => {
                    let (segments, next) = path(&tokens, index + 1);
                    index = next;
                    if segments.len() >= 2 {
                        qualified.push((segments, true));
                    }
                }
                _ => index += 1,
            }
        }
        // `<Style as From<Color>>::from`: the member of the type, which a
        // demand of `Style::from` brings from each trait it implements.
        for (ty, member) in qualified_members(text) {
            let mut segments = ty;
            segments.push(member);
            qualified.push((segments, false));
        }
        // A `use` path starts at any name in scope, as rustc resolves it:
        // `use keyboard::key;` beside `use iced::keyboard;`, at module level
        // or in a block, names `iced::keyboard::key`.
        let bindings = bindings
            .iter()
            .map(|(local, full, global)| {
                let full = if *global {
                    full.clone()
                } else {
                    through_bindings(full, &bindings, &modules)
                };
                (*local, full)
            })
            .collect::<Vec<_>>();
        let mut paths = bindings
            .iter()
            .map(|(_, full)| full.iter().map(|segment| (*segment).to_owned()).collect())
            .collect::<Vec<Vec<String>>>();
        // A name two `use`s bind, in Rust's two namespaces, as `badge` of
        // `use m::badge::{self, badge};`: a path through it goes through
        // the module, which a syntactic pass can't tell from the function,
        // so it demands the path through each.
        for (segments, global) in qualified {
            let mut starts = bindings
                .iter()
                .filter(|(local, _)| !global && *local == segments[0] && !modules.contains(local))
                .map(|(_, full)| full.clone())
                .collect::<Vec<_>>();
            if starts.is_empty() {
                starts.push(vec![segments[0]]);
            }
            for mut full in starts {
                full.extend_from_slice(&segments[1..]);
                paths.push(full.into_iter().map(str::to_owned).collect());
            }
        }
        paths
    }

    /// Each path `reexports`, a module's public `use` declarations, names,
    /// through the names the module's own `use` declarations in `scope`
    /// bind, as rustc resolves iced's `pub use crate::core::Code;` after
    /// `use iced_winit::core;` to `iced_winit::core::Code`. `self` starts
    /// at the module, as `crate` does at its crate's root (`root`).
    pub(super) fn reexported(reexports: &str, scope: &str, root: bool) -> Vec<Vec<String>> {
        let tokens = tokens(scope);
        let mut bindings = Vec::new();
        let mut globs = Vec::new();
        let mut index = 0;
        while index < tokens.len() {
            if tokens[index] != Token::Ident("use") {
                index += 1;
                continue;
            }
            let global = tokens.get(index + 1) == Some(&Token::Path);
            let start = index + 1 + usize::from(global);
            if !matches!(tokens.get(start), Some(Token::Ident(_))) {
                index = start;
                continue;
            }
            let mut tree = Tree {
                global,
                bindings: &mut bindings,
                qualified: &mut globs,
            };
            index = tree.walk(&tokens, start, &[]);
        }
        // A path through a name a `use` binds, written from the module, as
        // `self::core::Code`, starts at that name. Any other stays as it
        // is written: `crate::Style` is the crate's own.
        // A binding of the module's own item, as `pub use crate::Style;`,
        // starts at no import.
        let locals = bindings
            .iter()
            .filter(|(local, full, _)| {
                !matches!(full.as_slice(), [start, name] if matches!(*start, "self" | "crate") && name == local)
            })
            .map(|(local, ..)| *local)
            .collect::<Vec<_>>();
        let here = |full: &mut Vec<&str>| {
            if full.len() >= 2
                && (full[0] == "self" || root && full[0] == "crate")
                && locals.contains(&full[1])
            {
                full.remove(0);
            }
        };
        for (_, full, _) in &mut bindings {
            here(full);
        }
        paths(reexports)
            .into_iter()
            .map(|path| {
                let mut full = path.iter().map(String::as_str).collect::<Vec<_>>();
                here(&mut full);
                through_bindings(&full, &bindings, &[])
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            })
            .collect()
    }

    /// Each `<T as Trait>::m` of `text`'s code, as `T`'s path and `m`: the
    /// member a qualified call names of the type. One a comment or a
    /// literal spells is no call.
    fn qualified_members(text: &str) -> Vec<(Vec<&str>, &str)> {
        let code = code(text);
        let bytes = &code[..];
        let word = |at: usize| {
            let end = bytes[at..]
                .iter()
                .position(|byte| !(byte.is_ascii_alphanumeric() || *byte == b'_'))
                .map_or(bytes.len(), |length| at + length);
            (&text[at..end], end)
        };
        let mut found = Vec::new();
        let opens = bytes
            .iter()
            .enumerate()
            .filter(|(_, byte)| **byte == b'<')
            .map(|(open, _)| open);
        for open in opens {
            let mut at = open + 1;
            let mut ty = Vec::new();
            while at < bytes.len() && (bytes[at].is_ascii_alphabetic() || bytes[at] == b'_') {
                let (segment, end) = word(at);
                ty.push(segment);
                at = end;
                if bytes[at..].starts_with(b"::") {
                    at += 2;
                } else {
                    break;
                }
            }
            // The type's own arguments, as `<Point<f32> as Default>::default`
            // writes them: its member is the generic type's.
            if !ty.is_empty() && bytes[at..].starts_with(b"<") {
                let mut inner = 0_usize;
                while at < bytes.len() {
                    match bytes[at] {
                        b'<' => inner += 1,
                        b'>' if bytes[at - 1] != b'-' => inner -= 1,
                        _ => {}
                    }
                    at += 1;
                    if inner == 0 {
                        break;
                    }
                }
            }
            if ty.is_empty() || !bytes[at..].starts_with(b" as ") {
                continue;
            }
            let mut depth = 1_usize;
            while at < bytes.len() && depth > 0 {
                match bytes[at] {
                    b'<' => depth += 1,
                    b'>' if bytes[at - 1] != b'-' => depth -= 1,
                    _ => {}
                }
                at += 1;
            }
            if depth == 0
                && bytes[at..].starts_with(b"::")
                && bytes
                    .get(at + 2)
                    .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
            {
                found.push((ty, word(at + 2).0));
            }
        }
        found
    }

    /// What one `use` item binds and demands, as its tree is walked.
    struct Tree<'t, 'a> {
        /// Whether the item starts with `::`.
        global: bool,
        /// Each binding's name, its path, and whether that path is global.
        bindings: &'t mut Vec<(&'a str, Vec<&'a str>, bool)>,
        /// Each glob's module, with `*` as its last segment.
        qualified: &'t mut Vec<(Vec<&'a str>, bool)>,
    }

    impl<'a> Tree<'_, 'a> {
        /// The use tree at `index` below `prefix`, as Rust nests it: a
        /// path, then a binding (`as` an alias, or `self` binding the
        /// prefix), a glob, or a group of trees of their own, as in
        /// `use a::{b, c::{self, d}, e::*};`. Returns the index after it.
        fn walk(&mut self, tokens: &[Token<'a>], index: usize, prefix: &[&'a str]) -> usize {
            let (segments, mut index) = path(tokens, index);
            let mut full = prefix.to_vec();
            full.extend(segments);
            match (tokens.get(index), tokens.get(index + 1)) {
                (Some(Token::Path), Some(Token::Star)) => {
                    self.glob(full);
                    index + 2
                }
                (Some(Token::Path), Some(Token::Open)) => {
                    index += 2;
                    loop {
                        match tokens.get(index) {
                            Some(Token::Ident(_)) => index = self.walk(tokens, index, &full),
                            Some(Token::Star) => {
                                self.glob(full.clone());
                                index += 1;
                            }
                            Some(Token::Comma) => index += 1,
                            Some(Token::Close) => return index + 1,
                            _ => return index,
                        }
                    }
                }
                _ => {
                    if full.last() == Some(&"self") {
                        full.pop();
                    }
                    let Some(mut local) = full.last().copied() else {
                        return index;
                    };
                    if tokens.get(index) == Some(&Token::Ident("as"))
                        && let Some(Token::Ident(alias)) = tokens.get(index + 1)
                    {
                        local = alias;
                        index += 2;
                    }
                    self.bindings.push((local, full, self.global));
                    index
                }
            }
        }

        /// A glob of the module `full`, which demands its every public name.
        fn glob(&mut self, mut full: Vec<&'a str>) {
            if !full.is_empty() {
                full.push("*");
                self.qualified.push((full, self.global));
            }
        }
    }

    /// `full` with its first segment, while another `use` binds it, written
    /// as that binding's path: `iced::keyboard::key` for `keyboard::key`
    /// after `use iced::keyboard;`. A `mod` of that name is the module, and a
    /// binding's own name (`use serde::serde;`) is the crate's. A global
    /// binding's path starts at its crate, so the expansion ends there.
    fn through_bindings<'a>(
        full: &[&'a str],
        bindings: &[(&'a str, Vec<&'a str>, bool)],
        modules: &[&'a str],
    ) -> Vec<&'a str> {
        let mut full = full.to_vec();
        // Each step expands through a binding not taken yet, so a cycle of
        // imports ends.
        let mut taken = vec![false; bindings.len()];
        while full.len() >= 2
            && !modules.contains(&full[0])
            && let Some(index) = (0..bindings.len()).rev().find(|&index| {
                let (local, path, _) = &bindings[index];
                !taken[index] && *local == full[0] && path.as_slice() != full.as_slice()
            })
        {
            taken[index] = true;
            let (_, path, global) = &bindings[index];
            if path[0] == full[0] {
                break;
            }
            full.splice(..1, path.iter().copied());
            if *global {
                break;
            }
        }
        full
    }

    #[cfg(test)]
    mod tests {
        fn joined(text: &str) -> Vec<String> {
            let mut paths = super::paths(text)
                .into_iter()
                .map(|path| path.join("::"))
                .collect::<Vec<_>>();
            paths.sort();
            paths.dedup();
            paths
        }

        /// A group's member may be a path, a group or a glob of its own,
        /// and each binds below the group's prefix, so a type a nested
        /// member binds is demanded with the paths through it.
        #[test]
        fn seed_expands_paths_and_groups_nested_in_a_group() {
            let text = "use outer::inner;\n\
                use inner::{events::{Loop, Flow as F}, keys::{self, State}, all::*};\n\
                use ::outer::{deep::Item};\n\
                fn main() { let _ = Loop::new(); F::Wait; keys::Code; }\n";
            assert_eq!(
                joined(text),
                [
                    "outer::deep::Item",
                    "outer::inner",
                    "outer::inner::all::*",
                    "outer::inner::events::Flow",
                    "outer::inner::events::Flow::Wait",
                    "outer::inner::events::Loop",
                    "outer::inner::events::Loop::new",
                    "outer::inner::keys",
                    "outer::inner::keys::Code",
                    "outer::inner::keys::State",
                ]
            );
        }

        /// A re-export through a name the module's own `use` binds starts
        /// at that `use`'s path, by `self` anywhere and by `crate` at a
        /// crate's root, as rustc resolves iced's `pub use
        /// crate::core::Code;` after `use iced_winit::core;`. A path to the
        /// crate's own item stays as written.
        #[test]
        fn a_reexport_through_a_modules_own_import_starts_at_its_path() {
            let reexports = "pub use crate::core::{Code, Color};\npub use self::core::keyboard;\n\
                pub use crate::Style;\n";
            let scope = format!("use iced_winit::core;\n{reexports}");
            let joined = |root| {
                super::reexported(reexports, &scope, root)
                    .into_iter()
                    .map(|path| path.join("::"))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                joined(true),
                [
                    "iced_winit::core::Code",
                    "iced_winit::core::Color",
                    "iced_winit::core::keyboard",
                    "crate::Style",
                ]
            );
            assert_eq!(
                joined(false),
                [
                    "crate::core::Code",
                    "crate::core::Color",
                    "iced_winit::core::keyboard",
                    "crate::Style",
                ]
            );
        }

        #[test]
        fn seed_keeps_a_module_path_beside_a_function_of_its_name() {
            let text = "mod download;\nuse download::download;\n\
                enum Update { Downloading(download::Progress) }\n";
            assert_eq!(joined(text), ["download::Progress", "download::download"]);
        }

        /// iced's todos: a block's `use keyboard::key;` starts at the
        /// module's `use iced::keyboard;`, and `key::Named::Tab` through
        /// both (#1044).
        #[test]
        fn seed_starts_a_use_at_another_use_binding() {
            let text = "use iced::keyboard;\n\
                fn subscription() { use keyboard::key; use key::{Named}; \
                let _ = key::Named::Tab; Named::Enter; }\n";
            assert_eq!(
                joined(text),
                [
                    "iced::keyboard",
                    "iced::keyboard::key",
                    "iced::keyboard::key::Named",
                    "iced::keyboard::key::Named::Enter",
                    "iced::keyboard::key::Named::Tab",
                ]
            );
        }

        #[test]
        fn seed_expands_use_bindings_and_skips_comments_and_strings() {
            let text = "use iced::widget::{self, button as b, Column};\n\
                use iced::Element;\n\
                use iced::advanced::*;\n\
                // iced::commented::Out\n\
                /* iced::block::Out */\n\
                fn view() -> Element { let s = \"iced::quoted::Out\"; \
                widget::text::Style::default(); b(1u8); Column::new(); iced::Color::BLACK }\n";
            assert_eq!(
                joined(text),
                [
                    "iced::Color::BLACK",
                    "iced::Element",
                    "iced::advanced::*",
                    "iced::widget",
                    "iced::widget::Column",
                    "iced::widget::Column::new",
                    "iced::widget::button",
                    "iced::widget::text::Style::default",
                ]
            );
        }

        /// iced's screenshot: a leading `::` names the crate `image`, beside
        /// the `image` that `use iced::widget::image;` binds, and a path
        /// through `use ::image as img;` starts at the crate (#1706).
        #[test]
        fn seed_starts_a_global_path_at_its_crate() {
            let text = "use iced::widget::image;\n\
                use ::image as img;\n\
                use ::image::ColorType;\n\
                use img::Rgba;\n\
                fn save() { img::save_buffer(); image::Handle::from_bytes(); \
                ::image::open(); ColorType::Rgba8; }\n";
            assert_eq!(
                joined(text),
                [
                    "iced::widget::image",
                    "iced::widget::image::Handle::from_bytes",
                    "image",
                    "image::ColorType",
                    "image::ColorType::Rgba8",
                    "image::Rgba",
                    "image::open",
                    "image::save_buffer",
                ]
            );
        }

        /// The seed names the member a qualified call `<T as Trait>::m`
        /// calls, through `T`'s binding, as a demand of `T::m` brings it.
        #[test]
        fn seed_names_a_qualified_calls_member_of_its_type() {
            let text = "use iced::core::Color;\n\
                fn bind(a: Color) -> Style { <Style as From<Color>>::from(a) }\n\
                fn deref(a: &Color) { let _ = <Color as std::ops::Deref>::deref(a); }\n";
            let joined = joined(text);
            assert!(
                joined.iter().any(|path| path == "Style::from"),
                "{joined:?}"
            );
            assert!(
                joined.iter().any(|path| path == "iced::core::Color::deref"),
                "{joined:?}"
            );
        }

        /// Only code names a qualified call's member: one a comment or a
        /// string spells is no call, and gives the seed no path.
        #[test]
        fn seed_names_no_qualified_call_a_comment_or_a_string_spells() {
            let text = "// <fake::Commented as Default>::default()\n\
                /* <fake::Blocked as Default>::default() */\n\
                fn shown() -> &'static str { \"<fake::Quoted as Default>::default()\" }\n\
                fn real() -> shapes::Point { <shapes::Point as Default>::default() }\n";
            let joined = joined(text);
            assert!(
                joined.iter().any(|path| path == "shapes::Point::default"),
                "{joined:?}"
            );
            assert!(
                !joined.iter().any(|path| path.starts_with("fake::")),
                "{joined:?}"
            );
        }

        /// A qualified call on a generic type at its arguments names the
        /// type's member too, as a prepared derive's `<Point<f32> as
        /// Default>::default()` does: the classification holds the member
        /// from the start, where the check missed it and demanded it a
        /// round later.
        #[test]
        fn seed_names_a_qualified_calls_member_of_a_generic_type_at_its_arguments() {
            let text = "fn bind() -> shapes::Point<f32> \
                { <shapes::Point<f32> as Default>::default() }\n\
                fn pair() -> Pair<Vec<u8>, u8> { <Pair<Vec<u8>, u8> as Default>::default() }\n";
            let joined = joined(text);
            for member in ["shapes::Point::default", "Pair::default"] {
                assert!(joined.iter().any(|path| path == member), "{joined:?}");
            }
        }

        /// iced's gallery: `match ::image::load_from_memory(..)`, a global
        /// path after a keyword, which no path continues through (#1935).
        #[test]
        fn seed_starts_a_global_path_after_a_keyword() {
            let text = "use iced::widget::image;\n\
                fn decode() { let _ = || match ::image::load_from_memory(b) { _ => () }; \
                return &mut ::image::RgbaImage::new(1, 1); }\n";
            assert_eq!(
                joined(text),
                [
                    "iced::widget::image",
                    "image::RgbaImage::new",
                    "image::load_from_memory",
                ]
            );
        }

        /// A prepared module's demand names each item its bindings write
        /// below its globs, never a keyword or a path's own start.
        #[test]
        fn seed_names_each_path_start_but_keywords() {
            let text = "fn __rawr_bind_0(a: &Shaper, __a1: u8) -> Option<Plan> { crate::Shaper::plan(a.len()) }\n";
            assert_eq!(
                super::names(text).collect::<Vec<_>>(),
                ["Shaper", "u8", "Option", "Plan", "a"]
            );
        }
    }
}

/// The dependencies `config` declares, as a [`Layout`] names them.
fn dependencies(config: &Config) -> Result<Vec<Dependency>, Error> {
    let mut dependencies = Vec::new();
    for configured in &config.dependencies {
        let source = match &configured.source {
            manifest::rust::Source::Path(path) => Source::Path(path.clone()),
            manifest::rust::Source::Registry { version } => Source::Registry {
                version: version.clone(),
            },
            manifest::rust::Source::Git {
                url,
                reference,
                version,
            } => Source::Git {
                url: url.clone(),
                reference: match reference {
                    manifest::rust::GitReference::Branch(name) => Reference::Branch(name.clone()),
                    manifest::rust::GitReference::Tag(name) => Reference::Tag(name.clone()),
                    manifest::rust::GitReference::Rev(name) => Reference::Rev(name.clone()),
                    manifest::rust::GitReference::DefaultBranch => Reference::DefaultBranch,
                },
                version: version.clone(),
            },
            manifest::rust::Source::Workspace => {
                return Err(Error::WorkspaceInheritance {
                    alias: configured.alias.to_string(),
                });
            }
        };
        dependencies.push(Dependency {
            alias: configured.alias.to_string(),
            package: configured.package.clone(),
            source,
            features: configured.features.to_vec(),
            default_features: configured.default_features,
        });
    }
    Ok(dependencies)
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    /// A prepared impl member's type is named as the module's own `use`
    /// declarations name it, so a type it imports is demanded where it is
    /// declared, and one of its own stays a name the module's globs give.
    #[test]
    fn a_prepared_members_type_is_named_through_the_modules_uses() {
        let demand = super::CrateModuleDemand::of(
            "",
            std::iter::empty(),
            &["iced_core", "size"],
            vec!["Vector::from".to_owned(), "Size::add".to_owned()],
            ("", "use crate::Vector;\n"),
            false,
        );
        assert_eq!(&*demand.members, ["crate::Vector::from", "Size::add"]);
    }

    /// A seed that takes an earlier seed's scans is the seed a fresh scan
    /// gives, after one source changed and another kept its text: the
    /// unchanged source's scan is the one kept, the changed one's is new.
    #[test]
    fn a_seed_from_kept_scans_is_the_fresh_seed_and_rescans_only_what_changed() {
        let root = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!(
                "rawr-seed-scans-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        std::fs::create_dir_all(root.join("src")).unwrap();
        let write = |file: &str, text: &str| std::fs::write(root.join(file), text).unwrap();
        write(
            "Cargo.toml",
            "[package]\nname = \"scans\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[workspace]\n",
        );
        write("src/main.rs", "// rawr\nmod model;\nmod view;\nmod other;\n\npub fn main() -> i64 {\n    view::total()\n}\n");
        write("src/model.rs", "pub struct Thing;\nimpl Thing {\n    pub fn new() -> Self { Thing }\n    pub fn other() -> Self { Thing }\n}\n");
        write("src/view.rs", "// rawr\nuse crate::model::Thing;\n\npub fn total() -> i64 {\n    let _ = Thing::new();\n    1\n}\n");
        write(
            "src/other.rs",
            "// rawr\npub fn more() -> i64 {\n    2\n}\n",
        );
        let load = || {
            let mut answers = rawr_resolve::project::cargo::Answers::new();
            let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
            crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap()
        };
        let source = |graph: &crate::Graph, name: &str| {
            let source = graph
                .sources()
                .iter()
                .find(|source| source.path().ends_with(name))
                .unwrap();
            (
                source.path().to_path_buf(),
                Box::<[_]>::from(source.modules()),
            )
        };
        let mut scans = super::Scans::default();
        let graph = load();
        assert_eq!(
            graph.rust_demand_seed_scanned(&mut scans),
            graph.rust_demand_seed()
        );
        assert!(!graph.rust_demand_seed().is_empty());
        let (view, view_modules) = source(&graph, "src/view.rs");
        let (other, other_modules) = source(&graph, "src/other.rs");
        let view_paths = std::rc::Rc::clone(scans.paths_of(&view, &view_modules).unwrap());
        let other_paths = std::rc::Rc::clone(scans.paths_of(&other, &other_modules).unwrap());

        write("src/view.rs", "// rawr\nuse crate::model::Thing;\n\npub fn total() -> i64 {\n    let _ = Thing::other();\n    1\n}\n");
        let graph = load();
        assert_eq!(
            graph.rust_demand_seed_scanned(&mut scans),
            graph.rust_demand_seed()
        );
        assert!(std::rc::Rc::ptr_eq(
            scans.paths_of(&other, &other_modules).unwrap(),
            &other_paths
        ));
        assert!(!std::rc::Rc::ptr_eq(
            scans.paths_of(&view, &view_modules).unwrap(),
            &view_paths
        ));
    }

    use crate::manifest::cargo::Cargo;

    fn cargo(path: &Path, text: &str) -> Cargo {
        Cargo::parse(
            path.to_path_buf(),
            text.to_owned(),
            path.parent().unwrap(),
            None,
        )
        .unwrap()
        .unwrap()
    }

    /// A generated manifest declares each dependency by the package's own
    /// key, an optional one optional, and the package's `[features]` as
    /// written, less a value naming the attribute crate it leaves out
    /// (#1144). A binary's has them too.
    #[test]
    fn a_generated_manifest_has_the_package_s_features_and_optional_dependencies() {
        let cargo = cargo(
            Path::new("/app/Cargo.toml"),
            r#"
[package]
name = "app"
version = "0.1.0"

[dependencies]
tracing-subscriber = { version = "0.3", optional = true }
rawr-macros = { version = "0.3", optional = true }

[features]
default = ["logs"]
logs = ["dep:tracing-subscriber", "tracing-subscriber/fmt"]
preview = ["dep:rawr-macros"]
"#,
        );
        let expected = "tracing-subscriber = { package = \"tracing-subscriber\", \
            version = \"0.3\", optional = true }\n\n[features]\n\
            \"default\" = [\"logs\"]\n\
            \"logs\" = [\"dep:tracing-subscriber\", \"tracing-subscriber/fmt\"]\n\
            \"preview\" = []\n\n[workspace]\n";
        let library = super::app_manifest(&cargo, Path::new("lib.rs"));
        assert!(library.ends_with(expected), "{library}");
        let bin = super::bin_manifest(&cargo, Path::new("/app/target/rawr/crate"));
        assert!(bin.ends_with(expected), "{bin}");
        assert!(library.contains("build = false\n"), "{library}");
    }

    /// A called crate that made its last stop with no rows gets an empty
    /// cell, so a later process names it found and never stops for it; one
    /// with a stop left gets none (D1135.2).
    #[test]
    fn a_crate_without_rows_after_its_last_stop_gets_an_empty_cell() {
        let root = std::env::temp_dir().join(format!("rawr-calls-cells-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let called = |name: &str| super::Called {
            directory: root.join(name),
            id: None,
            file: root.join("cells").join(format!("{name}.calls")),
        };
        let copies = super::Copies {
            called: vec![called("stopped"), called("waiting")],
            ..super::Copies::default()
        };
        {
            let mut stops = super::CALLS_STOPS.lock().unwrap();
            stops.insert(root.join("stopped"), super::CALLS_STOPS_PER_CRATE);
            stops.insert(root.join("waiting"), 1);
        }
        assert_eq!(copies.keep_calls(&[]).unwrap(), 1);
        let cells = root.join("cells");
        assert_eq!(
            std::fs::read_to_string(cells.join("stopped.calls")).unwrap(),
            ""
        );
        assert!(!cells.join("waiting.calls").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A build script's `mod` declarations resolve beside the script, as
    /// for Cargo: its copy has each module's copy beside it, and a
    /// module's own modules under its directory (#1143).
    #[test]
    fn a_build_script_s_modules_are_copied_beside_its_copy() {
        let root = std::env::temp_dir().join(format!("rawr-build-modules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let package = root.join("app");
        let write = |path: &str, text: &str| {
            let path = package.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            "tools/build.rs",
            "mod icons;\n#[cfg(test)]\nmod tests;\nfn main() {}\n",
        );
        write("tools/icons.rs", "mod names;\nmod list { mod inner; }\n");
        write(
            "tools/icons/names.rs",
            "pub const N: &str = include_str!(\"n.txt\");\n",
        );
        write("tools/icons/list/inner.rs", "\n");
        let cargo = cargo(
            &package.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\nbuild = \"tools/build.rs\"\n",
        );
        let directory = root.join("generated");
        let mut files = super::build_script(
            &cargo,
            &directory,
            &rawr_runtime::features::Enabled::default(),
        )
        .unwrap();
        files.sort();
        let copies = files
            .iter()
            .map(|(path, _)| path.strip_prefix(&directory).unwrap().to_path_buf())
            .collect::<Vec<_>>();
        assert_eq!(
            copies,
            [
                "build-script/build.rs",
                "build-script/icons/list/inner.rs",
                "build-script/icons/names.rs",
                "build-script/icons.rs",
            ]
            .map(PathBuf::from)
        );
        assert!(
            files[2].1.contains(&format!(
                "include_str!(\"{}\")",
                package.join("tools/icons/n.txt").display()
            )),
            "{}",
            files[2].1
        );
        let generated = super::app_manifest(&cargo, Path::new("lib.rs"));
        assert!(
            generated.contains("build = \"build-script/build.rs\"\n"),
            "{generated}"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A module tree's other files are beside the copied modules, as a
    /// crate macro's `include_str!` in a copy reads them (#314), and an
    /// edited one is taken again; Rust sources, hidden directories and
    /// `target` are not.
    #[test]
    fn a_module_tree_s_other_files_are_beside_the_copies() {
        let root = std::env::temp_dir().join(format!("rawr-assets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let source = root.join("src");
        let write = |path: &str, text: &str| {
            let path = source.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write("scene.rs", "fn f() {}\n");
        write("shader/vert.wgsl", "vertex\n");
        write(".git/HEAD", "ref\n");
        write("target/out.txt", "built\n");
        let copies = root.join("generated/src");
        let mut linked = std::collections::HashMap::new();
        super::link_assets(&source, &copies, &mut linked).unwrap();
        let read = |path: &str| std::fs::read_to_string(copies.join(path)).ok();
        assert_eq!(read("shader/vert.wgsl").as_deref(), Some("vertex\n"));
        assert_eq!(read("scene.rs"), None);
        assert_eq!(read(".git/HEAD"), None);
        assert_eq!(read("target/out.txt"), None);
        std::fs::remove_file(source.join("shader/vert.wgsl")).unwrap();
        write("shader/vert.wgsl", "edited vertex\n");
        super::link_assets(&source, &copies, &mut linked).unwrap();
        assert_eq!(read("shader/vert.wgsl").as_deref(), Some("edited vertex\n"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A copy written once holds its text for the next round, which writes
    /// it again when its text changes, and when anything else changed the
    /// file or removed it since (#1849).
    #[test]
    fn a_kept_copy_is_written_again_when_its_text_or_its_file_changed() {
        let root = std::env::temp_dir().join(format!("rawr-copies-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let path = root.join("src/lib.rs");
        let read = || std::fs::read_to_string(&path).ok();
        let mut written = std::collections::HashMap::new();
        let mut write = |text: &str| {
            super::write_changed(vec![(path.clone(), text.to_owned())], &mut written).unwrap();
        };
        write("pub fn a() {}\n");
        assert_eq!(read().as_deref(), Some("pub fn a() {}\n"));
        write("pub fn b() {}\n");
        assert_eq!(read().as_deref(), Some("pub fn b() {}\n"));
        std::fs::write(&path, "pub fn other() {}\n").unwrap();
        write("pub fn b() {}\n");
        assert_eq!(read().as_deref(), Some("pub fn b() {}\n"));
        std::fs::remove_file(&path).unwrap();
        write("pub fn b() {}\n");
        assert_eq!(read().as_deref(), Some("pub fn b() {}\n"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A native module a marked one declares sees the program's macros
    /// its marked ancestors define before the `mod` items on the way to
    /// it, as rustc's textual scope has them, and none defined after
    /// (#2515): the generated library defines them before its declaration.
    #[test]
    fn a_native_module_sees_the_macros_defined_before_its_mod() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/graph-tests")
            .join(format!("native-macros-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src/a")).unwrap();
        let files = [
            (
                "Cargo.toml",
                "[package]\nname = \"scope\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
            ),
            (
                "src/main.rs",
                "// rawr\nmod early;\nmacro_rules! one { () => { 1 }; }\nmod a;\n\
                 macro_rules! late { () => { 3 }; }\n\
                 fn main() { println!(\"{} {}\", a::b::two(), early::zero()); }\n",
            ),
            ("src/early.rs", "pub fn zero() -> i32 { 0 }\n"),
            (
                "src/a.rs",
                "// rawr\nmacro_rules! two { () => { one!() + one!() }; }\npub mod b;\n",
            ),
            ("src/a/b.rs", "pub fn two() -> i32 { two!() }\n"),
        ];
        for (path, text) in files {
            std::fs::write(root.join(path), text).unwrap();
        }
        let mut answers = rawr_resolve::project::cargo::Answers::new();
        let target = rawr_resolve::project::Target::discover(&root, &mut answers).unwrap();
        let graph =
            crate::Graph::load(&rawr_runtime::Engine::new(), &target, &mut answers).unwrap();
        let library = super::app_library(graph.entry_package(), Path::new("/src"));
        let one = library
            .find("macro_rules! one")
            .unwrap_or_else(|| panic!("{library}"));
        let two = library
            .find("macro_rules! two")
            .unwrap_or_else(|| panic!("{library}"));
        let b = library
            .find("pub mod b;")
            .unwrap_or_else(|| panic!("{library}"));
        assert!(one < two && two < b, "{library}");
        // `early` is declared before any, and `late` defined after `a`.
        assert_eq!(library.matches("macro_rules!").count(), 2, "{library}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
