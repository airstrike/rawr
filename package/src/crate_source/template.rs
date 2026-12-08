//! Each crate's kept template facts (D1188.1): one row per generic item of
//! a crate, by its canonical identity, kept under rawr's home by the
//! crate's Merkle key (D1126.2) and this module's [`FORMAT`], so every
//! project whose configuration shares the crate reads its rows. A row is a
//! function of the key alone, as a cell of the prepared walk's rows is
//! (`reach::cell`): the item's fragment as a piece needs it, each path it
//! writes resolved through its crate's index scope, its erased facts and
//! the calls rustc's record of its crate holds for it (D1131.1). A row
//! holds no verdict, facade, `TypeId`, program module name or dense id
//! (D1167.4): what depends on the build is asked of it at the save
//! ([`erased::Build`]).
//!
//! Rows fill when a save first asks for one, and off the save's path for
//! the crates the program links ([`fill_in_background`]). A cell only
//! grows, and a row whose crate had no record when it filled takes its
//! erased facts once the record is there.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::{Path, PathBuf};

use rawr_resolve::project::polyglot::Token;
use serde::{Deserialize, Serialize};

use super::index::package::{Kind, Namespace};
use super::index::scope::{Crates, ModuleId, Resolved};
use super::reach::cell::Cells;

pub(crate) mod batch;
pub(crate) mod erased;
pub(crate) mod save;
#[cfg(test)]
pub(crate) mod tests;

/// The format of a templates cell, which a cell's file keeps beside its
/// key: a cell of another format is read as no cell.
pub(crate) const FORMAT: u32 = 1;

/// A crate item by its place in its package: its module's path from its
/// crate's root and its name, `impl#N::name` for a member of the module's
/// `N`th impl (`Crates::member_canonical`).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) struct Place {
    pub(crate) module: Vec<String>,
    pub(crate) name: String,
}

/// A crate item by its canonical identity: its package's id and its place
/// there.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub(crate) struct Target {
    pub(crate) package: String,
    pub(crate) place: Place,
}

/// What a crate's cell keeps of one of its generic items.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Row {
    pub(crate) fragment: Fragment,
    /// Each path of two or more segments its text writes, resolved in its
    /// module's scope.
    pub(crate) paths: Vec<Written>,
    /// Its erased read's type-free facts, from its crate's record: none
    /// while the crate has no record.
    pub(crate) erased: Option<erased::Facts>,
    /// Each call its crate's record holds for it.
    pub(crate) calls: Vec<erased::Called>,
}

/// An item's text as a piece of its module needs it (D1187.3).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Fragment {
    /// Its text, as its file writes it.
    pub(crate) text: String,
    /// Each item of its module its text names, in the order the text first
    /// names it: what a piece's closure follows from it.
    pub(crate) siblings: Vec<Sibling>,
    /// Each `use` item of its module, as written.
    pub(crate) uses: Vec<String>,
}

/// An item of its module a fragment names.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Sibling {
    pub(crate) name: String,
    pub(crate) kind: SiblingKind,
}

/// What a [`Sibling`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum SiblingKind {
    Function,
    /// A struct, enum, union or type alias.
    Type,
}

/// A path a fragment writes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Written {
    pub(crate) segments: Vec<String>,
    /// Where it starts, from the item's start.
    pub(crate) at: usize,
    /// What it names: an item, or an associated item of one as
    /// `Item::name`. None for a module, or a name the index can't place.
    pub(crate) target: Option<Target>,
}

/// One crate's rows, with the format and key they were kept under.
#[derive(Default, Serialize, Deserialize)]
struct Cell {
    format: u32,
    key: String,
    rows: BTreeMap<Place, Row>,
}

/// The templates cells of one configuration's crates, each read once and
/// written back as it grows.
pub(crate) struct Templates {
    keys: Cells,
    /// Where cells are kept, and where each crate's record of calls is.
    store: PathBuf,
    calls: PathBuf,
    cells: BTreeMap<usize, Cell>,
    /// Each crate's record of calls, read once: none when it has none.
    records: BTreeMap<usize, Option<String>>,
}

impl Templates {
    /// The cells of the crates of the project at `directory`, whose
    /// runner links the packages `linked`, kept under `home`.
    pub(crate) fn new(linked: BTreeSet<usize>, directory: &Path, home: &Path) -> Self {
        Self {
            keys: Cells::new(linked, directory, home.join("edges")),
            store: home.join("templates"),
            calls: home.join("calls"),
            cells: BTreeMap::new(),
            records: BTreeMap::new(),
        }
    }

    /// The row of the generic item at `place` of the package at
    /// `package`, filled and kept when its cell holds none. None when the
    /// package has no such item, or it belongs to the program.
    pub(crate) fn row(&mut self, crates: &Crates, package: usize, place: &Place) -> Option<&Row> {
        if crates.is_program(package) {
            return None;
        }
        let stale = match self.cell(crates, package).rows.get(place) {
            Some(row) => row.erased.is_none() && self.record(crates, package).is_some(),
            None => true,
        };
        if stale {
            let row = self.filled(crates, package, place)?;
            self.cell(crates, package).rows.insert(place.clone(), row);
            self.write(crates, package);
        }
        self.cells.get(&package)?.rows.get(place)
    }

    /// Fills each generic function and generic impl member of the package
    /// at `package` its cell holds no row for, and keeps the cell.
    pub(crate) fn fill(&mut self, crates: &Crates, package: usize) {
        let index = crates.package(package);
        let mut places = Vec::new();
        for module in &index.modules {
            for item in &module.items {
                if item.kind == Kind::Fn && item.generic {
                    places.push(Place {
                        module: module.path.clone(),
                        name: item.name.clone(),
                    });
                }
            }
            for (at, impl_) in module.impls.iter().enumerate() {
                for member in &impl_.members {
                    if member.kind == Kind::Fn && (member.generic || impl_.generic) {
                        places.push(Place {
                            module: module.path.clone(),
                            name: format!("impl#{at}::{}", member.name),
                        });
                    }
                }
            }
        }
        let mut grown = false;
        for place in places {
            if self.cell(crates, package).rows.contains_key(&place) {
                continue;
            }
            if let Some(row) = self.filled(crates, package, &place) {
                self.cell(crates, package).rows.insert(place, row);
                grown = true;
            }
        }
        if grown {
            self.write(crates, package);
        }
    }

    /// The file of the package at `package`'s cell.
    pub(crate) fn file(&mut self, crates: &Crates, package: usize) -> PathBuf {
        let store = self.store.clone();
        self.keys.named(crates, package, &store, "templates")
    }

    /// The file of the package at `package`'s record of calls (D1132.2),
    /// by the same key.
    pub(crate) fn record_file(&mut self, crates: &Crates, package: usize) -> PathBuf {
        let calls = self.calls.clone();
        self.keys.named(crates, package, &calls, "calls")
    }

    fn key(&mut self, crates: &Crates, package: usize) -> String {
        self.keys.wheel(crates.graph(), package)
    }

    fn cell(&mut self, crates: &Crates, package: usize) -> &mut Cell {
        if !self.cells.contains_key(&package) {
            let file = self.file(crates, package);
            let key = self.key(crates, package);
            let cell = read(&file, &key).unwrap_or_else(|| Cell {
                format: FORMAT,
                key,
                rows: BTreeMap::new(),
            });
            self.cells.insert(package, cell);
        }
        self.cells.entry(package).or_default()
    }

    fn record(&mut self, crates: &Crates, package: usize) -> Option<&str> {
        if !self.records.contains_key(&package) {
            let file = self.record_file(crates, package);
            self.records
                .insert(package, std::fs::read_to_string(file).ok());
        }
        self.records.get(&package)?.as_deref()
    }

    /// The row of the item at `place` of the package at `package`, read
    /// from its text, its index and its crate's record.
    fn filled(&mut self, crates: &Crates, package: usize, place: &Place) -> Option<Row> {
        let index = crates.package(package);
        let module_at = index
            .modules
            .iter()
            .position(|module| module.path == place.module)?;
        let module = &index.modules[module_at];
        let id = ModuleId {
            package,
            module: module_at,
        };
        let (bytes, parameters) = match place.name.split_once("::") {
            Some((impl_, name)) => {
                let at = impl_.strip_prefix("impl#")?.parse::<usize>().ok()?;
                let impl_ = module.impls.get(at)?;
                let member = impl_.members.iter().find(|member| member.name == name)?;
                let mut parameters = impl_.parameters.clone();
                parameters.extend(member.parameters.iter().cloned());
                (member.bytes.clone(), parameters)
            }
            None => {
                let item = module
                    .items
                    .iter()
                    .find(|item| item.kind == Kind::Fn && item.name == place.name)?;
                (item.bytes.clone(), item.parameters.clone())
            }
        };
        let text = crates.text(package, &module.file)?;
        let tokens = rawr_resolve::project::polyglot::placed(&text);
        let fragment = fragment(&text, &tokens, bytes.clone())?;
        let paths = written(crates, id, &tokens, bytes);
        let caller = erased::caller(crates, package, place)?;
        let (erased, calls) = match self.record(crates, package) {
            Some(record) => {
                let calls = erased::recorded(record, &caller);
                let facts = erased::Facts::of(crates, package, &calls, &parameters);
                (Some(facts), calls)
            }
            None => (None, Vec::new()),
        };
        Some(Row {
            fragment,
            paths,
            erased,
            calls,
        })
    }

    /// Writes the package at `package`'s cell, with each row another
    /// writer kept in its file since it was read: a cell only grows.
    fn write(&mut self, crates: &Crates, package: usize) {
        let file = self.file(crates, package);
        let key = self.key(crates, package);
        let Some(cell) = self.cells.get_mut(&package) else {
            return;
        };
        if let Some(kept) = read(&file, &key) {
            for (place, row) in kept.rows {
                cell.rows.entry(place).or_insert(row);
            }
        }
        if let Ok(bytes) = rawr_import_vocabulary::written::whole(|| rmp_serde::to_vec(cell)) {
            keep(&file, &bytes);
        }
    }
}

/// The cell `file` keeps, when it keeps one of this [`FORMAT`] under `key`.
fn read(file: &Path, key: &str) -> Option<Cell> {
    let bytes = std::fs::read(file).ok()?;
    let cell = rmp_serde::from_slice::<Cell>(&bytes).ok()?;
    (cell.format == FORMAT && cell.key == key).then_some(cell)
}

/// Writes `bytes` to `file` whole, through a file no other writer, in this
/// process or another, writes at once.
fn keep(file: &Path, bytes: &[u8]) {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static WRITES: AtomicUsize = AtomicUsize::new(0);
    let Some(directory) = file.parent() else {
        return;
    };
    if std::fs::create_dir_all(directory).is_err() {
        return;
    }
    let partial = file.with_extension(format!(
        "{}-{}.partial",
        std::process::id(),
        WRITES.fetch_add(1, Ordering::Relaxed)
    ));
    if std::fs::write(&partial, bytes).is_ok() && std::fs::rename(&partial, file).is_err() {
        let _ = std::fs::remove_file(&partial);
    }
}

/// The fragment of the item at `bytes` of its module's file `text`,
/// whose tokens are `tokens`: its text, the items of the file it names and
/// the file's `use` items. A word names an item wherever it is written,
/// as a piece's closure reads it (`interpreted::Closure`).
fn fragment(text: &str, tokens: &[(Token<'_>, usize)], bytes: Range<usize>) -> Option<Fragment> {
    let own = text.get(bytes.clone())?;
    let items = rawr_resolve::project::polyglot::module_items(text, tokens);
    let mut siblings = Vec::new();
    let mut seen = BTreeSet::new();
    for (token, at) in tokens {
        let Token::Ident(word, _) = token else {
            continue;
        };
        if !bytes.contains(at) || !seen.insert(*word) {
            continue;
        }
        let kind = items
            .iter()
            .filter(|item| item.name == Some(*word))
            .find_map(|item| match item.keyword {
                "fn" => Some(SiblingKind::Function),
                "struct" | "enum" | "union" | "type" => Some(SiblingKind::Type),
                _ => None,
            });
        if let Some(kind) = kind {
            siblings.push(Sibling {
                name: (*word).to_owned(),
                kind,
            });
        }
    }
    let uses = items
        .iter()
        .filter(|item| item.keyword == "use")
        .filter_map(|item| text.get(item.bytes.clone()).map(str::to_owned))
        .collect();
    Some(Fragment {
        text: own.to_owned(),
        siblings,
        uses,
    })
}

/// Each path of two or more segments the item at `bytes` of its module's
/// file, whose tokens are `tokens`, writes, resolved from `module`, the
/// module that declares it: in the value namespace where a call follows
/// it, else the type namespace.
fn written(
    crates: &Crates,
    module: ModuleId,
    tokens: &[(Token<'_>, usize)],
    bytes: Range<usize>,
) -> Vec<Written> {
    let mut paths = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let (Token::Ident(first, _), start) = &tokens[index] else {
            index += 1;
            continue;
        };
        let after_path = index > 0 && matches!(tokens[index - 1].0, Token::Punct(b':'));
        if after_path || !bytes.contains(start) {
            index += 1;
            continue;
        }
        let mut segments = vec![(*first).to_owned()];
        index += 1;
        while let (
            Some((Token::Punct(b':'), _)),
            Some((Token::Punct(b':'), _)),
            Some((Token::Ident(next, _), _)),
        ) = (
            tokens.get(index),
            tokens.get(index + 1),
            tokens.get(index + 2),
        ) {
            segments.push((*next).to_owned());
            index += 3;
        }
        if segments.len() < 2 {
            continue;
        }
        let namespace = match tokens.get(index) {
            Some((Token::Punct(b'('), _)) => Namespace::Value,
            _ => Namespace::Type,
        };
        let target = crates
            .resolve(module, &segments, namespace)
            .and_then(|resolved| target(crates, &resolved));
        paths.push(Written {
            segments,
            at: start - bytes.start,
            target,
        });
    }
    paths
}

/// What `resolved` names, by its canonical identity.
fn target(crates: &Crates, resolved: &Resolved) -> Option<Target> {
    let (item, member) = match resolved {
        Resolved::Module(_) => return None,
        Resolved::Item(item) => (*item, None),
        Resolved::Member(item, member) => (*item, Some(member)),
    };
    let canonical = crates.canonical(item);
    Some(Target {
        package: canonical.package,
        place: Place {
            module: canonical.module,
            name: match member {
                Some(member) => format!("{}::{member}", canonical.name),
                None => canonical.name,
            },
        },
    })
}

/// The packages the project's runner links (D1126.2's linked status),
/// as the project whose manifest is `manifest` last recorded them.
pub(crate) fn linked(crates: &Crates, manifest: &Path) -> BTreeSet<usize> {
    let graph = crates.graph();
    let Some(root) = graph.root_package() else {
        return BTreeSet::new();
    };
    let directory = manifest.parent().unwrap_or(Path::new("."));
    let rawr = rawr_location::rawr_directory_here(directory);
    let linked = super::linked::recorded(&rawr);
    super::prepared::linked_roots(graph, root, &linked).0
}

/// Rawr's home, where cells are kept: a test's own, when it set one
/// ([`tests::home`]).
pub(crate) fn home() -> PathBuf {
    #[cfg(test)]
    if let Some(home) = tests::home() {
        return home;
    }
    crate::manifest::script::home()
}

/// Fills, off the save's path, the rows of each package of `linked` the
/// program at `manifest`, whose own modules are `modules`, links, unless
/// this process filled them already: a thread of its own reads its own
/// index and writes each cell whole, so it holds nothing a save needs.
pub(crate) fn fill_in_background(
    manifest: &Path,
    modules: Vec<(Vec<String>, PathBuf, String)>,
    linked: BTreeSet<usize>,
) {
    use std::sync::{Mutex, OnceLock};
    static FILLED: OnceLock<Mutex<BTreeSet<PathBuf>>> = OnceLock::new();
    #[cfg(test)]
    if !tests::background() {
        return;
    }
    if linked.is_empty() {
        return;
    }
    let first = FILLED
        .get_or_init(Mutex::default)
        .lock()
        .is_ok_and(|mut filled| filled.insert(manifest.to_path_buf()));
    if !first {
        return;
    }
    let manifest = manifest.to_path_buf();
    let home = home();
    let spawned = std::thread::Builder::new()
        .name("rawr-templates".into())
        .spawn(move || {
            let Some(graph) = super::located::graph(&manifest) else {
                return;
            };
            let borrowed = modules
                .iter()
                .map(|(path, file, text)| (path.clone(), file.clone(), text.as_str()))
                .collect::<Vec<_>>();
            let Some(crates) = Crates::new(graph, &borrowed, None) else {
                return;
            };
            let directory = manifest.parent().unwrap_or(Path::new("."));
            let mut templates = Templates::new(linked.clone(), directory, &home);
            for package in linked {
                templates.fill(&crates, package);
            }
        });
    drop(spawned);
}

#[cfg(test)]
impl Templates {
    /// Rewrites the package at `package`'s cell as one of `format` kept
    /// under `key`, its own when none is given, each of its rows' texts
    /// `text`: a cell another rawr, or another crate, kept.
    pub(crate) fn forge(
        &mut self,
        crates: &Crates,
        package: usize,
        (format, key): (u32, Option<&str>),
        text: &str,
    ) {
        let file = self.file(crates, package);
        let own = self.key(crates, package);
        let mut cell = read(&file, &own).expect("the cell is kept");
        cell.format = format;
        cell.key = key.map_or(own, str::to_owned);
        for row in cell.rows.values_mut() {
            text.clone_into(&mut row.fragment.text);
        }
        let bytes = rmp_serde::to_vec(&cell).expect("a cell serializes");
        keep(&file, &bytes);
    }
}
