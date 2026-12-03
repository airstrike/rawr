//! The crate generic instances a check's round finds it should run from
//! source (D1120.2): each use of a crate item the round settled whose
//! item runs from source and whose instance the runner holds no exact
//! contract for. The next round lowers each at its call's span from the
//! item's source body. Native items, and uses the runner covers, stay
//! demands.
//!
//! The configuration's crate index is built only when a round settles a
//! use at type arguments, so a program with no crate generics starts as
//! it would without it.

use std::path::PathBuf;
use std::rc::Rc;

use rawr_import::classify::representability::convert::Type;
use rawr_import::surface::identity::Selector;

use super::fetch::{Configuration, Fetched};
use super::index::package::Namespace;
use super::index::scope::Crates;
use crate::resolve::lower_nominal::ImportedUse;
use crate::{ImmutableString, Span};

/// One use a round settled that the next round runs from source: its
/// item, the path the program reaches the item's module by, its type
/// arguments in declared order, and its call's span.
#[derive(Clone, Debug)]
#[allow(
    dead_code,
    reason = "the next round lowers each instance at its span from D1120's next step on"
)]
pub(crate) struct Instance {
    pub(crate) item: Rc<Fetched>,
    pub(crate) module: Box<[ImmutableString]>,
    pub(crate) types: Box<[Type]>,
    pub(crate) source: crate::program::source::Id,
    pub(crate) span: Span,
}

/// The program a round checked, as the crate index reads it: its manifest
/// and each of its own modules by path, file and text.
pub(crate) struct Program {
    manifest: PathBuf,
    modules: Vec<(Vec<String>, PathBuf, Rc<str>)>,
}

impl Program {
    /// The program `graph` loaded, when it is a Cargo package's.
    pub(crate) fn of(graph: &crate::package::Graph) -> Option<Self> {
        let entry = graph.entry_package();
        let (manifest, _) = entry.cargo_manifest()?;
        let modules = graph
            .sources()
            .iter()
            .filter(|source| source.package() == entry.name())
            .map(|source| {
                (
                    source.modules().iter().map(ToString::to_string).collect(),
                    source.path().to_path_buf(),
                    Rc::from(source.text()),
                )
            })
            .collect();
        Some(Self {
            manifest: manifest.to_path_buf(),
            modules,
        })
    }

    /// The own modules of the Cargo package `name` whose manifest is
    /// `manifest`, of `sources`: none that holds a crate module's generic
    /// items, which a round may add (`crate_source::name`), so what a
    /// walk of them finds is the program's alone (`linked`, `prepared`).
    pub(crate) fn own(
        manifest: &std::path::Path,
        sources: &[crate::package::source::Source],
        name: &str,
    ) -> Self {
        let modules = sources
            .iter()
            .filter(|source| {
                source.package() == name
                    && !source
                        .modules()
                        .first()
                        .is_some_and(|module| super::is_name(module))
            })
            .map(|source| {
                (
                    source.modules().iter().map(ToString::to_string).collect(),
                    source.path().to_path_buf(),
                    Rc::from(source.text()),
                )
            })
            .collect();
        Self {
            manifest: manifest.to_path_buf(),
            modules,
        }
    }

    /// The program's manifest.
    pub(crate) fn manifest(&self) -> &std::path::Path {
        &self.manifest
    }

    /// Each of the program's own modules, by path, file and text, as the
    /// crate index reads them (`Crates::new`).
    pub(crate) fn modules(&self) -> Vec<(Vec<String>, PathBuf, &str)> {
        self.modules
            .iter()
            .map(|(path, file, text)| (path.clone(), file.clone(), &**text))
            .collect()
    }

    /// The configuration of this program's crates, its indexes kept in
    /// `store` when there is one.
    fn configuration(&self, store: Option<PathBuf>) -> Option<Configuration> {
        let graph = super::located::graph(&self.manifest)?;
        Crates::new(graph, &self.modules(), store).map(Configuration::new)
    }
}

/// The instances among `uses` the next round runs from source: each use
/// at type arguments whose item runs from source and that the runner's
/// stand-ins don't serve by themselves. The crates' indexes are kept
/// where `store` finds, which it is asked only when a use is generic.
///
/// A use stays native where the stand-ins of its program types meet its
/// bounds on their own: through the traits a holder carries, program
/// functions crossing as callable adapters, program impls the stand-ins
/// forward (D594), and native arguments. A use that `crosses` needs a
/// program impl no stand-in carries, as a crate's `Tint: From<S>` met by
/// the program's `From<Mood> for Tint`: the impl is the crate type's, and
/// no stand-in proves its selection, so the use is interpreted, as is a
/// use whose type the check left to rustc to infer where no input of the
/// item names it (`ImportedUse::open`), or a use whose bound asks of a
/// program type what the runner's class can't answer, as `iced::run`'s
/// `State: Default` (`ImportedUse::beyond_class`, D1136). Any other use is
/// native where `covered` says the runner
/// holds it. A start with no runner builds one from the program's own
/// demand, so its `covered` holds every use.
pub(crate) fn of_uses(
    program: &Program,
    uses: &[ImportedUse],
    store: impl FnOnce() -> Option<PathBuf>,
    crosses: impl Fn(&ImportedUse) -> bool,
    covered: impl Fn(&ImportedUse) -> bool,
) -> Vec<Instance> {
    let generic = uses
        .iter()
        .filter(|using| !using.types.is_empty())
        .collect::<Vec<_>>();
    if generic.is_empty() {
        return Vec::new();
    }
    let Some(configuration) = program.configuration(store()) else {
        return Vec::new();
    };
    let verbose = std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1");
    let mut instances = Vec::new();
    for using in generic {
        let path = item_path(using);
        let item = configuration.item(&path, namespace(&using.selector));
        let reason = if crosses(using) {
            Some("crosses a program impl no stand-in carries")
        } else if using.open {
            Some("open to rustc")
        } else if using.beyond_class {
            Some("asks of a program type what the runner's class can't answer")
        } else if using.unlent {
            Some("a slot takes a borrow no slot lends")
        } else if !covered(using) {
            Some("not in the runner")
        } else {
            None
        };
        let interpreted = item.as_ref().is_some_and(|item| item.from_source) && reason.is_some();
        if verbose {
            eprintln!(
                "rawr: crate use {} at {:?} ({} functions, {} slots{}): {}",
                using.path,
                using.types,
                using.functions.len(),
                using.slots.len(),
                if using.callable { ", callable" } else { "" },
                match (&item, interpreted) {
                    (None, _) => "no crate item",
                    (Some(_), true) => reason.unwrap_or("from source"),
                    (Some(item), false) if item.from_source => "covered",
                    (Some(_), false) => "native",
                }
            );
        }
        if let (Some(item), true) = (item, interpreted) {
            let module = configuration
                .module_path(&item, &path)
                .into_iter()
                .map(ImmutableString::from)
                .collect();
            instances.push(Instance {
                item,
                module,
                types: using.types.clone(),
                source: using.source,
                span: using.span,
            });
        }
    }
    instances
}

/// The path of the crate item `using` names, by its segments: a trait's
/// member over its `Self` (`Widget::__rawr_self::_boxed`) is the trait's
/// own member, as rustc writes it, and a provided one runs from source
/// (D1144.5).
fn item_path(using: &ImportedUse) -> Vec<String> {
    rawr_import::surface::member::written(&using.path)
        .split("::")
        .map(String::from)
        .collect()
}

/// The first crate generic use of `uses` that `covered` doesn't give and
/// whose item can't run from source, by its path and types: a use a
/// runner built from the prepared set alone can't run (D1121.7's test
/// mode). `None` when every such use is covered or runs from source.
pub(crate) fn outside(
    program: &Program,
    uses: &[ImportedUse],
    store: impl FnOnce() -> Option<PathBuf>,
    covered: impl Fn(&ImportedUse) -> bool,
) -> Option<String> {
    let mut uncovered = uses
        .iter()
        .filter(|using| !using.types.is_empty() && !covered(using))
        .peekable();
    uncovered.peek()?;
    let configuration = program.configuration(store())?;
    uncovered
        .find(|using| {
            let path = item_path(using);
            !configuration
                .item(&path, namespace(&using.selector))
                .is_some_and(|item| item.from_source)
        })
        .map(|using| format!("{} at {:?}", using.path, using.types))
}

/// The instance a round's check refused at the crate item `path`, in
/// `namespace`, at the types the refusal names and its `span` in
/// `source`, when the item runs from source (D1120.2). `why` is the
/// refusal's reason, which the verbose log prints. The refusal is the
/// runner's, never the program's: a native signature the check refuses,
/// as a slice of `impl Trait`, or a native instance the runner can't hold
/// exactly. The next round runs it from source, as a use the runner
/// doesn't cover. `None` when the item is native or no crate's.
pub(crate) fn refused(
    program: &Program,
    store: impl FnOnce() -> Option<PathBuf>,
    path: &str,
    namespace: Namespace,
    why: &str,
    types: Box<[Type]>,
    source: crate::program::source::Id,
    span: Span,
) -> Option<Instance> {
    let configuration = program.configuration(store())?;
    let path = path.split("::").map(String::from).collect::<Vec<_>>();
    let item = configuration
        .item(&path, namespace)
        .filter(|item| item.from_source);
    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
        eprintln!(
            "rawr: refused crate item {} at {types:?}, which runs {}: {why}",
            path.join("::"),
            if item.is_some() {
                "from source next round"
            } else {
                "native, so the refusal stands"
            }
        );
    }
    let item = item?;
    let module = configuration
        .module_path(&item, &path)
        .into_iter()
        .map(ImmutableString::from)
        .collect();
    Some(Instance {
        item,
        module,
        types,
        source,
        span,
    })
}

/// The namespace a use's item is in: a type's for a use of the type
/// itself, a value's for a call.
fn namespace(selector: &Selector) -> Namespace {
    match selector {
        Selector::Declaration
        | Selector::StructConstructor(_)
        | Selector::StructField(_)
        | Selector::EnumVariant { .. } => Namespace::Type,
        Selector::Function { .. }
        | Selector::Constant { .. }
        | Selector::Method { .. }
        | Selector::AssociatedFunction { .. }
        | Selector::AssociatedConstant { .. }
        | Selector::Unavailable => Namespace::Value,
    }
}

#[cfg(test)]
mod tests;
