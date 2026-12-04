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
    resident: impl Fn(&ImportedUse) -> bool,
) -> Vec<Instance> {
    let generic = uses
        .iter()
        .filter(|using| !using.types.is_empty() && !resident(using))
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

/// Each of `called`, the program's paths to the crate functions its own
/// items call, that a check would run from source at the program's types,
/// with the module the program reaches it by and its seed: a generic
/// function one of whose type parameters is bound by a trait that asks of
/// the value a program type fills it with what the runner's class can't
/// answer (`asks_beyond_class`), as `iced::run`'s `State: Default`
/// (D1136). It is decided from the function's signature before any check
/// (D1156.4), so the first round runs its module from source. It errs
/// toward source: a parameter only a native type fills makes the module
/// run from source too, where the check finds the use native and loses
/// nothing but the module's demand.
pub(crate) fn by_signature(
    program: &Program,
    called: &[Vec<String>],
    store: impl FnOnce() -> Option<PathBuf>,
) -> Vec<(usize, Box<[ImmutableString]>, String)> {
    if called.is_empty() {
        return Vec::new();
    }
    let Some(configuration) = program.configuration(store()) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for (at, path) in called.iter().enumerate() {
        let Some(item) = configuration.item(path, Namespace::Value) else {
            continue;
        };
        if !item.from_source || item.impl_.is_some() {
            continue;
        }
        let Some(text) = configuration.text(&item) else {
            continue;
        };
        let Some(signature) = text.get(item.bytes.clone()) else {
            continue;
        };
        if !bounds_beyond_class(signature) {
            continue;
        }
        let module = configuration
            .module_path(&item, path)
            .into_iter()
            .map(ImmutableString::from)
            .collect();
        let canonical = &item.canonical;
        let seed = super::seed(&canonical.package, &canonical.module, &canonical.name);
        found.push((at, module, seed));
    }
    found
}

/// Whether the function whose text is `text` bounds one of its own type
/// parameters, in its generics or its `where` clause, by a trait
/// `asks_beyond_class` names.
fn bounds_beyond_class(text: &str) -> bool {
    use crate::package::polyglot::Token;
    let tokens = crate::package::polyglot::placed(text);
    let Some(at) = tokens
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident("fn", _)))
    else {
        return false;
    };
    // The body's brace ends the signature.
    let end = tokens[at..]
        .iter()
        .position(|(token, _)| *token == Token::Punct(b'{'))
        .map_or(tokens.len(), |end| at + end);
    let signature = &tokens[at..end];
    // The type parameters: each name after `<` or `,` at the generics' own
    // depth, before its `:` or `,`.
    let mut parameters = Vec::new();
    if let Some((Token::Punct(b'<'), _)) = signature.get(2) {
        let mut depth = 0_usize;
        let mut starts = true;
        for (token, _) in &signature[2..] {
            match token {
                Token::Punct(b'<') => {
                    depth += 1;
                    starts = depth == 1;
                    continue;
                }
                Token::Punct(b'>') => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                Token::Punct(b',') if depth == 1 => {
                    starts = true;
                    continue;
                }
                Token::Ident(name, _) if starts && depth == 1 && *name != "const" => {
                    parameters.push(*name);
                }
                _ => {}
            }
            starts = false;
        }
    }
    // Each `P: A + B<..>` bound, wherever the signature writes it: the
    // traits up to the next `,` or `>` at the bound's own depth.
    let mut index = 0;
    while index + 1 < signature.len() {
        let (Token::Ident(name, _), Token::Punct(b':')) =
            (&signature[index].0, &signature[index + 1].0)
        else {
            index += 1;
            continue;
        };
        // `a::b` is a path, not a bound.
        if !parameters.contains(name)
            || signature
                .get(index + 2)
                .is_some_and(|(token, _)| *token == Token::Punct(b':'))
        {
            index += 1;
            continue;
        }
        let mut depth = 0_usize;
        index += 2;
        while let Some((token, _)) = signature.get(index) {
            match token {
                Token::Punct(b'<' | b'(') => depth += 1,
                Token::Punct(b'>' | b')') if depth == 0 => break,
                Token::Punct(b'>' | b')') => depth -= 1,
                Token::Punct(b',') if depth == 0 => break,
                Token::Ident(bound, _)
                    if depth == 0 && crate::resolve::lower_nominal::asks_beyond_class(bound) =>
                {
                    return true;
                }
                _ => {}
            }
            index += 1;
        }
    }
    false
}

/// A crate type a use reaches at a trait's stand-in that the runner holds
/// the use at, where it holds no instance at the type itself: the floor
/// never made or held a value of it at the class, so it is first used and
/// runs from source from birth (D1152.5). Its path is as the registry
/// spells it, and its arguments are in declared order.
#[derive(Clone, Debug)]
pub(crate) struct FirstUsed {
    pub(crate) path: Box<str>,
    pub(crate) arguments: Box<[Type]>,
    pub(crate) source: crate::program::source::Id,
    pub(crate) span: Span,
}

/// The instances of `first`'s types the next round runs from source: each
/// type's declaration, with the impls reach includes with it (D1130.1), so
/// a value of it is interpreted and crosses at the stand-in the runner
/// holds (D1152.5, D1156.2). A type whose item doesn't run from source
/// stays native.
pub(crate) fn of_types(
    program: &Program,
    first: &[FirstUsed],
    store: impl FnOnce() -> Option<PathBuf>,
) -> Vec<Instance> {
    if first.is_empty() {
        return Vec::new();
    }
    let Some(configuration) = program.configuration(store()) else {
        return Vec::new();
    };
    let verbose = std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1");
    let mut instances = Vec::new();
    for used in first {
        let path = used.path.split("::").map(String::from).collect::<Vec<_>>();
        let item = configuration
            .item(&path, Namespace::Type)
            .filter(|item| item.from_source);
        if verbose {
            eprintln!(
                "rawr: crate type {} is first used at a stand-in: {}",
                used.path,
                if item.is_some() {
                    "from source next round"
                } else {
                    "no from-source item"
                }
            );
        }
        let Some(item) = item else {
            continue;
        };
        let module = configuration
            .module_path(&item, &path)
            .into_iter()
            .map(ImmutableString::from)
            .collect();
        instances.push(Instance {
            item,
            module,
            types: used.arguments.clone(),
            source: used.source,
            span: used.span,
        });
    }
    instances
}

/// Whether `using` names a crate type itself, its declaration,
/// constructor, field or variant, of a type `registry`, the build's, holds
/// natively: the type is resident, so no round runs its module from
/// source (D1156.1), as iced's `Size<f32>` an opened `Container` makes
/// stays the floor's. [`of_uses`] takes it from each caller's registry.
pub(crate) fn resident(using: &ImportedUse, registry: &crate::host::Registry) -> bool {
    matches!(namespace(&using.selector), Namespace::Type) && resident_type(&using.path, registry)
}

/// Whether the crate type at `path` is one `registry`, the build's, holds
/// natively: resident, so neither it nor a member of its impls runs from
/// source (D1156.1).
pub(crate) fn resident_type(path: &str, registry: &crate::host::Registry) -> bool {
    bound_paths(path)
        .iter()
        .any(|bound| registry.type_(&crate::host::path::public(bound)).is_some())
}

/// Whether `registry`, the build's, holds the crate item at `path`
/// natively at some instance.
pub(crate) fn held(path: &str, registry: &crate::host::Registry) -> bool {
    bound_paths(path)
        .iter()
        .any(|bound| registry.entry(bound).is_some())
}

/// The paths the build may bind the crate item at `path` by: from its
/// crate's own name, which a crate the program depends on binds, and from
/// the program's hidden dependency on the crate, which one it reaches only
/// through others binds (`located::hidden_name`): iced_core's
/// `iced_core::size::Size` is `__rawr_source_iced_core::size::Size`. A path
/// written either way gives both.
fn bound_paths(path: &str) -> [String; 2] {
    let (first, rest) = path.split_once("::").unwrap_or((path, ""));
    let own = super::located::Graph::hidden_library(first).unwrap_or(first);
    let join = |root: &str| {
        if rest.is_empty() {
            root.to_owned()
        } else {
            format!("{root}::{rest}")
        }
    };
    [join(own), join(&super::located::hidden_name(own))]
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
