//! A runner's kept load (D1152.1, D1152.2): the program's own sources as
//! its last load left them, which the next load of a save patches where
//! the save changed only the texts of some of them, rather than loading
//! every source of the snapshot again. What runs from source joins the
//! patched program as it joins a fresh load's, so the graph a patched load
//! makes is the one a fresh load of the same snapshot makes.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rawr_runtime::{diagnostic, item, macro_rules, Engine, ImmutableString};

#[cfg(test)]
pub(crate) use super::listed::found_count;
use super::{error, project, source, Builder, Graph, Id, Loaded, Package, Unit};
use crate::Error;

/// A load's state once the entry package's own sources are loaded, before
/// any crate module joins it.
#[derive(Clone)]
struct Program {
    entry_package: Id,
    packages: Vec<Package>,
    sources: Vec<source::Source>,
    units: Vec<Unit>,
    evidence: Vec<diagnostic::Source>,
    module_targets: BTreeMap<PathBuf, error::Label>,
    module_directories: BTreeMap<PathBuf, PathBuf>,
    expanded: BTreeMap<(source::Id, rawr_runtime::Span), rawr_resolve::derive::Loaded>,
    #[cfg(feature = "rust-import")]
    stale: Vec<rawr_import_vocabulary::expand::Item>,
    #[cfg(feature = "rust-import")]
    named: rawr_import_vocabulary::expand::kept::Named,
    modules: BTreeMap<source::Id, Loaded>,
}

/// A runner's last load of its snapshot: the snapshot, and the program's
/// own sources as it loaded them, which read nothing of what the runner
/// carries (D1165.1): only the crate modules' load does. Only a load makes
/// one.
pub(crate) struct Kept {
    snapshot: crate::snapshot::Snapshot,
    program: Program,
    /// The crate modules the load opened, which the next load reuses when
    /// it patches the program and what they were found from holds.
    listed: Option<super::listed::Listed>,
}

/// What a load lends a kept load: the engine, the parse cells, Cargo's
/// answers and what the runner carries.
pub(crate) struct Lent<'a> {
    pub(crate) engine: &'a Engine,
    pub(crate) cells: &'a crate::Cells,
    pub(crate) answers: &'a mut project::cargo::Answers,
    pub(crate) carried: &'a crate::crate_source::Carried,
    /// The carrier of the running build the load is for, when it is a
    /// runner's (D1187.5).
    pub(crate) carrier: Option<&'a rawr_import_model::runner::manifest::Carrier>,
}

impl Kept {
    /// The graph of `snapshot`, and the load kept for the next: `previous`
    /// patched where `snapshot` changes only the texts of the program's
    /// own sources and leaves each one's modules and macros as they were,
    /// else a load of the whole snapshot, each source whose text a cell
    /// holds read from it, the rest parsed.
    pub(crate) fn load(
        previous: Option<&Self>,
        snapshot: &crate::snapshot::Snapshot,
        lent: Lent<'_>,
    ) -> Result<(Graph, Self), Error> {
        let patched =
            previous.and_then(|previous| previous.patched(snapshot, lent.engine, lent.cells));
        let mut builder = Builder::from_snapshot(lent.engine, snapshot, lent.answers);
        builder.cells = Some(lent.cells);
        #[cfg(not(target_arch = "wasm32"))]
        {
            builder.carried = Some(lent.carried);
            builder.carrier = lent.carrier;
        }
        #[cfg(target_arch = "wasm32")]
        let _ = (lent.carried, lent.carrier);
        // A patched program keeps its manifests, its lockfile and every
        // other source of the snapshot, so the last load's crate modules
        // hold while what they were found from does (`listed`).
        let (program, listed) = match patched {
            Some(program) => {
                program.clone().resume(&mut builder);
                (
                    program,
                    previous.and_then(|previous| previous.listed.as_ref()),
                )
            }
            None => {
                let entry_package = builder.load_snapshot_program()?;
                (Program::of(&builder, entry_package), None)
            }
        };
        let (graph, listed) = builder.finish_listed(program.entry_package, listed)?;
        Ok((
            graph,
            Self {
                snapshot: snapshot.clone(),
                program,
                listed,
            },
        ))
    }

    /// Whether the next load of `snapshot` patches this one.
    #[cfg(test)]
    pub(crate) fn patches(&self, snapshot: &crate::snapshot::Snapshot, engine: &Engine) -> bool {
        self.patched(snapshot, engine, &crate::Cells::in_memory())
            .is_some()
    }

    /// The program's sources as `snapshot` holds them, when it changes
    /// only the texts of program sources this load kept and each changed
    /// source keeps its modules, their attributes and the macros before
    /// them, and names no crate derive; `None` when the snapshot needs a
    /// load of its own.
    fn patched(
        &self,
        snapshot: &crate::snapshot::Snapshot,
        engine: &Engine,
        cells: &crate::Cells,
    ) -> Option<Program> {
        if self.snapshot.entry() != snapshot.entry()
            || self.snapshot.features() != snapshot.features()
        {
            return None;
        }
        let package = &self.program.packages[self.program.entry_package.index()];
        if package.native_root.is_some()
            || package.bin.is_some()
            || !package.rust_modules.is_empty()
        {
            return None;
        }
        let mut program = self.program.clone();
        for (path, text) in changed(&self.snapshot, snapshot)? {
            let top = program.sources.iter().find(|source| {
                source.path() == path
                    && program
                        .modules
                        .get(&source.id())
                        .is_some_and(|loaded| loaded.key == path)
            });
            match top {
                // A script's manifest is its root's frontmatter.
                Some(top) if package.script && top.id() == package.source => return None,
                Some(top) => {
                    let id = top.id();
                    program.retext(engine, cells, id, text.to_owned())?;
                }
                // A file the program's own load reads that is no program
                // source of it: a manifest, a native or expansion source,
                // or a module file.
                None if loaded_by_program(path)
                    || program.sources.iter().any(|source| source.path() == path) =>
                {
                    return None;
                }
                // What only the crate modules' load reads, as the records
                // of what runs from source: it runs again.
                None => {}
            }
        }
        Some(program)
    }
}

/// Whether the load of a program's own sources may read the file at
/// `path`: a Rust source, a manifest or a lockfile.
fn loaded_by_program(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension == "rs" || extension == "toml" || extension == "lock")
}

/// Each file whose text `after` changes from `before`'s, with its new
/// text; `None` when `after` adds or removes a file, which may change
/// which file a module is.
fn changed<'a>(
    before: &crate::snapshot::Snapshot,
    after: &'a crate::snapshot::Snapshot,
) -> Option<Vec<(&'a Path, &'a str)>> {
    let (before, after) = (before.files(), after.files());
    if before.len() != after.len() {
        return None;
    }
    let mut changed = Vec::new();
    for ((left, old), (right, new)) in before.iter().zip(after) {
        if left != right {
            return None;
        }
        if old != new {
            changed.push((right.as_path(), &**new));
        }
    }
    Some(changed)
}

/// One `mod` item of a module source as a load follows it: its segment,
/// whether it is inline, its attributes as written, and the macros the
/// source defines before it, which the module inherits.
#[derive(PartialEq, Eq)]
struct Declared {
    segment: ImmutableString,
    inline: bool,
    attributes: Vec<ImmutableString>,
    macros: Vec<ImmutableString>,
}

/// Each module `parsed` declares, as the load follows it, with where its
/// item is and, for an inline module, where its items are.
fn declared(
    parsed: &rawr_runtime::parse::Unit,
    text: &str,
) -> Vec<(Declared, rawr_runtime::Span, Option<rawr_runtime::Span>)> {
    let defined = parsed
        .macros()
        .iter()
        .filter(|definition| macro_rules::Rules::parse(definition.span.text(text)).is_ok())
        .map(|definition| {
            (
                definition.span.end(),
                ImmutableString::from(definition.span.text(text)),
            )
        })
        .collect::<Vec<_>>();
    let ordinals = rawr_resolve::block::ordinals(parsed.items());
    parsed
        .items()
        .iter()
        .zip(ordinals)
        .filter_map(|(parsed, ordinal)| {
            match parsed {
                item::Parsed::Module(module) => Some(module),
                _ => None,
            }
            .map(|module| {
                let declared = Declared {
                    segment: rawr_resolve::block::module_segment(&module.name.text, ordinal),
                    inline: module.inline.is_some(),
                    attributes: module
                        .header
                        .attributes
                        .iter()
                        .map(|attribute| ImmutableString::from(attribute.text.as_str()))
                        .collect(),
                    macros: defined
                        .iter()
                        .filter(|(end, _)| *end <= module.span.start())
                        .map(|(_, written)| written.clone())
                        .collect(),
                };
                (declared, module.span, module.inline)
            })
        })
        .collect()
}

impl Program {
    /// What `builder` loaded of the entry package `entry_package`'s own
    /// sources.
    fn of(builder: &Builder<'_>, entry_package: Id) -> Self {
        Self {
            entry_package,
            packages: builder.packages.clone(),
            sources: builder.sources.clone(),
            units: builder.units.clone(),
            evidence: builder.evidence.clone(),
            module_targets: builder.module_targets.clone(),
            module_directories: builder.module_directories.clone(),
            expanded: builder.expanded.clone(),
            #[cfg(feature = "rust-import")]
            stale: builder.stale.clone(),
            #[cfg(feature = "rust-import")]
            named: builder.named.clone(),
            modules: builder.modules.clone(),
        }
    }

    /// `builder` as it was once it loaded this program, to load the crate
    /// modules on.
    fn resume(self, builder: &mut Builder<'_>) {
        builder.packages = self.packages;
        builder.sources = self.sources;
        builder.units = self.units;
        builder.evidence = self.evidence;
        builder.module_targets = self.module_targets;
        builder.module_directories = self.module_directories;
        builder.expanded = self.expanded;
        #[cfg(feature = "rust-import")]
        {
            builder.stale = self.stale;
            builder.named = self.named;
        }
        builder.modules = self.modules;
    }

    /// The module source `id` read from `text`, and each inline module of
    /// it from its part of `text`; `None` when the text declares other
    /// modules, other attributes or macros before them, or a crate derive,
    /// or fails to parse, which a load of its own reports.
    fn retext(
        &mut self,
        engine: &Engine,
        cells: &crate::Cells,
        id: source::Id,
        text: String,
    ) -> Option<()> {
        let loaded = self.modules.get(&id)?.clone();
        let unit = self.units.iter().position(|unit| unit.source == id)?;
        let old = &self.sources[id.index()];
        let features = &self.packages[self.entry_package.index()].features;
        let place = crate::cell::Place::new(old.path(), old.package(), old.modules());
        let parsed = match cells.get(&place, &text, features, &loaded.inherited_text) {
            Some(parsed) => parsed,
            None => {
                let parsed = rawr_runtime::parser::item::inheriting(&loaded.inherited, || {
                    engine.parse_unit_with(&text, features)
                })
                .ok()?;
                cells.parsed(&place, &text, features, &loaded.inherited_text, &parsed);
                parsed
            }
        };
        let mut source = source::Source::new(
            id,
            old.path().to_path_buf(),
            ImmutableString::from(old.package()),
            old.modules().into(),
            text,
        )
        .ok()?;
        if !parsed.expansions().is_empty() {
            source.expand(parsed.source().text(), parsed.expansions().into());
        }
        let file_text = source.expanded_text().to_owned();
        let before = declared(&self.units[unit].parsed, old.expanded_text());
        let after = declared(&parsed, &file_text);
        if before.len() != after.len()
            || before
                .iter()
                .zip(&after)
                .any(|((left, ..), (right, ..))| left != right)
        {
            return None;
        }
        #[cfg(feature = "rust-import")]
        if !super::derived_items(old.expanded_text(), self.units[unit].parsed.items()).is_empty()
            || !super::derived_items(&file_text, parsed.items()).is_empty()
        {
            return None;
        }
        let package = self.entry_package.index();
        if id == self.packages[package].source {
            self.packages[package].entry =
                crate::entry::attribute(source.text()).map(String::into_boxed_str);
        }
        let modules = source.modules().to_vec();
        let package_name = ImmutableString::from(source.package());
        self.evidence[loaded.evidence] = source.diagnostic().clone();
        self.sources[id.index()] = source;
        self.units[unit].parsed = parsed;
        for (declared, span, inline) in after {
            let mut child_modules = modules.clone();
            child_modules.push(declared.segment.clone());
            let child = self
                .sources
                .iter()
                .find(|source| {
                    source.package() == package_name.as_str()
                        && *source.modules() == *child_modules
                        && self.modules.contains_key(&source.id())
                })?
                .id();
            let label = error::Label {
                source: loaded.evidence,
                span,
            };
            let key = self.modules.get(&child)?.key.clone();
            self.module_targets.insert(key, label);
            if let Some(inline) = inline {
                self.retext(engine, cells, child, super::keep_span(&file_text, inline))?;
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests;
