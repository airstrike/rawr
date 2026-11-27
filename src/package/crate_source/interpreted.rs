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

    /// The configuration of this program's crates, its indexes kept in
    /// `store` when there is one.
    fn configuration(&self, store: Option<PathBuf>) -> Option<Configuration> {
        let graph = super::located::graph(&self.manifest)?;
        let modules = self
            .modules
            .iter()
            .map(|(path, file, text)| (path.clone(), file.clone(), &**text))
            .collect::<Vec<_>>();
        Crates::new(graph, &modules, store).map(Configuration::new)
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
/// use at a type the check left to rustc to infer. Any other use is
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
        let path = using.path.split("::").map(String::from).collect::<Vec<_>>();
        let item = configuration.item(&path, namespace(&using.selector));
        let interpreted = item.as_ref().is_some_and(|item| item.from_source)
            && (crosses(using) || using.types.iter().any(inferred) || !covered(using));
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
                    (Some(_), true) => "from source",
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

/// Whether `ty` names a type the check left to rustc to infer: the
/// runner's instance would be the one rustc infers in its adapter, which
/// has no call to infer it from, so the runner holds no exact contract
/// for the use (D1120.2) and the use is interpreted.
fn inferred(ty: &Type) -> bool {
    match ty {
        Type::Inferred => true,
        Type::Unit | Type::Never | Type::Builtin(_) | Type::Parameter(_) | Type::Constant(_) => {
            false
        }
        Type::Nominal { arguments, .. }
        | Type::Tuple(arguments)
        | Type::Script { arguments, .. } => arguments.iter().any(inferred),
        Type::Option(inner)
        | Type::Range(inner)
        | Type::Borrowed { ty: inner, .. }
        | Type::Sequence { element: inner, .. }
        | Type::ConstArray { element: inner, .. }
        | Type::ProfileMessage { payload: inner, .. } => inferred(inner),
        Type::Result(ok, err) => inferred(ok) || inferred(err),
        Type::FunctionItem { input, output } => inferred(input) || inferred(output),
        Type::Object(object) => object.types().any(inferred),
    }
}

/// The instance a round's check refused at the crate item `path`, in
/// `namespace`, at the types the refusal names and its `span` in
/// `source`, when the item runs from source (D1120.2). The refusal is the
/// runner's, never the program's: a native signature the check refuses,
/// as a slice of `impl Trait`, or a native instance the runner can't hold
/// exactly. The next round runs it from source, as a use the runner
/// doesn't cover. `None` when the item is native or no crate's.
pub(crate) fn refused(
    program: &Program,
    store: impl FnOnce() -> Option<PathBuf>,
    path: &str,
    namespace: Namespace,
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
            "rawr: refused crate item {} at {types:?}: {}",
            path.join("::"),
            if item.is_some() {
                "from source"
            } else {
                "native"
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
