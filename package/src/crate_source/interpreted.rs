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

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::rc::Rc;

use rawr_identity::Selector;
use rawr_import_vocabulary::classify::representability::convert::Type;
use rawr_import_vocabulary::surface::instance::ScriptImpl;

use super::fetch::{Configuration, Fetched};
use super::index::package::Namespace;
use super::index::scope::Crates;
use super::verdict;
use rawr_resolve::imported_use::ImportedUse;
use rawr_runtime::{ImmutableString, Span};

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
    pub(crate) source: rawr_runtime::program::source::Id,
    pub(crate) span: Span,
}

/// The program a round checked, as the crate index reads it: its manifest
/// and each of its own modules by path, file and text.
pub(crate) struct Program {
    manifest: PathBuf,
    modules: Vec<(Vec<String>, PathBuf, Rc<str>)>,
    /// Each configuration read of it, by where its indexes are kept.
    configurations: std::cell::RefCell<Vec<Kept>>,
}

/// Where a configuration's indexes are kept, and the configuration, which
/// a program outside a readable package graph has none of.
type Kept = (Option<PathBuf>, Option<Rc<Configuration>>);

impl std::fmt::Debug for Program {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Program")
            .field("manifest", &self.manifest)
            .field("modules", &self.modules)
            .finish_non_exhaustive()
    }
}

impl Program {
    /// The program `graph` loaded, when it is a Cargo package's.
    pub(crate) fn of(graph: &crate::Graph) -> Option<Self> {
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
            configurations: std::cell::RefCell::default(),
        })
    }

    /// The own modules of the Cargo package `name` whose manifest is
    /// `manifest`, of `sources`: none that holds a crate module's generic
    /// items, which a round may add (`rawr_runtime::naming::name`), so what a
    /// walk of them finds is the program's alone (`linked`, `prepared`).
    pub(crate) fn own(
        manifest: &std::path::Path,
        sources: &[crate::source::Source],
        name: &str,
    ) -> Self {
        let modules = sources
            .iter()
            .filter(|source| {
                source.package() == name
                    && !source
                        .modules()
                        .first()
                        .is_some_and(|module| rawr_runtime::naming::is_name(module))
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
            configurations: std::cell::RefCell::default(),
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
    /// `store` when there is one. Read once: the resolution and the reveal
    /// of a compile ask the same one.
    fn configuration(&self, store: Option<PathBuf>) -> Option<Rc<Configuration>> {
        if let Some((_, kept)) = self
            .configurations
            .borrow()
            .iter()
            .find(|(kept, _)| *kept == store)
        {
            return kept.clone();
        }
        let configuration = super::located::graph(&self.manifest)
            .and_then(|graph| Crates::new(graph, &self.modules(), store.clone()))
            .map(|crates| Rc::new(Configuration::new(crates)));
        self.configurations
            .borrow_mut()
            .push((store, configuration.clone()));
        configuration
    }
}

/// What the verdict (`verdict::of`) gave a round's crate generic uses:
/// the instances the next round runs from source, and each use the build
/// holds at a trait's stand-in, by its index in the uses and the
/// positions of its types there.
#[derive(Debug, Default)]
pub(crate) struct Decided {
    pub(crate) instances: Vec<Instance>,
    pub(crate) stand_ins: Vec<(usize, Box<[usize]>)>,
}

/// Each of `uses` at type arguments, as `build` decides it (D1186.1): the
/// instances whose verdict runs them from source, and the uses it holds
/// at a stand-in. The crates' indexes are kept where `store` finds, which
/// it is asked only when a verdict turns on a use's source form.
pub(crate) fn of_uses(
    program: &Program,
    uses: &[ImportedUse],
    store: impl FnOnce() -> Option<PathBuf>,
    build: &verdict::Build<'_>,
) -> Decided {
    // One line per use under `RAWR_TRACE_USES=1`, and one for the pass
    // under `RAWR_VERBOSE=1` (#2698): a save decides thousands.
    let trace = std::env::var_os("RAWR_TRACE_USES").is_some_and(|trace| trace == "1");
    let mut tally = Tally::default();
    let mut store = Some(store);
    let mut configuration = None;
    let mut decided = Decided::default();
    for (at, using) in uses.iter().enumerate() {
        if using.types.is_empty() {
            continue;
        }
        let path = item_path(using);
        let mut item = None;
        let verdict = verdict::of(using, build, || {
            let configuration = configuration.get_or_insert_with(|| {
                program.configuration(store.take().and_then(|store| store()))
            });
            item = configuration
                .as_ref()
                .and_then(|configuration| configuration.item(&path, namespace(&using.selector)));
            item.as_ref().is_some_and(|item| item.from_source)
        });
        tally.count(&verdict);
        if trace {
            eprintln!(
                "rawr: crate use {} at {:?} ({} functions, {} slots{}): {}",
                using.path,
                using.types,
                using.functions.len(),
                using.slots.len(),
                if using.callable { ", callable" } else { "" },
                match &verdict {
                    verdict::Verdict::Native => "native",
                    verdict::Verdict::StandIn(_) => "at a stand-in",
                    verdict::Verdict::Source(why) => why.says(),
                    verdict::Verdict::Refused => "refused",
                }
            );
        }
        match verdict {
            verdict::Verdict::Source(_) => {
                let (Some(item), Some(Some(configuration))) = (item, &configuration) else {
                    continue;
                };
                let module = configuration
                    .module_path(&item, &path)
                    .into_iter()
                    .map(ImmutableString::from)
                    .collect();
                decided.instances.push(Instance {
                    item,
                    module,
                    types: using.types.clone(),
                    source: using.source,
                    span: using.span,
                });
            }
            verdict::Verdict::StandIn(positions) => decided.stand_ins.push((at, positions)),
            verdict::Verdict::Native | verdict::Verdict::Refused => {}
        }
    }
    if rawr_resolve::miss::verbose() {
        eprintln!(
            "rawr: {} crate uses at type arguments decided: {} native, {} at a stand-in, {} \
             from source, {} refused (each under RAWR_TRACE_USES=1)",
            tally.native + tally.stand_in + tally.source + tally.refused,
            tally.native,
            tally.stand_in,
            tally.source,
            tally.refused
        );
    }
    decided
}

/// How many uses `of_uses` decided each way, which `RAWR_VERBOSE` says.
#[derive(Default)]
struct Tally {
    native: usize,
    stand_in: usize,
    source: usize,
    refused: usize,
}

impl Tally {
    fn count(&mut self, verdict: &verdict::Verdict) {
        let counted = match verdict {
            verdict::Verdict::Native => &mut self.native,
            verdict::Verdict::StandIn(_) => &mut self.stand_in,
            verdict::Verdict::Source(_) => &mut self.source,
            verdict::Verdict::Refused => &mut self.refused,
        };
        *counted += 1;
    }
}

/// The crates' index a resolution asks of a path no facade holds an item
/// at (D1186.2): whether it names a crate's generic function, which then
/// runs from its source whatever declared it. The index is read the first
/// time a resolution asks it.
pub(crate) struct Index {
    program: Rc<Program>,
    configuration: std::cell::OnceCell<Option<Rc<Configuration>>>,
}

impl Index {
    /// The index of the program `graph` loaded, when it is a Cargo
    /// package's.
    pub(crate) fn of(graph: &crate::Graph) -> Option<Self> {
        Some(Self {
            program: graph.crate_program()?,
            configuration: std::cell::OnceCell::new(),
        })
    }

    /// Whether `path`, from the program's root, names a crate's function
    /// that runs from source: a generic one, of no impl.
    pub(crate) fn source_function(&self, path: &[ImmutableString]) -> bool {
        let path = path.iter().map(ToString::to_string).collect::<Vec<_>>();
        self.configuration
            .get_or_init(|| self.program.configuration(indexes()))
            .as_ref()
            .and_then(|configuration| configuration.item(&path, Namespace::Value))
            .is_some_and(|item| {
                item.from_source
                    && item.impl_.is_none()
                    && item.kind == super::index::package::Kind::Fn
            })
    }
}

impl Index {
    /// The text of the `macro_rules!` macro at `path`, the program's path
    /// to it, as rustc finds it: `#[macro_export]` puts a crate's macro at
    /// its root, as `log::trace!`, which iced_widget's bodies call through
    /// the program's hidden dependency `__rawr_source_log`. `None` when
    /// no crate declares one there.
    pub(crate) fn macro_rules(&self, path: &[ImmutableString]) -> Option<String> {
        let path = path.iter().map(ToString::to_string).collect::<Vec<_>>();
        let configuration = self
            .configuration
            .get_or_init(|| self.program.configuration(indexes()))
            .as_ref()?;
        let Some(found) = configuration
            .item(&path, Namespace::Macro)
            .filter(|item| item.kind == super::index::package::Kind::Macro)
        else {
            // A crate module's re-export of std's macro is std's macro,
            // as rustc resolves it: its rules call it at its std path.
            let std = configuration.std_macro(&path)?.join("::");
            let name = path.last()?;
            return Some(format!(
                "macro_rules! {name} {{ ($($tokens:tt)*) => {{ {std}!($($tokens)*) }}; }}"
            ));
        };
        let text = configuration.text(&found)?;
        let written = text.get(found.bytes.clone())?;
        // The definition from its keyword, past its attributes.
        let start = written.find("macro_rules")?;
        Some(written[start..].to_owned())
    }
}

/// The store of the crates' indexes the owner's checks keep, which the
/// owner names as it spawns the runner. With none, a runner reads them
/// from the crates' sources.
pub(crate) fn indexes() -> Option<PathBuf> {
    std::env::var_os("RAWR_CRATE_INDEXES").map(PathBuf::from)
}

/// The verdict a compile's reveal asks of each crate generic use a body
/// makes at type arguments (D1186.1, D1186.2), against the build the
/// compile is for: `coverage`, with `registry` saying which types are
/// resident. A use it runs from source lowers to the program module of
/// the crate module that declares its item; every other stays native.
/// The crates' indexes are read once, the first time a verdict turns on
/// a use's source form.
pub(crate) struct Boundary<'a> {
    /// What resolves a piece the reveal appends, as the source it is
    /// given (D1187.2): none where the compile keeps no scope.
    pieces: Option<&'a Pieces<'a>>,
    program: &'a Program,
    store: &'a dyn Fn() -> Option<PathBuf>,
    coverage: verdict::Coverage<'a>,
    registry: &'a rawr_runtime::host::Registry,
    configuration: std::cell::OnceCell<Option<Rc<Configuration>>>,
    /// What the compile reads of its crates' template rows (D1188.1).
    templates: super::template::save::Save,
    /// What the compile read of each module's text.
    texts: ModuleTexts,
    /// The piece last resolved for the reveal, which joins `joined` once
    /// the program admits it (`Sourcing::admitted`).
    building: std::cell::RefCell<Option<Joined>>,
    /// Each piece the program admitted, in order, which a runner whose
    /// compile succeeds carries (D1165.1).
    joined: std::cell::RefCell<Vec<Joined>>,
    /// Each crate type the runner carries whose piece this compile couldn't
    /// join at its start, by its path, which its reveal joins again
    /// (`Sourcing::carried`).
    carried: Vec<ImmutableString>,
    /// What the verdict gave each use a round asked about.
    decisions: std::cell::RefCell<BTreeMap<Asked, Rc<Decision>>>,
    /// Where the program would declare each crate item a round named by its
    /// path (`Sourcing::declared`).
    declarations: std::cell::RefCell<BTreeMap<ImmutableString, Option<rawr_lower::Declared>>>,
    /// Whether the piece last resolved is an inline module's that comes
    /// before its need's own (`Sourcing::more`).
    more: std::cell::Cell<bool>,
}

/// What a verdict turns on beside the frozen build (D1186.1): the use, but
/// for where a body writes it, and the program impls that cross with its
/// types. Each round of a reveal asks again about the uses of every body it
/// reads, so a use an earlier round decided keeps its answer.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Asked {
    using: ImportedUse,
    impls: Box<[ScriptImpl]>,
}

impl Asked {
    fn new(using: &ImportedUse, impls: Box<[ScriptImpl]>) -> Self {
        let mut using = ImportedUse {
            source: rawr_runtime::program::source::Id::ROOT,
            span: Span::NONE,
            ..using.clone()
        };
        for function in &mut using.functions {
            function.span = Span::NONE;
        }
        for mapper in &mut using.mappers {
            mapper.span = Span::NONE;
        }
        Self { using, impls }
    }
}

/// What a verdict means for the reveal that asked it.
#[derive(Default)]
struct Decision {
    /// Where the program declares the use's item when it runs from source.
    source: Option<rawr_lower::Declared>,
    /// Each crate type the use gives where the build holds it at a trait's
    /// stand-in.
    stand_ins: Vec<ImmutableString>,
}

/// A piece a runner's successful compile joined (D1186.3, D1187.3), which
/// each of its later compiles joins before its reveal: at the place it
/// ran and in the form it ran in, so a live value of a type it declares
/// keeps its type, and a save's program matches the last one's
/// (D1165.1, D1165.4).
#[derive(Clone)]
pub(crate) struct Joined {
    text: crate::resolution::PieceText,
    /// The crate type it joined for, by its path, which a compile that
    /// can't join the piece at its start needs again (`Sourcing::carried`).
    ty: Option<ImmutableString>,
}

impl Joined {
    /// Whether `other` is a piece of the same item of the same module.
    fn same(&self, other: &Self) -> bool {
        self.text.identity == other.text.identity && self.text.module == other.text.module
    }

    /// `carried` with `joined` after it, each one of the same item as one
    /// of `joined` left out: a piece a compile joined again replaces the
    /// one it couldn't join.
    pub(crate) fn carry(carried: &mut Vec<Self>, joined: &[Self]) {
        carried.retain(|piece| !joined.iter().any(|other| piece.same(other)));
        carried.extend(joined.iter().cloned());
    }

    /// Join each of `carried`, in order, to `program` before its reveal,
    /// each resolved by `pieces` as the program's next source and checked
    /// by `Program::append_piece` against `host` (D1187.3): what the
    /// runner's earlier compiles joined is the program's from its start,
    /// at the places it ran (D1165.4). The crate type of each piece the
    /// program refuses, as one whose items it now declares, by its path,
    /// for the reveal to join again.
    pub(crate) fn join(
        carried: &[Self],
        program: &mut rawr_resolve::Program,
        pieces: &Pieces<'_>,
        host: &rawr_runtime::host::Registry,
    ) -> Vec<ImmutableString> {
        let mut unjoined = Vec::new();
        for joined in carried {
            let source = crate::source::Id::from_index(program.source().len());
            let admitted = pieces(source, joined.text.clone())
                .is_some_and(|piece| program.append_piece(piece, host).is_ok());
            if !admitted {
                if rawr_resolve::miss::verbose() {
                    eprintln!(
                        "rawr: the carried piece of `{}` doesn't join the program at its start",
                        joined.text.identity
                    );
                }
                unjoined.extend(joined.ty.clone());
            }
        }
        unjoined
    }
}

impl<'a> Boundary<'a> {
    pub(crate) fn new(
        program: &'a Program,
        store: &'a dyn Fn() -> Option<PathBuf>,
        coverage: verdict::Coverage<'a>,
        registry: &'a rawr_runtime::host::Registry,
    ) -> Self {
        debug_assert!(
            !matches!(coverage, verdict::Coverage::Prepared(_)),
            "a prepared set holds each use with its place, which `Asked` leaves out"
        );
        Self {
            pieces: None,
            program,
            store,
            coverage,
            registry,
            configuration: std::cell::OnceCell::new(),
            templates: super::template::save::Save::default(),
            texts: ModuleTexts::default(),
            building: std::cell::RefCell::default(),
            joined: std::cell::RefCell::default(),
            carried: Vec::new(),
            decisions: std::cell::RefCell::default(),
            declarations: std::cell::RefCell::default(),
            more: std::cell::Cell::new(false),
        }
    }

    /// What the verdict gives `using`, `impls` being the program's impls of
    /// crate traits and `program` the program the use's source is in.
    fn decision(
        &self,
        using: &ImportedUse,
        impls: &[rawr_lower::NativeImpl],
        program: &str,
    ) -> Rc<Decision> {
        let asked = Asked::new(
            using,
            crate::import::crossing_impls(&using.types, impls, program),
        );
        if let Some(decided) = self.decisions.borrow().get(&asked) {
            return Rc::clone(decided);
        }
        let decision = Rc::new(self.decide(&asked));
        self.decisions
            .borrow_mut()
            .insert(asked, Rc::clone(&decision));
        decision
    }

    fn decide(&self, asked: &Asked) -> Decision {
        let Asked { using, impls } = asked;
        // The native type a program callable's output crosses as its
        // bound's stand-in where the running build holds no row of it, as
        // a save's view that first gives a scroller: a crate type with a
        // source form runs from source with its impls, and its value
        // crosses as the stand-in's program value (D1152.5, D1200.2).
        if using.stand_in_row {
            let held = match (&self.coverage, &using.types[..]) {
                (verdict::Coverage::Carrier(carrier), [stand_in, hidden]) => {
                    carrier.holds_row(stand_in, hidden)
                }
                _ => true,
            };
            return Decision {
                stand_ins: if held {
                    Vec::new()
                } else {
                    stood_in(using, &[1], self.registry)
                },
                ..Decision::default()
            };
        }
        let crossing = |_: &ImportedUse| impls.clone();
        let resident = |using: &ImportedUse| resident(using, self.registry);
        let build = verdict::Build::new(self.coverage, &crossing, &resident);
        let mut path = item_path(using);
        let mut item = None;
        let verdict = verdict::of(using, &build, || {
            item = self
                .configuration
                .get_or_init(|| self.program.configuration((self.store)()))
                .as_ref()
                .and_then(|configuration| configuration.item(&path, namespace(&using.selector)));
            if item.is_none()
                && let Some(selected) = self.trait_member(using)
            {
                let (selected, at) = match selected {
                    TraitMember::Written(found, at) => (Rc::new(found.fetched), at),
                    TraitMember::Provided(provided, at) => (provided, at),
                };
                item = Some(selected);
                path = at;
            }
            item.as_ref().is_some_and(|item| item.from_source)
        });
        match verdict {
            verdict::Verdict::Source(_) => Decision {
                source: item.and_then(|item| self.declaration(&item, &path)),
                ..Decision::default()
            },
            verdict::Verdict::StandIn(positions) => Decision {
                stand_ins: stood_in(using, &positions, self.registry),
                ..Decision::default()
            },
            verdict::Verdict::Native | verdict::Verdict::Refused => Decision::default(),
        }
    }

    /// What a method use of a crate type that calls a trait's member runs
    /// from source (D1197.2): the member the type's impl of the trait
    /// writes, as iced_core's `impl<R> Focusable for text::Input<R>` writes
    /// `is_focused`, or the trait's provided one where the impl leaves it
    /// to the trait, as iced's fallback renderer leaves
    /// `Renderer::with_layer` to iced_core's. Each comes with the program's
    /// path to it: the written member's over its impl's stand-in owner
    /// ([`Self::impl_member`]). The build's item at the use's path names
    /// its trait (`Definition::trait_of`). `None` for any other use.
    fn trait_member(&self, using: &ImportedUse) -> Option<TraitMember> {
        if !matches!(using.selector, Selector::Method { .. }) {
            return None;
        }
        let (owner, member) = using.path.rsplit_once("::")?;
        let identity = self
            .registry
            .overloads(&using.path)?
            .iter()
            .find_map(|item| item.trait_of().copied())?;
        let paths = self
            .registry
            .trait_paths(&identity)
            .iter()
            .map(|path| {
                path.to_string()
                    .split("::")
                    .map(String::from)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        let configuration = self.configuration()?;
        let mut path = resolved_path(paths, |path| {
            configuration.item(path, Namespace::Type).is_some()
        })?;
        if let super::fetch::Selected::Written(found) =
            configuration.impl_member(&path, owner, member)?
        {
            // The function over the impl's owner takes a parameter only the
            // trait's arguments name from no argument of the call, which
            // rustc fixes by the bound the use is through (E0282 at the
            // call): the use stays where the build holds it.
            if found.trait_only {
                return None;
            }
            let at = over_owner(&path, &found, member)?;
            return Some(TraitMember::Written(found, at));
        }
        path.push(member.to_owned());
        let item = configuration
            .item(&path, Namespace::Value)
            .filter(|item| item.from_source)?;
        Some(TraitMember::Provided(item, path))
    }

    /// The boundary of a compile whose reveal joins `carried` again, the
    /// crate types the runner carries whose pieces didn't join the program
    /// at its start ([`Joined::join`]).
    pub(crate) fn with_carried(self, carried: Vec<ImmutableString>) -> Self {
        Self { carried, ..self }
    }

    /// Each piece the program admitted, in order: a crate item run from
    /// source belongs to the runner, so a later save joins it at its
    /// start, as a live value of a type it declares needs (D1165.1).
    pub(crate) fn joined(&self) -> Vec<Joined> {
        self.joined.take()
    }

    /// `text` resolved by `pieces` as the program's next source, `source`,
    /// kept as the piece the reveal is building, for the crate type `ty`
    /// when it joins for one, which joins `joined` once the program admits
    /// it.
    fn build(
        &self,
        pieces: &Pieces<'_>,
        source: crate::source::Id,
        text: crate::resolution::PieceText,
        ty: Option<ImmutableString>,
    ) -> Option<rawr_resolve::append::Piece> {
        let built = pieces(source, text.clone());
        *self.building.borrow_mut() = built.as_ref().map(|_| Joined { text, ty });
        built
    }

    /// This boundary, appending each piece the reveal needs through
    /// `pieces` (D1187.3).
    pub(crate) fn with_pieces(self, pieces: &'a Pieces<'a>) -> Self {
        Self {
            pieces: Some(pieces),
            ..self
        }
    }

    /// The configuration of the program's crates, read once.
    fn configuration(&self) -> Option<&Configuration> {
        self.configuration
            .get_or_init(|| {
                let configuration = self.program.configuration((self.store)())?;
                // The linked crates' template rows fill off the save's path
                // (D1188.1).
                super::template::fill_in_background(
                    self.program.manifest(),
                    self.program
                        .modules()
                        .into_iter()
                        .map(|(path, file, text)| (path, file, text.to_owned()))
                        .collect(),
                    super::template::linked(configuration.crates(), self.program.manifest()),
                );
                Some(configuration)
            })
            .as_deref()
    }

    /// Where the program declares `item`, the crate function or member of
    /// an inherent impl the program's `path` names, by its program module
    /// ([`super::fetch::ProgramModule`]), whatever path names it: a
    /// member is the method of its owner's inherent trait the module gives
    /// it, or the function over its owner a piece declares (D1187.1,
    /// D1187.3).
    fn declaration(&self, item: &Fetched, path: &[String]) -> Option<rawr_lower::Declared> {
        let program = self.configuration()?.program_module(item, path);
        Some(match item.impl_ {
            Some(_) => {
                let (name, owner) = path.split_last()?;
                let (owner, _) = owner.split_last()?;
                rawr_lower::Declared::Method {
                    owner: rawr_runtime::host::path::public(&program.item(owner))
                        .as_ref()
                        .into(),
                    name: name.as_str().into(),
                }
            }
            // A trait's provided member is the function over its `Self`
            // its program module declares (`naming::provided`).
            None => rawr_lower::Declared::Function {
                module: program.name(),
                name: match provided_member(item) {
                    Some((trait_name, member)) => {
                        rawr_runtime::naming::provided(trait_name, member).into()
                    }
                    None => item.canonical.name.as_str().into(),
                },
            },
        })
    }

    /// The piece of its crate module's program module that declares the
    /// crate type at `path`, a use's at a trait's stand-in, with its
    /// inherent and trait impls and what their bodies need of the module
    /// that the build doesn't hold (D1152.5, D1186 (d)): one batch
    /// `Program::append_piece` checks. `None` when the type has no source
    /// form, or `program` declares it already.
    fn type_piece(
        &self,
        pieces: &Pieces<'_>,
        path: &str,
        program: &rawr_resolve::Program,
    ) -> Option<rawr_resolve::append::Piece> {
        let path = path.split("::").map(String::from).collect::<Vec<_>>();
        let configuration = self.configuration()?;
        let item = configuration
            .item(&path, Namespace::Type)
            .filter(|item| item.from_source)?;
        let name = item.canonical.name.as_str();
        let program_module = configuration.program_module(&item, &path);
        let declaring = program_module.name();
        if declares_type(program, &declaring, name) {
            return None;
        }
        let text = configuration.module_text(&item)?;
        let held = Held::new(program_module.path(), self.registry);
        let read = self.texts.read(&text);
        let aliases = &read.aliases;
        let earlier_aliases = declared_aliases(program, &declaring, &self.texts);
        let needs = |sibling: Named<'_>| {
            let at = program_module.item(sibling.name);
            match sibling.kind {
                Sibling::Function => {
                    !holds_value(&at, self.registry)
                        && !declares_function(program, &declaring, sibling.name)
                }
                // An alias is the piece's as its module writes it, as a
                // function's piece holds it (`Boundary::piece`).
                Sibling::Type if aliases.contains_key(sibling.name) => {
                    !earlier_aliases.contains(sibling.name)
                }
                Sibling::Type => {
                    !held.type_(sibling.name, || {
                        resident_type(&at, self.registry)
                            .then_some(None)
                            .or_else(|| {
                                self.resident(configuration, (&item, &path), sibling.name)
                                    .map(Some)
                            })
                    }) && !declares_type(program, &declaring, sibling.name)
                }
                // A module the build holds no module at, as a private
                // inline one, runs from source in the piece with its items.
                Sibling::Module => !matches!(
                    self.registry.entry(&at),
                    Some(
                        rawr_runtime::host::Entry::Module
                            | rawr_runtime::host::Entry::ModuleItem(_)
                    )
                ),
            }
        };
        let closure = Closure::of(&text, Root::Type(name), needs);
        // A resident generic of another module that a field of the
        // piece's types holds at one of them joins first: the build holds
        // it at no instance whose argument is a type only this piece
        // declares, so it runs from source there from birth (D1152.5), and
        // the field names the type the piece's bodies build (D1187.5), as
        // `overlay::menu`'s private `Overlay` holds a `Scrollable` of its
        // `List`.
        let joining = closure
            .types
            .iter()
            .copied()
            .chain(std::iter::once(name))
            .collect::<BTreeSet<_>>();
        for held_type in field_generics(&text, &joining) {
            let Some(joined) = path
                .first()
                .and_then(|root| self.joined_type(configuration, (&item, root), &held_type))
            else {
                continue;
            };
            if let Some(piece) = self.type_piece(pieces, &joined, program) {
                self.more.set(true);
                return Some(piece);
            }
        }
        if rawr_resolve::miss::verbose() {
            eprintln!(
                "rawr: crate type {} is first used at a stand-in: it joins the compile with \
                 its impls",
                path.join("::")
            );
        }
        let module = configuration.module_path(&item, &path);
        // Each module the crate module declares inline that the type's
        // bodies name joins first, as a piece of its own program module,
        // so the type's piece reaches its items through it.
        let module_path = module
            .iter()
            .map(|segment| segment.as_str().into())
            .collect::<Box<[ImmutableString]>>();
        let opened = Opened {
            item: &item,
            module: &module,
            text: &text,
            held: &held,
            program_module: &program_module,
            aliases,
        };
        for child in &closure.modules {
            if let Some(piece) = self.inline_prelude(pieces, program, &opened, child, needs) {
                self.more.set(true);
                return Some(piece);
            }
            if let Some(piece) = self.inline_piece(pieces, (&item, &module), &text, child, program)
            {
                self.more.set(true);
                return Some(piece);
            }
        }
        let declares = closure
            .functions
            .iter()
            .chain(
                closure
                    .types
                    .iter()
                    .filter(|name| !aliases.contains_key(**name)),
            )
            .copied()
            .collect();
        let mut written = held.piece(&text, program_module.path(), &declares);
        for (alias, bytes) in aliases {
            if closure.types.contains(alias.as_str()) {
                written.push('\n');
                written.push_str(&text[bytes.clone()]);
                written.push('\n');
            }
        }
        self.build(
            pieces,
            crate::source::Id::from_index(program.source().len()),
            crate::resolution::PieceText {
                module: declaring,
                path: module_path,
                identity: format!("{}#{}", item.file.display(), name),
                text: written,
            },
            Some(path.join("::").into()),
        )
    }

    /// The path the build's registry names the struct at that `written`,
    /// read in the scope of `from`'s module, names, where it runs from
    /// source and the build holds it natively (as [`Self::built`] names a
    /// type it joins). `root` is the program's name of the crate's root.
    fn joined_type(
        &self,
        configuration: &Configuration,
        (from, root): (&Fetched, &String),
        written: &[String],
    ) -> Option<String> {
        let ty = configuration
            .type_in(from, written)
            .filter(|ty| ty.from_source && ty.kind == super::index::package::Kind::Struct)?;
        let spelled = std::iter::once(root)
            .chain(&ty.canonical.module)
            .chain(std::iter::once(&ty.canonical.name))
            .cloned()
            .collect::<Vec<_>>();
        let at = self.resident(configuration, (&ty, &spelled), &ty.canonical.name)?;
        let identity = self
            .registry
            .type_(&rawr_runtime::host::path::public(&at))?
            .identity()
            .imported()
            .copied()?;
        Some(self.registry.imported_type_name(&identity)?.to_string())
    }

    /// The piece of the crate module `opened` that declares what its inline
    /// module `child` names of it that only a piece declares, which joins
    /// before the inline module, so its items reach them through `super::`:
    /// each function and type `needs` asks for, as `internals` names
    /// `scrollable`'s `Axis`, and each alias, as log's private module that
    /// declares `KVs` names `super::Key` of `__private_api`. `None` when it
    /// names none, or the piece joined already.
    fn inline_prelude(
        &self,
        pieces: &Pieces<'_>,
        program: &rawr_resolve::Program,
        opened: &Opened<'_>,
        child: &str,
        needs: impl Fn(Named<'_>) -> bool,
    ) -> Option<rawr_resolve::append::Piece> {
        let body = inline_body(opened.text, child)?;
        let prelude = Closure::of(opened.text, Root::Member(body), needs);
        let (named_aliases, types): (Vec<_>, Vec<_>) = prelude
            .types
            .iter()
            .partition(|name| opened.aliases.contains_key(**name));
        let declares = prelude
            .functions
            .iter()
            .chain(types)
            .copied()
            .collect::<BTreeSet<_>>();
        let identity = format!("{}#mod {child} names", opened.item.file.display());
        if (declares.is_empty() && named_aliases.is_empty()) || self.has_joined(&identity) {
            return None;
        }
        let mut text = opened
            .held
            .piece(opened.text, opened.program_module.path(), &declares);
        for alias in named_aliases {
            if let Some(bytes) = opened.aliases.get(*alias) {
                text.push('\n');
                text.push_str(&opened.text[bytes.clone()]);
                text.push('\n');
            }
        }
        self.build(
            pieces,
            crate::source::Id::from_index(program.source().len()),
            crate::resolution::PieceText {
                module: opened.program_module.name(),
                path: opened
                    .module
                    .iter()
                    .map(|segment| segment.as_str().into())
                    .collect(),
                identity,
                text,
            },
            None,
        )
    }

    /// The piece of the module `child` the crate module of `parent`, whose
    /// text is `text` and whose path is `module`, declares inline, which
    /// the build holds no module at, as iced_widget's `pub(super) mod
    /// internals` of `scrollable`: every item of it, at its places in the
    /// file. Each runs from source, as no other crate names the module
    /// (D1197.2, D1143.1). `None` when a piece of it joined already, or it
    /// declares no item to find it by.
    fn inline_piece(
        &self,
        pieces: &Pieces<'_>,
        (parent, module): (&Fetched, &[String]),
        text: &str,
        child: &str,
        program: &rawr_resolve::Program,
    ) -> Option<rawr_resolve::append::Piece> {
        use rawr_resolve::project::polyglot::{module_items, placed};
        let identity = format!("{}#mod {child}", parent.file.display());
        if self.has_joined(&identity) {
            return None;
        }
        let configuration = self.configuration()?;
        let tokens = placed(text);
        let bytes = inline_body(text, child)?;
        let first = tokens.partition_point(|(_, at)| *at < bytes.start);
        let last = tokens.partition_point(|(_, at)| *at < bytes.end);
        let names = module_items(text, &tokens[first..last])
            .into_iter()
            .filter_map(|item| Some((item.keyword, item.name?)))
            .collect::<Vec<_>>();
        let within = |name: &str| vec![child.to_owned(), name.to_owned()];
        // An item of it, found from its parent's scope, which reads past
        // the module's restricted visibility as its crate does.
        let (name, found) = names.iter().find_map(|(keyword, name)| {
            let found = match *keyword {
                "struct" | "enum" | "union" => configuration.type_in(parent, &within(name)),
                "fn" => configuration.function_in(parent, &within(name)),
                // A private module's trait, as log's `KVs` (`PrivateTrait`).
                "trait" => configuration.trait_in(parent, &within(name)),
                _ => None,
            }?;
            Some((*name, found))
        })?;
        let path = module
            .iter()
            .cloned()
            .chain([child.to_owned(), name.to_owned()])
            .collect::<Vec<_>>();
        let program_module = configuration.program_module(&found, &path);
        self.build(
            pieces,
            crate::source::Id::from_index(program.source().len()),
            crate::resolution::PieceText {
                module: program_module.name(),
                path: configuration
                    .module_path(&found, &path)
                    .iter()
                    .map(|segment| segment.as_str().into())
                    .collect(),
                identity,
                text: configuration.module_text(&found)?.to_string(),
            },
            None,
        )
    }

    /// Whether a piece of `identity` joined the program already.
    fn has_joined(&self, identity: &str) -> bool {
        self.joined
            .borrow()
            .iter()
            .any(|joined| joined.text.identity == identity)
    }

    /// Where the build holds the type `name` of the crate module of `item`,
    /// which the program names at `path`, natively, at that module or
    /// where an ancestor re-exports it (`Configuration::type_paths`):
    /// resident, so a piece never declares it again (D1156.1).
    fn resident(
        &self,
        configuration: &Configuration,
        (item, path): (&Fetched, &[String]),
        name: &str,
    ) -> Option<String> {
        configuration
            .type_paths(item, path, name)
            .into_iter()
            .find(|at| resident_type(at, self.registry))
    }

    /// Each struct literal's path the body of `item`, the function at
    /// `path`, writes ([`literal_paths`]), beside the body that writes it:
    /// its own, and where its path names its owner, that of each member
    /// of its owner's impls it calls as `Self::name(..)`, and theirs, as
    /// iced_widget's `Scrollable::new` builds its value through
    /// `Self::with_direction`, whose literal it is.
    fn built_literals(
        &self,
        configuration: &Configuration,
        item: &Rc<Fetched>,
        path: &[String],
        named_owner: bool,
    ) -> Vec<(Rc<Fetched>, Vec<String>)> {
        let mut bodies = vec![Rc::clone(item)];
        let mut found = Vec::new();
        let mut index = 0;
        while let Some(body) = bodies.get(index).map(Rc::clone) {
            index += 1;
            let Some(text) = configuration.text(&body) else {
                continue;
            };
            found.extend(
                literal_paths(&text, body.bytes.clone())
                    .into_iter()
                    .map(|written| (Rc::clone(&body), written)),
            );
            let Some((_, owner)) = path.split_last().filter(|_| named_owner) else {
                continue;
            };
            if body.impl_.is_none() {
                continue;
            }
            for name in own_calls(&text, body.bytes.clone()) {
                let mut callee = owner.to_vec();
                callee.push(name);
                let Some(called) = self.source_item(&callee, Namespace::Value) else {
                    continue;
                };
                if !bodies
                    .iter()
                    .any(|seen| seen.file == called.file && seen.bytes == called.bytes)
                {
                    bodies.push(called);
                }
            }
        }
        found
    }

    /// Each crate struct whose literal the body of `need`'s item writes,
    /// where the build holds it nowhere, by the path the build's registry
    /// names it at (`Sourcing::built_types`). A literal of the struct the
    /// body's impl is for may name it `Self`. A runner's compile alone
    /// asks: with no carrier, nothing says where the build holds a type.
    fn built(&self, need: &rawr_lower::Need) -> Option<Vec<ImmutableString>> {
        let verdict::Coverage::Carrier(carrier) = &self.coverage else {
            return None;
        };
        self.pieces?;
        let configuration = self.configuration()?;
        // The item, its path, and whether its path names its owner before
        // its name, as an inherent member's does; a trait impl's member is
        // named over the impl's stand-in owner.
        let (item, path, named_owner) = match need {
            rawr_lower::Need::Type(_) => return None,
            rawr_lower::Need::Use(using) => {
                let path = item_path(using);
                (
                    self.source_item(&path, namespace(&using.selector))?,
                    path,
                    true,
                )
            }
            rawr_lower::Need::Path(path) => match self.impl_member(path) {
                Some(ImplMemberPath::Written(found, segments)) => {
                    (Rc::new(found.fetched.clone()), segments, false)
                }
                Some(ImplMemberPath::Default(_)) => return None,
                None => {
                    let path = path.split("::").map(String::from).collect::<Vec<_>>();
                    (self.source_item(&path, Namespace::Value)?, path, true)
                }
            },
        };
        let owner = || {
            let (_, owner) = path.split_last()?;
            configuration.item(owner, Namespace::Type)
        };
        // A use at type arguments that runs from source is one the build
        // holds no native code of at them: where its body builds its own
        // type, the build holds that type nowhere there either, whatever
        // other instance it holds, as M1's floor holds iced_widget's
        // `Scrollable` at an element and `overlay::menu`'s `Overlay::new`
        // builds one of its private `List` (D1152.5). A body that returns
        // the type by its bare name builds it at its defaults instead, as
        // iced_core's `Preedit<T>::to_owned` returns `Preedit`, a
        // `Preedit<String>`.
        let at_instance = matches!(need, rawr_lower::Need::Use(using)
            if !using.types.is_empty() && !using.open);
        let mut joins = Vec::new();
        for (body, written) in self.built_literals(configuration, &item, &path, named_owner) {
            let ty = match written.as_slice() {
                [only] if only == "Self" => {
                    body.impl_.filter(|_| named_owner).and_then(|_| owner())
                }
                _ => configuration.type_in(&body, &written).map(Rc::new),
            };
            let Some(ty) =
                ty.filter(|ty| ty.from_source && ty.kind == super::index::package::Kind::Struct)
            else {
                continue;
            };
            let own = at_instance
                && owner().is_some_and(|owner| owner.canonical == ty.canonical)
                && !configuration.text(&body).is_some_and(|text| {
                    returns_bare(&text, body.bytes.clone(), &ty.canonical.name)
                });
            let name = ty.canonical.name.as_str();
            let spelled = path
                .iter()
                .take(1)
                .chain(&ty.canonical.module)
                .chain(std::iter::once(&ty.canonical.name))
                .cloned()
                .collect::<Vec<_>>();
            let Some(at) = self.resident(configuration, (&ty, &spelled), name) else {
                continue;
            };
            if !own && !held_nowhere((configuration, self.registry, carrier), &ty, &at) {
                continue;
            }
            let Some(joined) = self
                .registry
                .type_(&rawr_runtime::host::path::public(&at))
                .and_then(|definition| definition.identity().imported().copied())
                .and_then(|identity| self.registry.imported_type_name(&identity))
            else {
                continue;
            };
            if rawr_resolve::miss::verbose() {
                eprintln!(
                    "rawr: `{}` builds {joined}, which the running build holds nowhere: the \
                     type joins before it, from source from birth",
                    path.join("::")
                );
            }
            if !joins.contains(&joined) {
                joins.push(joined);
            }
        }
        Some(joins)
    }

    /// The crate type the crate function at `path`, which no facade holds,
    /// writes as its result at its own type parameters, by the path the
    /// build's registry names it at (as [`stood_in`] names a type), where
    /// it has a source form and the build holds it natively.
    ///
    /// The function runs from source at every instance, and no round knows
    /// the instance of its call before the function's declaration types
    /// the call, so waiting for the instance would never end. Its value is
    /// one its body builds, so the type joins before the function's piece
    /// and both name the program's type. Were it to join later, as a use of
    /// the value at a trait's stand-in found it, the piece already appended
    /// would name the resident type in its signature and the joined one in
    /// its body (D1187.5, #2698).
    fn result_type(&self, path: &[String]) -> Option<ImmutableString> {
        let item = self.source_item(path, Namespace::Value)?;
        if item.impl_.is_some() || provided_member(&item).is_some() {
            return None;
        }
        let configuration = self.configuration()?;
        let text = configuration.text(&item)?;
        let written = written_result(&text, item.bytes.clone())?;
        let ty = configuration
            .type_in(&item, &written)
            .filter(|ty| ty.from_source)?;
        let name = ty.canonical.name.as_str();
        let spelled = path
            .iter()
            .take(1)
            .chain(&ty.canonical.module)
            .chain(std::iter::once(&ty.canonical.name))
            .cloned()
            .collect::<Vec<_>>();
        let identity = configuration
            .type_paths(&ty, &spelled, name)
            .into_iter()
            .find_map(|at| {
                self.registry
                    .type_(&rawr_runtime::host::path::public(&at))?
                    .identity()
                    .imported()
                    .copied()
            })?;
        let joins = self.registry.imported_type_name(&identity)?;
        if rawr_resolve::miss::verbose() {
            eprintln!(
                "rawr: `{}`, which no facade holds, gives {joins} at its own type parameters: \
                 the type joins before the function",
                path.join("::")
            );
        }
        Some(joins)
    }

    /// Whether the build holds `item`, a member of an inherent impl the
    /// program names at `path`, where an ancestor of its owner's module
    /// re-exports the owner (`Configuration::type_paths`), as iced_core's
    /// root holds `Size::align` where a from-source body names it through
    /// the private module `size`: its call is native, never a piece
    /// (D1156.1).
    fn held_member(&self, item: &Fetched, path: &[String]) -> bool {
        if item.impl_.is_none() {
            return false;
        }
        let Some((member, owner_path)) = path.split_last() else {
            return false;
        };
        let (Some(configuration), Some(owner_name)) = (self.configuration(), owner_path.last())
        else {
            return false;
        };
        let Some(owner) = configuration.item(owner_path, Namespace::Type) else {
            return false;
        };
        let held = configuration
            .type_paths(&owner, owner_path, owner_name)
            .into_iter()
            .find(|at| holds_value(&format!("{at}::{member}"), self.registry));
        if let Some(at) = &held
            && rawr_resolve::miss::verbose()
        {
            eprintln!(
                "rawr: `{}` is the build's at `{at}::{member}`: its call stays native",
                path.join("::")
            );
        }
        held.is_some()
    }

    /// What the impl a call of a trait's member selects gives it, for
    /// `path`, a lowering's `naming::impl_member` path (D1197.2): the
    /// impl's own member, with the program's path to it over its stand-in
    /// owner (its trait's module's path, then the owner and the member),
    /// or the trait's provided member, by the trait's path and its name,
    /// which a piece declares as the trait's template.
    fn impl_member(&self, path: &str) -> Option<ImplMemberPath> {
        let (self_type, trait_path, member) = rawr_runtime::naming::impl_member_of(path)?;
        let trait_path = trait_path.split("::").map(String::from).collect::<Vec<_>>();
        let found = self
            .configuration()?
            .impl_member(&trait_path, self_type, member);
        if rawr_resolve::miss::verbose() {
            match &found {
                Some(super::fetch::Selected::Written(found)) => eprintln!(
                    "rawr: `{path}` runs from its impl's source, over `{}`",
                    found.owner
                ),
                Some(super::fetch::Selected::Default) => {
                    eprintln!("rawr: `{path}` runs the trait's default from source")
                }
                None => eprintln!("rawr: `{path}` selects no one impl of its trait's crate"),
            }
        }
        let found = match found? {
            super::fetch::Selected::Written(found) => found,
            super::fetch::Selected::Default => {
                return Some(ImplMemberPath::Default(format!(
                    "{}::{member}",
                    trait_path.join("::")
                )));
            }
        };
        let segments = over_owner(&trait_path, &found, member)?;
        Some(ImplMemberPath::Written(found, segments))
    }

    /// The crate function or member of an inherent impl `path` names, from
    /// the program's root, when it runs from source: what a piece declares.
    fn source_item(&self, path: &[String], namespace: Namespace) -> Option<Rc<Fetched>> {
        self.configuration()?
            .item(path, namespace)
            .filter(|item| item.from_source && item.kind == super::index::package::Kind::Fn)
    }
}

/// What resolves a piece of a crate module's program module as the source
/// it is given (`resolution::Scope::piece`).
pub(crate) type Pieces<'a> = dyn Fn(crate::source::Id, crate::resolution::PieceText) -> Option<rawr_resolve::append::Piece>
    + 'a;

impl rawr_lower::Sourcing for Boundary<'_> {
    fn source(
        &self,
        using: &ImportedUse,
        impls: &[rawr_lower::NativeImpl],
        program: &str,
    ) -> Option<rawr_lower::Declared> {
        self.decision(using, impls, program).source.clone()
    }

    fn stand_ins(
        &self,
        using: &ImportedUse,
        impls: &[rawr_lower::NativeImpl],
        program: &str,
    ) -> Vec<ImmutableString> {
        self.decision(using, impls, program).stand_ins.clone()
    }

    fn revealed_types(&self, using: &ImportedUse, hidden: &Type) -> Vec<ImmutableString> {
        let verdict::Coverage::Carrier(carrier) = &self.coverage else {
            return Vec::new();
        };
        let Type::Nominal { definition, .. } = hidden else {
            return Vec::new();
        };
        let identity = rawr_runtime::host::type_def::import::Identity::new(*definition.as_bytes());
        let Some(joins) = self.registry.imported_type_name(&identity) else {
            return Vec::new();
        };
        let path = item_path(using);
        if self.pieces.is_none()
            || self.result_type(&path).as_ref() != Some(&joins)
            || carrier.holds_hidden(hidden)
        {
            return Vec::new();
        }
        if rawr_resolve::miss::verbose() {
            eprintln!(
                "rawr: `{}` gives {joins}, the hidden output no stand-in holds natively: the \
                 type joins before the function",
                path.join("::")
            );
        }
        vec![joins]
    }

    fn built_types(&self, need: &rawr_lower::Need) -> Vec<ImmutableString> {
        self.built(need).unwrap_or_default()
    }

    fn declared(&self, path: &str) -> Option<rawr_lower::Declared> {
        if let Some(known) = self.declarations.borrow().get(path) {
            return known.clone();
        }
        let declared = match self.impl_member(path) {
            Some(ImplMemberPath::Default(provided)) => self.declared(&provided),
            Some(ImplMemberPath::Written(found, segments)) => {
                let program = self
                    .configuration()?
                    .program_module(&found.fetched, &segments);
                let (name, _) = segments.split_last()?;
                Some(rawr_lower::Declared::Method {
                    owner: rawr_runtime::host::path::public(&program.item(&found.owner))
                        .as_ref()
                        .into(),
                    name: name.as_str().into(),
                })
            }
            None => {
                let segments = path.split("::").map(String::from).collect::<Vec<_>>();
                self.source_item(&segments, Namespace::Value)
                    .filter(|item| !self.held_member(item, &segments))
                    .and_then(|item| self.declaration(&item, &segments))
            }
        };
        self.declarations
            .borrow_mut()
            .insert(path.into(), declared.clone());
        declared
    }

    fn fixed(&self, path: &str) -> bool {
        #[cfg(test)]
        if !super::template::tests::batches() {
            return false;
        }
        if self.pieces.is_none() || rawr_runtime::naming::impl_member_of(path).is_some() {
            return false;
        }
        let segments = path.split("::").map(String::from).collect::<Vec<_>>();
        !holds_value(path, self.registry)
            && self
                .source_item(&segments, Namespace::Value)
                .is_some_and(|item| provided_member(&item).is_none())
    }

    fn result_types(&self, path: &str) -> Vec<ImmutableString> {
        if self.pieces.is_none() || rawr_runtime::naming::impl_member_of(path).is_some() {
            return Vec::new();
        }
        let path = path.split("::").map(String::from).collect::<Vec<_>>();
        self.result_type(&path).into_iter().collect()
    }

    fn appends(&self) -> bool {
        self.pieces.is_some()
    }

    fn more(&self) -> bool {
        self.more.get()
    }

    fn carried(&self) -> &[ImmutableString] {
        &self.carried
    }

    fn admitted(&self) {
        if let Some(joined) = self.building.take() {
            if rawr_resolve::miss::verbose() {
                eprintln!(
                    "rawr: the piece of `{}` joins the compile",
                    joined.text.identity
                );
            }
            self.joined.borrow_mut().push(joined);
        }
    }

    fn erased(
        &self,
        key: &rawr_runtime::item::Key,
        program: &rawr_resolve::Program,
    ) -> Option<rawr_lower::Erased> {
        let erased = self.templates.erased(
            self.configuration()?,
            self.program.manifest(),
            (self.registry, program),
            key,
        );
        if super::template::save::audits() {
            self.templates.audit(key, erased);
            return None;
        }
        #[cfg(test)]
        if super::template::tests::audits() {
            super::template::tests::derived(key, erased);
            return None;
        }
        #[cfg(test)]
        if erased.is_some() {
            super::template::tests::decide();
        }
        erased
    }

    fn batch(
        &self,
        roots: &[rawr_lower::Need],
        runs: &mut dyn FnMut(&rawr_lower::Need) -> bool,
    ) -> Vec<rawr_lower::Need> {
        #[cfg(test)]
        if !super::template::tests::batches() {
            return Vec::new();
        }
        if self.pieces.is_none() {
            return Vec::new();
        }
        let Some(configuration) = self.configuration() else {
            return Vec::new();
        };
        let roots = roots
            .iter()
            .filter_map(|need| {
                let (path, namespace, typed) = match need {
                    rawr_lower::Need::Use(using) => (
                        item_path(using),
                        namespace(&using.selector),
                        super::template::batch::Typed::of(using),
                    ),
                    rawr_lower::Need::Path(path)
                        if rawr_runtime::naming::impl_member_of(path).is_some() =>
                    {
                        return None;
                    }
                    rawr_lower::Need::Path(path) => (
                        path.split("::").map(String::from).collect(),
                        Namespace::Value,
                        None,
                    ),
                    rawr_lower::Need::Type(_) => return None,
                };
                // A trait's provided member has no row of its own: its
                // piece is the round's.
                let item = self
                    .source_item(&path, namespace)
                    .filter(|item| provided_member(item).is_none())?;
                Some(super::template::batch::Reached {
                    item: Fetched::clone(&item),
                    typed,
                })
            })
            .collect();
        let batch = self.templates.batch(
            (configuration, self.program.manifest()),
            self.registry,
            roots,
            runs,
        );
        if !batch.is_empty() && rawr_resolve::miss::verbose() {
            eprintln!(
                "rawr: the round's needs call {} more crate item(s) by their typed edges, \
                 which join the compile in the same batch",
                batch.len()
            );
        }
        batch
    }

    fn read_erased(&self, key: &rawr_runtime::item::Key, reaches: bool) {
        self.templates.compare(key, reaches);
        #[cfg(test)]
        super::template::tests::parsed(key, reaches);
    }

    fn piece(
        &self,
        need: &rawr_lower::Need,
        program: &rawr_resolve::Program,
    ) -> Option<rawr_resolve::append::Piece> {
        self.more.set(false);
        let pieces = self.pieces?;
        // A member of a trait's impl for a type no path names is a function
        // over the impl's stand-in owner (`Configuration::impl_member`).
        let pathless = match need {
            rawr_lower::Need::Path(path) => match self.impl_member(path) {
                Some(ImplMemberPath::Written(found, segments)) => Some((found, segments)),
                Some(ImplMemberPath::Default(provided)) => {
                    return self.piece(&rawr_lower::Need::Path(provided.into()), program);
                }
                None => None,
            },
            // A method of a trait is its impl's own, or the trait's
            // template where the impl leaves it (`trait_member`).
            rawr_lower::Need::Use(using)
                if self
                    .source_item(&item_path(using), namespace(&using.selector))
                    .is_none()
                    && let Some(selected) = self.trait_member(using) =>
            {
                match selected {
                    TraitMember::Written(found, segments) => Some((found, segments)),
                    TraitMember::Provided(_, provided) => {
                        let provided = provided.join("::").into();
                        return self.piece(&rawr_lower::Need::Path(provided), program);
                    }
                }
            }
            _ => None,
        };
        let (path, namespace) = match need {
            rawr_lower::Need::Type(path) => return self.type_piece(pieces, path, program),
            _ if pathless.is_some() => (pathless.as_ref()?.1.clone(), Namespace::Value),
            rawr_lower::Need::Use(using) => (item_path(using), namespace(&using.selector)),
            rawr_lower::Need::Path(path) => (
                path.split("::").map(String::from).collect(),
                Namespace::Value,
            ),
        };
        let item = match &pathless {
            Some((found, _)) => Rc::new(found.fetched.clone()),
            None => self.source_item(&path, namespace)?,
        };
        let configuration = self.configuration()?;
        let program_module = configuration.program_module(&item, &path);
        let declaring = program_module.name();
        // The function the piece declares first: a member's is a function
        // over its owner.
        let provided = provided_member(&item);
        let root_name = match (item.impl_, provided) {
            (Some(_), _) => {
                let (name, owner) = path.split_last()?;
                rawr_runtime::naming::member(owner.last()?, name)
            }
            (None, Some((trait_name, member))) => {
                rawr_runtime::naming::provided(trait_name, member)
            }
            (None, None) => item.canonical.name.to_string(),
        };
        // An earlier piece of the module declares it, as the first of two
        // needs of one member at two instances joined (#2762): a second
        // would declare it again, which the program refuses.
        if declares_function(program, &declaring, &root_name) {
            if rawr_resolve::miss::verbose() {
                eprintln!(
                    "rawr: `{}` is declared by an earlier piece of its module: it joins no \
                     other",
                    path.join("::")
                );
            }
            return None;
        }
        let text = configuration.module_text(&item)?;
        let module = configuration.module_path(&item, &path);
        // A member of a crate type's inherent impl is a function over its
        // owner (`member`, D1187.3), which the piece holds after the
        // module's text.
        let member = match item.impl_ {
            Some(_) => {
                let (name, owner) = path.split_last()?;
                let member = match &pathless {
                    Some((found, _)) => {
                        super::member::Member::of_impl(&text, &found.impl_bytes, &found.owner, name)
                    }
                    None => super::member::Member::of(&text, owner.last()?, name),
                };
                if member.is_none() && rawr_resolve::miss::verbose() {
                    eprintln!(
                        "rawr: `{}` runs from source, but no one inherent impl of its module \
                         gives it: it joins no piece",
                        path.join("::")
                    );
                }
                Some(member?)
            }
            None => None,
        };
        // A trait's provided member is read from its own bytes, and the
        // piece writes it as its trait's template over `Self`.
        let root = match (&member, provided) {
            (Some(member), _) => Root::Member(member.bytes.clone()),
            (None, Some(_)) => Root::Member(item.bytes.clone()),
            (None, None) => Root::Function(&item.canonical.name),
        };
        // A type of the module the running build doesn't hold is the
        // program's once the compile's load opened it, as a first use found
        // from its signatures opens it (`first_used_types_sourced`, D1187.5).
        let held = Held::new(program_module.path(), self.registry);
        let read = self.texts.read(&text);
        let aliases = &read.aliases;
        let earlier_aliases = declared_aliases(program, &declaring, &self.texts);
        let needs = |name: &str, kind: Sibling| {
            let at = program_module.item(name);
            match kind {
                Sibling::Function => {
                    !holds_value(&at, self.registry)
                        && !declares_function(program, &declaring, name)
                }
                // An alias is no type the build holds (D1156.1): the piece
                // holds it as its module writes it, so a body from source
                // reads its target as rustc does, never the build's
                // crossing of it, as iced_core's `Fragment<'a>` is a
                // `Cow<'a, str>` to `IntoFragment`'s impls.
                Sibling::Type if aliases.contains_key(name) => !earlier_aliases.contains(name),
                Sibling::Type => {
                    !held.type_(name, || {
                        resident_type(&at, self.registry)
                            .then_some(None)
                            .or_else(|| {
                                self.resident(configuration, (&item, &path), name).map(Some)
                            })
                    }) && !declares_type(program, &declaring, name)
                }
                // A function's piece holds no inline module.
                Sibling::Module => false,
            }
        };
        // A function's closure reads its module's template rows where they
        // are (D1188.1), else its module's text.
        let rows = match root {
            Root::Function(_) => self.templates.closure(
                configuration,
                self.program.manifest(),
                &item,
                |name, kind| {
                    needs(
                        name,
                        match kind {
                            super::template::SiblingKind::Function
                            | super::template::SiblingKind::Static => Sibling::Function,
                            super::template::SiblingKind::Type => Sibling::Type,
                        },
                    )
                },
            ),
            Root::Member(_) | Root::Type(_) => None,
        };
        let closure = match rows {
            Some(rows) => rows,
            None => {
                let closure = Closure::of(&text, root, |sibling| needs(sibling.name, sibling.kind));
                super::template::save::Closed {
                    functions: closure
                        .functions
                        .iter()
                        .map(|name| (*name).to_owned())
                        .collect(),
                    types: closure
                        .types
                        .iter()
                        .map(|name| (*name).to_owned())
                        .collect(),
                }
            }
        };
        if member.is_none() && provided.is_none() {
            self.templates.pieced(
                &declaring,
                &item,
                closure.functions.iter().map(String::as_str),
            );
        }
        // An alias of the module the build holds nowhere names a type and
        // declares none, as iced_core's `type Fragment<'a> = Cow<'a, str>`:
        // the piece holds it as its module writes it, after the module's
        // text, and its target's names are the closure's too.
        let (declared_aliases, types): (Vec<_>, Vec<_>) = closure
            .types
            .iter()
            .partition(|name| aliases.contains_key(name.as_str()));
        // A type of the module the build holds nowhere is no piece's: the
        // use stays as the round found it (D1187.5).
        if let Some(name) = types.first() {
            if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
                eprintln!(
                    "rawr: `{}` names `{name}`, a type of its module the running build \
                     holds nowhere, which no piece declares: it joins no piece",
                    path.join("::")
                );
            }
            return None;
        }
        let mut functions = closure
            .functions
            .iter()
            .map(String::as_str)
            .collect::<BTreeSet<_>>();
        if provided.is_some() {
            functions.insert(item.canonical.name.as_str());
        }
        let mut piece = held.piece(&text, program_module.path(), &functions);
        for alias in declared_aliases {
            if let Some(bytes) = aliases.get(alias.as_str()) {
                piece.push('\n');
                piece.push_str(&text[bytes.clone()]);
                piece.push('\n');
            }
        }
        // A trait of an inline module of the crate module, which a function
        // the piece declares names and the build holds nowhere, as log's
        // `KVs` of its private module that `__private_api::log` bounds its
        // `K` by: the piece holds the inline module and each impl of the
        // trait the crate module writes, its only way to them, as rustc
        // sees them, with the module's aliases they name (D1197.2,
        // D1159.3).
        // The piece names the trait where a function it declares does, or
        // where the module's `use` of it, which every piece keeps, does.
        let mut named = piece.clone();
        if let Some(member) = &member {
            named.push_str(&member.function);
        }
        let earlier = written_by_module(program, &declaring);
        for private in &read.private_traits {
            if !writes_word(&named, &private.name) {
                continue;
            }
            // The inline module joins first, as a piece of its own program
            // module (`inline_piece`), after what it names of its parent, as
            // a type's piece joins one.
            let opened = Opened {
                item: &item,
                module: &module,
                text: &text,
                held: &held,
                program_module: &program_module,
                aliases,
            };
            let asks = |sibling: Named<'_>| needs(sibling.name, sibling.kind);
            if let Some(joined) = self
                .inline_prelude(pieces, program, &opened, &private.module, asks)
                .or_else(|| {
                    self.inline_piece(pieces, (&item, &module), &text, &private.module, program)
                })
            {
                self.more.set(true);
                return Some(joined);
            }
            let impls = private
                .impls
                .iter()
                .filter(|bytes| !earlier.contains(&text[(*bytes).clone()]))
                .cloned()
                .collect::<Vec<_>>();
            for bytes in &impls {
                piece.push('\n');
                piece.push_str(&text[bytes.clone()]);
                piece.push('\n');
            }
            for (alias, bytes) in aliases {
                if !earlier_aliases.contains(alias)
                    && !piece_declares_alias(&piece, alias)
                    && names_word(&text, &impls, alias)
                {
                    piece.push('\n');
                    piece.push_str(&text[bytes.clone()]);
                    piece.push('\n');
                }
            }
        }
        if let Some(member) = member {
            piece.push('\n');
            piece.push_str(&member.function);
            piece.push('\n');
        }
        #[cfg(test)]
        super::template::tests::written(&declaring, &root_name);
        self.build(
            pieces,
            crate::source::Id::from_index(program.source().len()),
            crate::resolution::PieceText {
                module: declaring,
                path: module
                    .iter()
                    .map(|segment| segment.as_str().into())
                    .collect(),
                identity: format!("{}#{}", item.file.display(), item.canonical.name),
                text: piece,
            },
            None,
        )
    }
}

/// A crate module a piece reads, as the piece of one of its items opened
/// it: the item, the module's path and its file's text, what the build
/// holds of it, its program module and its aliases' bytes by name.
struct Opened<'o> {
    item: &'o Fetched,
    module: &'o [String],
    text: &'o str,
    held: &'o Held,
    program_module: &'o super::fetch::ProgramModule,
    aliases: &'o BTreeMap<String, std::ops::Range<usize>>,
}

/// What the running build holds of a piece's crate module (D1156.1):
/// whether it holds the module, whose glob the piece ends with, and each
/// type of the module a body of the piece names that it holds only where
/// an ancestor re-exports it, as iced_core's root holds `Size` through
/// `pub use size::Size;` where its own module `size` is private, by the
/// path it holds it at.
struct Held {
    module: bool,
    types: std::cell::RefCell<std::collections::BTreeMap<String, String>>,
}

impl Held {
    /// What `registry`, the build's, holds of the crate module whose
    /// program path is `module`.
    fn new(module: &[ImmutableString], registry: &rawr_runtime::host::Registry) -> Self {
        let path = module
            .iter()
            .map(ImmutableString::as_str)
            .collect::<Vec<_>>()
            .join("::");
        Self {
            module: matches!(
                registry.entry(&path),
                Some(rawr_runtime::host::Entry::Module | rawr_runtime::host::Entry::ModuleItem(_))
            ),
            types: std::cell::RefCell::default(),
        }
    }

    /// Whether the build holds the type `name` of the module, by `held`:
    /// `Some(None)` at the module, `Some(Some(path))` only at `path`, where
    /// an ancestor re-exports it, which the piece then imports it from.
    fn type_(&self, name: &str, held: impl FnOnce() -> Option<Option<String>>) -> bool {
        match held() {
            Some(Some(path)) => {
                self.types.borrow_mut().insert(name.to_owned(), path);
                true
            }
            Some(None) => true,
            None => false,
        }
    }

    /// The piece of the crate module at `module` that declares its items
    /// `declares` (D1186.3, D1187.3): its file `text` with only those, its
    /// `use` items and its macros at their places, then the glob of the
    /// crate module where the build holds it, as a module opened for those
    /// items alone holds them in a runner, which binds no concrete item,
    /// and an import of each type of the module it names that the build
    /// holds where an ancestor re-exports it.
    fn piece(&self, text: &str, module: &[ImmutableString], declares: &BTreeSet<&str>) -> String {
        let mut piece = super::generic::text(
            text,
            (self.module.then_some(module), &[]),
            super::generic::Bindings::Left,
            &[],
            &|asked| match asked {
                super::generic::Asked::Item(item) => declares.contains(item),
                // A trait's provided member a piece declares, by its
                // trait's name and its own (`provided_member`).
                super::generic::Asked::Member { owner, name } => declares
                    .iter()
                    .any(|declared| declared.split_once("::") == Some((owner, name))),
            },
            &|_| false,
            &super::bound::Instances::new(),
        )
        .0;
        for path in self.types.borrow().values() {
            piece.push_str(&format!("use {path};\n"));
        }
        piece
    }
}

/// What a piece of a crate module declares for one of its functions
/// (D1187.3): the function, and in turn each function of its module a
/// body of theirs names that the piece must hold, as a round's `closed`
/// includes a seed's unheld callees. A bare call of such a sibling would
/// otherwise resolve through the module's glob to what the build holds
/// there, as a crate macro of the same name.
struct Closure<'t> {
    tokens: Vec<(rawr_resolve::project::polyglot::Token<'t>, usize)>,
    functions: BTreeSet<&'t str>,
    /// Each type of the module a body or signature names that the piece
    /// must hold, which no piece declares (D1187.5).
    types: BTreeSet<&'t str>,
    /// Each module the crate module declares inline that a body names and
    /// the build holds no module at: the piece holds it whole.
    modules: BTreeSet<&'t str>,
    /// The bytes of each body it read, the root's and each function's.
    read: Vec<std::ops::Range<usize>>,
}

/// An item of a piece's crate module a function of the piece names.
struct Named<'t> {
    name: &'t str,
    kind: Sibling,
}

#[derive(Clone, Copy)]
enum Sibling {
    Function,
    Type,
    /// A module the crate module declares inline, as iced_widget's
    /// `scrollable` declares `internals`.
    Module,
}

/// Where a piece's [`Closure`] starts: a function of its module, which it
/// declares, or a member of an inherent impl by its bytes in the module's
/// file, which the piece holds as a function over its owner.
enum Root<'t> {
    Function(&'t str),
    Member(std::ops::Range<usize>),
    /// A type of its module, which it declares, read with its impls.
    Type(&'t str),
}

impl<'t> Closure<'t> {
    /// The closure of `root`, of the crate module whose file is `text`,
    /// following each sibling `needs` says the piece must hold. A word that
    /// names a sibling is followed wherever it is written, so the closure
    /// errs toward holding more, never less.
    fn of(text: &'t str, root: Root<'t>, needs: impl Fn(Named<'t>) -> bool) -> Self {
        use rawr_resolve::project::polyglot::{module_items, placed, Token};
        let tokens = placed(text);
        let items = module_items(text, &tokens);
        let function = |name: &str| {
            items
                .iter()
                .find(|item| item.keyword == "fn" && item.name == Some(name))
                .map(|item| item.bytes.clone())
        };
        // A type's declaration and its impls: the piece holds them whole
        // when it declares the type (`generic::generic_items`), so what
        // they name is the piece's to hold too.
        let declared = |name: &str| {
            items
                .iter()
                .filter(|item| match item.keyword {
                    "struct" | "enum" | "union" | "type" => item.name == Some(name),
                    "impl" => {
                        super::generic::impl_owner(&tokens[item.header.clone()]) == Some(name)
                    }
                    _ => false,
                })
                .map(|item| item.bytes.clone())
                .collect::<Vec<_>>()
        };
        let mut functions = BTreeSet::new();
        let mut types = BTreeSet::new();
        let mut modules = BTreeSet::new();
        let mut pending = Vec::new();
        match root {
            Root::Function(name) => {
                functions.insert(name);
                pending.extend(function(name));
            }
            Root::Member(bytes) => pending.push(bytes),
            Root::Type(name) => {
                types.insert(name);
                pending.extend(declared(name));
            }
        }
        // A generic parameter names no sibling where it is in scope, as
        // the `Renderer` of iced's `impl<.., Renderer> Widget<..,
        // Renderer>` is no alias `Renderer` of its module. A word after
        // `::` is a path's, never a parameter.
        let parameters = parameter_scopes(text, &tokens);
        let parameter = |index: usize, word: &str, at: usize| {
            let in_path = index > 0 && tokens[index - 1].0 == Token::Punct(b':');
            !in_path
                && parameters
                    .iter()
                    .any(|(name, scope)| *name == word && scope.contains(&at))
        };
        let mut read = Vec::new();
        while let Some(body) = pending.pop() {
            let words = tokens
                .iter()
                .enumerate()
                .filter_map(|(index, (token, at))| match token {
                    Token::Ident(word, _) if body.contains(at) && !parameter(index, word, *at) => {
                        Some(*word)
                    }
                    _ => None,
                });
            for word in words {
                if functions.contains(word) || types.contains(word) || modules.contains(word) {
                    continue;
                }
                let Some(kind) = items
                    .iter()
                    .filter(|item| item.name == Some(word))
                    .find_map(|item| match item.keyword {
                        // A module's static is a value the piece declares
                        // as it does a function (D1198.3).
                        "fn" | "static" => Some(Sibling::Function),
                        "struct" | "enum" | "union" | "type" => Some(Sibling::Type),
                        "mod" if tokens[item.end].0 == Token::Punct(b'}') => Some(Sibling::Module),
                        _ => None,
                    })
                else {
                    continue;
                };
                if !needs(Named { name: word, kind }) {
                    continue;
                }
                match kind {
                    Sibling::Function => {
                        functions.insert(word);
                        pending.extend(function(word));
                    }
                    // A type the piece holds brings what its fields and
                    // impls name, as iced_widget's `scrollable::State`
                    // brings its `Segment`.
                    Sibling::Type => {
                        types.insert(word);
                        pending.extend(declared(word));
                    }
                    // An inline module the piece holds whole, with what its
                    // items name of the crate module around it.
                    Sibling::Module => {
                        modules.insert(word);
                        pending.extend(
                            items
                                .iter()
                                .filter(|item| item.keyword == "mod" && item.name == Some(word))
                                .map(|item| item.bytes.clone()),
                        );
                    }
                }
            }
            read.push(body);
        }
        Self {
            tokens,
            functions,
            types,
            modules,
            read,
        }
    }

    /// Each path the bodies it read write that names a type, by its
    /// segments: `Boxed::new` and `Pair`, a segment of each starting upper
    /// case, as a type's name does.
    fn type_paths(&self) -> Vec<Vec<String>> {
        type_paths(&self.tokens, &self.read)
    }

    /// Each path the bodies it read call through a module, by its
    /// segments, as `crate::boxes::wrap(..)`: a function of another module,
    /// which the closure of its own module doesn't follow.
    fn call_paths(&self) -> Vec<Vec<String>> {
        use rawr_resolve::project::polyglot::Token;
        let tokens = &self.tokens;
        let mut paths = BTreeSet::new();
        let mut index = 0;
        while index < tokens.len() {
            let (Token::Ident(first, _), at) = &tokens[index] else {
                index += 1;
                continue;
            };
            let after_path = index > 0 && matches!(tokens[index - 1].0, Token::Punct(b':'));
            if after_path || !self.read.iter().any(|bytes| bytes.contains(at)) {
                index += 1;
                continue;
            }
            let mut path = vec![(*first).to_owned()];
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
                path.push((*next).to_owned());
                index += 3;
            }
            if path.len() > 1
                && matches!(tokens.get(index), Some((Token::Punct(b'('), _)))
                && path
                    .iter()
                    .all(|segment| !segment.starts_with(|first: char| first.is_ascii_uppercase()))
            {
                paths.insert(path);
            }
        }
        paths.into_iter().collect()
    }
}

/// Each type or const parameter `tokens`, the tokens of `text`, declare,
/// with the bytes it is in scope over: from its item's parameter list, of
/// an `impl<..>` or of a `fn`, `struct`, `enum`, `union`, `trait` or
/// `type` after its name, through the item's last token.
fn parameter_scopes<'t>(
    text: &str,
    tokens: &[(rawr_resolve::project::polyglot::Token<'t>, usize)],
) -> Vec<(&'t str, std::ops::Range<usize>)> {
    use rawr_resolve::project::polyglot::Token;
    let arrow = |index: usize| index > 0 && tokens[index - 1].0 == Token::Punct(b'-');
    let mut scopes = Vec::new();
    for (index, (token, _)) in tokens.iter().enumerate() {
        let open = match (token, tokens.get(index + 1), tokens.get(index + 2)) {
            (Token::Ident("impl", _), Some((Token::Punct(b'<'), _)), _) => index + 1,
            (
                Token::Ident("fn" | "struct" | "enum" | "union" | "trait" | "type", _),
                Some((Token::Ident(..), _)),
                Some((Token::Punct(b'<'), _)),
            ) => index + 2,
            _ => continue,
        };
        // The parameters, each the first word after `<` or a `,` at the
        // list's own depth that is no lifetime, past a `const`.
        let mut names = Vec::new();
        let mut depth = 0_usize;
        let mut start = false;
        let mut close = open;
        for (at, (token, byte)) in tokens.iter().enumerate().skip(open) {
            match *token {
                Token::Punct(b'<' | b'(' | b'[' | b'{') => {
                    depth += 1;
                    start = depth == 1;
                }
                Token::Punct(b'>') if !arrow(at) => depth = depth.saturating_sub(1),
                Token::Punct(b')' | b']' | b'}') => depth = depth.saturating_sub(1),
                Token::Punct(b',') if depth == 1 => start = true,
                Token::Ident("const", _) if depth == 1 && start => {}
                Token::Ident(word, _) if depth == 1 && start => {
                    let lifetime = byte
                        .checked_sub(1)
                        .is_some_and(|before| text.as_bytes()[before] == b'\'');
                    if !lifetime {
                        names.push(word);
                    }
                    start = false;
                }
                _ => start = false,
            }
            if depth == 0 {
                close = at;
                break;
            }
        }
        if names.is_empty() {
            continue;
        }
        // The item ends at its first `;` outside brackets, or at the `}`
        // that closes its first brace.
        let mut depth = 0_usize;
        let mut end = None;
        for (at, (token, _)) in tokens.iter().enumerate().skip(close + 1) {
            match token {
                Token::Punct(b'(' | b'[' | b'<') => depth += 1,
                Token::Punct(b'>') if arrow(at) => {}
                Token::Punct(b')' | b']' | b'>') => depth = depth.saturating_sub(1),
                Token::Punct(b';') if depth == 0 => {
                    end = Some(at);
                    break;
                }
                Token::Punct(b'{') if depth == 0 => {
                    end = matching_brace(tokens, at);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            continue;
        };
        let scope = tokens[open].1..tokens[end].1 + 1;
        scopes.extend(names.into_iter().map(|name| (name, scope.clone())));
    }
    scopes
}

/// The index of the `}` that closes the `{` at `open` in `tokens`.
fn matching_brace(
    tokens: &[(rawr_resolve::project::polyglot::Token<'_>, usize)],
    open: usize,
) -> Option<usize> {
    use rawr_resolve::project::polyglot::Token;
    let mut depth = 0_usize;
    for (at, (token, _)) in tokens.iter().enumerate().skip(open) {
        match token {
            Token::Punct(b'{') => depth += 1,
            Token::Punct(b'}') => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The bytes of the body of the module `child` that `text`, a crate
/// module's file, declares inline, inside its braces.
fn inline_body(text: &str, child: &str) -> Option<std::ops::Range<usize>> {
    use rawr_resolve::project::polyglot::{module_items, placed, Token};
    let tokens = placed(text);
    let declared = module_items(text, &tokens).into_iter().find(|item| {
        item.keyword == "mod"
            && item.name == Some(child)
            && tokens[item.end].0 == Token::Punct(b'}')
    })?;
    let open = tokens.get(declared.header.end)?.1;
    let close = tokens.get(declared.end)?.1;
    Some(open + 1..close)
}

/// Each path `tokens` write inside one of `read`'s byte ranges that names
/// a type, by its segments ([`Closure::type_paths`]).
fn type_paths(
    tokens: &[(rawr_resolve::project::polyglot::Token<'_>, usize)],
    read: &[std::ops::Range<usize>],
) -> Vec<Vec<String>> {
    use rawr_resolve::project::polyglot::Token;
    let mut paths = BTreeSet::new();
    let mut index = 0;
    while index < tokens.len() {
        let (Token::Ident(first, _), at) = &tokens[index] else {
            index += 1;
            continue;
        };
        if !read.iter().any(|bytes| bytes.contains(at)) {
            index += 1;
            continue;
        }
        let mut path = vec![(*first).to_owned()];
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
            path.push((*next).to_owned());
            index += 3;
        }
        if path
            .iter()
            .any(|segment| segment.starts_with(|first: char| first.is_ascii_uppercase()))
        {
            paths.insert(path);
        }
    }
    paths.into_iter().collect()
}

/// Whether `registry`, the build's, holds a value at `path`, a function a
/// facade declares: a crate macro of the same name is no such value.
pub(crate) fn holds_value(path: &str, registry: &rawr_runtime::host::Registry) -> bool {
    matches!(
        registry.entry(path),
        Some(rawr_runtime::host::Entry::Item(items) | rawr_runtime::host::Entry::ModuleItem(items))
            if items.iter().any(|item| !item.kind().is_macro())
    )
}

/// Whether `program` declares the function `name` in the program module
/// `module`, as an opened module or an earlier piece does.
pub(crate) fn declares_function(program: &rawr_resolve::Program, module: &str, name: &str) -> bool {
    declares(program, module, name, |kind| {
        matches!(kind, rawr_resolve::item::Kind::Function(_))
    })
}

/// Whether `program` declares the type `name` in the program module
/// `module`, as a module its load opened does.
/// The name of each type alias a source of the program module `module`,
/// an earlier piece's, declares, which a later piece of the module sees
/// and may not declare again. An alias the module imports through its
/// glob is no declaration of its own.
fn declared_aliases(
    program: &rawr_resolve::Program,
    module: &str,
    texts: &ModuleTexts,
) -> BTreeSet<String> {
    program
        .scripts()
        .iter()
        .filter(
            |script| matches!(script.namespace().modules(), [declared] if **declared == *module),
        )
        .flat_map(|script| {
            texts
                .read(program.source().text_at(script.source()))
                .aliases
                .keys()
                .filter(|name| {
                    program
                        .aliases()
                        .contains_key(&(script.source(), ImmutableString::from(name.as_str())))
                })
                .cloned()
                .collect::<Vec<_>>()
        })
        .collect()
}

/// What a call of a trait's member at a type selects, by the path a piece
/// declares it at ([`Boundary::impl_member`]).
enum ImplMemberPath {
    /// The impl's own member, and the program's path to it over its
    /// stand-in owner.
    Written(Box<super::fetch::ImplMember>, Vec<String>),
    /// The trait's provided member, by the trait's path and its name.
    Default(String),
}

/// The path of `paths`, a trait's in the build's registry, the crates'
/// index resolves (`resolves`): one the program names the trait by, through
/// no module rawr writes (`__rawr..`), first, else one through the
/// program's hidden dependency or a crate's segment (`Crates::hidden_crate`,
/// `Crates::macro_crate`). It resolves no path through both, as the
/// registry's `__rawr_source_iced_core::__rawr_crate_iced_core..::Focusable`.
fn resolved_path(
    mut paths: Vec<Vec<String>>,
    resolves: impl Fn(&[String]) -> bool,
) -> Option<Vec<String>> {
    paths.sort_by_key(|path| path.iter().any(|segment| segment.starts_with("__rawr")));
    paths.into_iter().find(|path| resolves(path))
}

/// What a method use of a trait's member at a crate type runs from source,
/// with the program's path to it ([`Boundary::trait_member`]).
enum TraitMember {
    /// The impl's own member, over its stand-in owner.
    Written(Box<super::fetch::ImplMember>, Vec<String>),
    /// The trait's provided member.
    Provided(Rc<Fetched>, Vec<String>),
}

/// The program's path to `member` of the impl `found` of the trait at
/// `trait_path`, over the impl's stand-in owner: the trait's module's path,
/// then the owner and the member.
fn over_owner(
    trait_path: &[String],
    found: &super::fetch::ImplMember,
    member: &str,
) -> Option<Vec<String>> {
    let (_, module) = trait_path.split_last()?;
    let mut segments = module.to_vec();
    segments.push(found.owner.clone());
    segments.push(member.to_owned());
    Some(segments)
}

/// The trait's name and the member's of `item` when it is a trait's
/// provided member (`Configuration::of_member`), which a piece declares as
/// a function over the trait's `Self` (`naming::provided`).
fn provided_member(item: &Fetched) -> Option<(&str, &str)> {
    if item.impl_.is_some() {
        return None;
    }
    item.canonical.name.split_once("::")
}

/// A trait an inline module of a crate module declares, with the module's
/// name and the bytes of each impl of the trait the crate module
/// writes at its top level, as log's `__private_api` writes `impl<'a>
/// KVs<'a> for ()` beside the private module that declares `KVs`.
struct PrivateTrait {
    name: String,
    module: String,
    impls: Vec<std::ops::Range<usize>>,
}

/// What a compile read of each module's text, by the text: each piece of
/// a module asks the same of its file, and of the pieces before it.
#[derive(Default)]
struct ModuleTexts(std::cell::RefCell<std::collections::HashMap<Box<str>, Rc<ModuleText>>>);

/// What a module's text declares that its pieces read (`Boundary::piece`).
struct ModuleText {
    /// The bytes of each type alias, by its name (`aliases`).
    aliases: BTreeMap<String, std::ops::Range<usize>>,
    private_traits: Vec<PrivateTrait>,
}

impl ModuleTexts {
    fn read(&self, text: &str) -> Rc<ModuleText> {
        if let Some(read) = self.0.borrow().get(text) {
            return Rc::clone(read);
        }
        let read = Rc::new(ModuleText {
            aliases: aliases(text),
            private_traits: private_traits(text),
        });
        self.0.borrow_mut().insert(text.into(), Rc::clone(&read));
        read
    }
}

/// Each trait an inline module of the crate module whose file is `text`
/// declares ([`PrivateTrait`]).
fn private_traits(text: &str) -> Vec<PrivateTrait> {
    use rawr_resolve::project::polyglot::{module_items, placed, Token};
    let tokens = placed(text);
    let items = module_items(text, &tokens);
    let mut found = Vec::new();
    for module in items
        .iter()
        .filter(|item| item.keyword == "mod" && tokens[item.end].0 == Token::Punct(b'}'))
    {
        let Some(name) = module.name else {
            continue;
        };
        let body = &tokens[module.header.end + 1..module.end];
        for declared in module_items(text, body)
            .iter()
            .filter(|item| item.keyword == "trait")
        {
            let Some(trait_name) = declared.name else {
                continue;
            };
            let impls = items
                .iter()
                .filter(|item| {
                    item.keyword == "impl"
                        && implemented_trait(&tokens[item.header.clone()]) == Some(trait_name)
                })
                .map(|item| item.bytes.clone())
                .collect();
            found.push(PrivateTrait {
                name: trait_name.to_owned(),
                module: name.to_owned(),
                impls,
            });
        }
    }
    found
}

/// The name of the trait an impl's `header` implements, the last word of
/// its path before `for`: `KVs` of `<'a> KVs<'a> for ()`. `None` for an
/// inherent impl.
fn implemented_trait<'t>(
    header: &[(rawr_resolve::project::polyglot::Token<'t>, usize)],
) -> Option<&'t str> {
    use rawr_resolve::project::polyglot::Token;
    let for_at = header
        .iter()
        .position(|(token, _)| matches!(token, Token::Ident("for", _)))?;
    let mut depth = 0_usize;
    let mut last = None;
    for (token, _) in &header[..for_at] {
        match token {
            Token::Punct(b'<') => depth += 1,
            Token::Punct(b'>') => depth = depth.saturating_sub(1),
            Token::Ident(word, _) if depth == 0 => last = Some(*word),
            _ => {}
        }
    }
    last
}

/// Whether `text` writes the word `word`.
fn writes_word(text: &str, word: &str) -> bool {
    use rawr_resolve::project::polyglot::{placed, Token};
    placed(text)
        .iter()
        .any(|(token, _)| matches!(token, Token::Ident(name, _) if *name == word))
}

/// Whether `text` writes the word `word` inside one of `read`'s ranges.
fn names_word(text: &str, read: &[std::ops::Range<usize>], word: &str) -> bool {
    use rawr_resolve::project::polyglot::{placed, Token};
    placed(text).iter().any(|(token, at)| {
        matches!(token, Token::Ident(name, _) if *name == word)
            && read.iter().any(|range| range.contains(at))
    })
}

/// Whether `piece` declares the alias `alias` already.
fn piece_declares_alias(piece: &str, alias: &str) -> bool {
    aliases(piece).contains_key(alias)
}

/// The text each piece of the program module `module` wrote, joined: what
/// an earlier piece declares already (`PrivateTrait`'s impls).
fn written_by_module(program: &rawr_resolve::Program, module: &str) -> String {
    program
        .scripts()
        .iter()
        .filter(
            |script| matches!(script.namespace().modules(), [declared] if **declared == *module),
        )
        .map(|script| program.source().text_at(script.source()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The bytes of each type alias the crate module file `text` declares, by
/// its name.
fn aliases(text: &str) -> BTreeMap<String, std::ops::Range<usize>> {
    use rawr_resolve::project::polyglot::{module_items, placed};
    let tokens = placed(text);
    module_items(text, &tokens)
        .into_iter()
        .filter(|item| item.keyword == "type")
        .filter_map(|item| Some((item.name?.to_owned(), item.bytes)))
        .collect()
}

fn declares_type(program: &rawr_resolve::Program, module: &str, name: &str) -> bool {
    declares(program, module, name, |kind| {
        matches!(
            kind,
            rawr_resolve::item::Kind::Struct(_) | rawr_resolve::item::Kind::Enum(_)
        )
    })
}

/// Whether `program` declares an item `name` of a kind `of` takes in the
/// program module `module`.
fn declares(
    program: &rawr_resolve::Program,
    module: &str,
    name: &str,
    of: impl Fn(&rawr_resolve::item::Kind) -> bool,
) -> bool {
    program.items().iter().any(|shell| {
        of(&shell.kind)
            && shell.key.as_ref().is_some_and(|key| {
                key.name() == name && matches!(key.modules(), [declared] if **declared == *module)
            })
    })
}

/// Each crate type a program's calls first use, as the seed that opens it
/// and the program's path to its module ([`first_used_types_sourced`]).
pub(crate) type FirstUsed = Vec<(String, Box<[ImmutableString]>)>;

/// The crate types the program's calls of `called`, its paths to crate
/// functions and members, first use, each as the seed that opens it and
/// the program's path to its module: each struct, enum or union that runs
/// from source and that `registry`, the running build's, holds no native
/// type for (D1187.5, D1186.2). They are found from what the calls read,
/// never by failing: the signature of each, the owner of a member, and,
/// of a generic function the build holds no native code for, which the
/// compile runs from source, its body and the bodies of the functions of
/// its module it calls that the build doesn't hold either (`Closure`), as
/// `twice` builds its module's `Pair`; such a function joins them, as a
/// round opens both. A function of another module such a body calls that
/// the build doesn't hold is read the same way, as `twice` calls
/// `crate::boxes::wrap`, which builds `Boxed`. The load opens each beside
/// the seeds its records hold, so the type is the program's from the
/// compile's resolution on, and no round grows it (D1187.5). Beside them,
/// what each type the build holds natively runs from source as
/// (`Sourced`).
pub(crate) fn first_used_types_sourced(
    program: &Program,
    called: &[Vec<String>],
    registry: &rawr_runtime::host::Registry,
    carrier: Option<&rawr_import_model::runner::manifest::Carrier>,
    store: impl FnOnce() -> Option<PathBuf>,
) -> (FirstUsed, Sourced) {
    if called.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let Some(configuration) = program.configuration(store()) else {
        return (Vec::new(), Vec::new());
    };
    let verbose = std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1");
    let mut found = Vec::<(String, Box<[ImmutableString]>)>::new();
    let build = Build {
        configuration: &configuration,
        registry,
        carrier,
        verbose,
        sourced: std::cell::RefCell::default(),
    };
    // Each function the program calls, and in turn each of another module
    // of its crate that a body the compile runs from source calls, by the
    // program's path to it.
    let mut pending = called
        .iter()
        .filter_map(|path| {
            let item = configuration
                .item(path, Namespace::Value)
                .filter(|item| item.kind == super::index::package::Kind::Fn)?;
            Some((path.clone(), item))
        })
        .collect::<Vec<_>>();
    let mut seen = pending
        .iter()
        .map(|(_, item)| item.canonical.clone())
        .collect::<BTreeSet<_>>();
    // A tuple struct the program calls by its constructor, as
    // `Shown(2u8)` through `use more::inner::Shown;`, is a type the call
    // reads itself.
    for path in called {
        if configuration
            .item(path, Namespace::Value)
            .is_some_and(|item| item.kind == super::index::package::Kind::Fn)
        {
            continue;
        }
        if let Some(ty) = configuration
            .item(path, Namespace::Type)
            .filter(|ty| ty.kind == super::index::package::Kind::Struct)
        {
            build.first_use(&mut found, ty, path);
        }
    }
    while let Some((path, item)) = pending.pop() {
        let path = &path;
        let Some(text) = configuration.module_text(&item) else {
            continue;
        };
        let module = configuration.module_path(&item, path);
        let program = configuration.program_module(&item, path);
        let held = |at: &str| holds_value(at, registry);
        let own = program.item(&item.canonical.name);
        let runs_from_source =
            item.impl_.is_none() && item.from_source && !held(&path.join("::")) && !held(&own);
        let written =
            match item.impl_ {
                None if runs_from_source => {
                    let closure =
                        Closure::of(&text, Root::Function(&item.canonical.name), |sibling| {
                            match sibling.kind {
                                Sibling::Function => !held(&program.item(sibling.name)),
                                Sibling::Type | Sibling::Module => false,
                            }
                        });
                    // A function of another module of a crate that the body
                    // calls, which the build doesn't hold either, runs from
                    // source with it: what it reads is read in turn, as
                    // `twice`'s call of `crate::boxes::wrap` builds `Boxed`.
                    for written in closure.call_paths() {
                        let Some(callee) = configuration.function_in(&item, &written) else {
                            continue;
                        };
                        if callee.module == item.module
                            || callee.impl_.is_some()
                            || !callee.from_source
                            || !seen.insert(callee.canonical.clone())
                        {
                            continue;
                        }
                        let Some(root) = module.first() else {
                            continue;
                        };
                        let reached = std::iter::once(root.clone())
                            .chain(callee.canonical.module.iter().cloned())
                            .chain(std::iter::once(callee.canonical.name.clone()))
                            .collect::<Vec<_>>();
                        pending.push((reached, Rc::new(callee)));
                    }
                    closure.type_paths()
                }
                _ => signature_paths(&text, item.bytes.clone()),
            };
        // A function the running build holds natively at an instance makes
        // and takes its signature's types natively there, so the call
        // first uses none of them, as `events::column` of a start whose
        // build holds it at the program's message gives a native `Column`.
        let native_call = item.impl_.is_none()
            && !runs_from_source
            && build.holds_call(&[path.join("::").as_str(), own.as_str()]);
        let written = if native_call { Vec::new() } else { written };
        // A member's owner, which the call names.
        if item.impl_.is_some()
            && let Some((_, owner)) = path.split_last()
            && let Some(owner) = configuration.item(owner, Namespace::Type)
        {
            build.first_use(&mut found, owner, path);
        }
        let mut first = false;
        for written in written {
            if let Some(ty) = configuration.type_in(&item, &written) {
                first |= build.first_use(&mut found, Rc::new(ty), path);
            }
        }
        // A function the compile runs from source whose reads first use a
        // type joins the load with it, as a round opens both: its module's
        // `crate::` and `super::` paths resolve once the module is open.
        if runs_from_source && first {
            let canonical = &item.canonical;
            let seed = super::seed(&canonical.package, &canonical.module, &canonical.name);
            if !found.iter().any(|(known, _)| *known == seed) {
                found.push((seed, module.iter().map(ImmutableString::from).collect()));
            }
        }
    }
    (found, build.sourced.into_inner())
}

/// What [`first_used_types_sourced`] decides a type's first use against: the
/// crates' index and the running build, its registry and, for a runner,
/// its carrier.
struct Build<'b> {
    configuration: &'b Configuration,
    registry: &'b rawr_runtime::host::Registry,
    carrier: Option<&'b rawr_import_model::runner::manifest::Carrier>,
    verbose: bool,
    /// Each type first used that the build holds natively, by its native
    /// type's identity, with the program's path to the item the compile
    /// runs from source in its place (`Sourced`).
    sourced: std::cell::RefCell<Sourced>,
}

/// Each crate type a compile runs from source in place of the native type
/// the build holds, by that native type's identity, with the program's
/// path to the from-source item, as the `State` the build holds at
/// `iced::widget::combo_box::State` is
/// `__rawr_source_iced_widget::combo_box::State`: a program path that
/// names the native type, by whichever path, names the from-source one
/// (D1143.1, D1152.5).
pub(crate) type Sourced = Vec<(rawr_runtime::host::type_def::Identity, Box<str>)>;

impl Build<'_> {
    /// Whether `ty`, which the program's call of `path` reads, is first
    /// used, adding the seed that opens it and each type it reaches that
    /// is first used too to `found` (D1187.5): a from-source type the
    /// build holds no native type for, or one it holds whose impls'
    /// members its carrier holds at no instance, so no value of it can be
    /// native and it runs from source and crosses as its stand-in, as the
    /// round that opens it would find (D1156.2, D1152.5, D1156.4). The
    /// types an opened type's fields and members' signatures name are
    /// followed in turn.
    fn first_use(
        &self,
        found: &mut Vec<(String, Box<[ImmutableString]>)>,
        ty: Rc<Fetched>,
        path: &[String],
    ) -> bool {
        let mut pending = vec![ty];
        let mut first = None;
        while let Some(ty) = pending.pop() {
            let used = self.opens(found, &ty, path);
            first.get_or_insert(used.is_some());
            if used != Some(true) {
                continue;
            }
            let Some(text) = self.configuration.module_text(&ty) else {
                continue;
            };
            let tokens = rawr_resolve::project::polyglot::placed(&text);
            let mut read = vec![ty.bytes.clone()];
            read.extend(
                self.configuration
                    .members_of(&ty)
                    .into_iter()
                    .map(|(_, signature)| signature),
            );
            for written in type_paths(&tokens, &read) {
                if let Some(reached) = self.configuration.type_in(&ty, &written) {
                    pending.push(Rc::new(reached));
                }
            }
            pending.extend(self.private_state(&ty, &text));
        }
        first.unwrap_or(false)
    }

    /// The private types of `ty`'s module, whose file is `text`, that the
    /// bodies of its impls there build or name, and the bodies of the
    /// module's functions they call: they run from source with it, as
    /// iced_widget's `ComboBox::state` builds the private `Internal`, whose
    /// `Editor` holds iced_core's `text::Input` at the program's renderer.
    /// A public type such a body names, as `Menu`, is no state of `ty`'s,
    /// and the body reaches it through its own route.
    fn private_state(&self, ty: &Fetched, text: &str) -> Vec<Rc<Fetched>> {
        let sibling = |name: &str| {
            self.configuration
                .type_in(ty, &[name.to_owned()])
                .filter(|sibling| !self.configuration.public(sibling))
        };
        let closure = Closure::of(text, Root::Type(&ty.canonical.name), |named| {
            match named.kind {
                Sibling::Function => true,
                Sibling::Type => sibling(named.name).is_some(),
                Sibling::Module => false,
            }
        });
        closure
            .types
            .iter()
            .filter(|name| **name != ty.canonical.name)
            .filter_map(|name| sibling(name))
            .map(Rc::new)
            .collect()
    }

    /// Whether `ty` is first used: `Some` once its seed is in `found`, with
    /// whether this put it there.
    fn opens(
        &self,
        found: &mut Vec<(String, Box<[ImmutableString]>)>,
        ty: &Fetched,
        path: &[String],
    ) -> Option<bool> {
        if !ty.from_source {
            return None;
        }
        let seed = super::seed(
            &ty.canonical.package,
            &ty.canonical.module,
            &ty.canonical.name,
        );
        if found.iter().any(|(known, _)| *known == seed) {
            return Some(false);
        }
        let spelled = path
            .iter()
            .take(1)
            .chain(&ty.canonical.module)
            .chain(std::iter::once(&ty.canonical.name))
            .cloned()
            .collect::<Vec<_>>();
        let module = self.configuration.module_path(ty, &spelled);
        let at = self
            .configuration
            .program_module(ty, &spelled)
            .item(&ty.canonical.name);
        // Where the build holds it natively: at its module, or where an
        // ancestor re-exports it, as iced_core's root holds `Size` through
        // `pub use size::Size;` (`Configuration::type_paths`).
        let resident = self
            .configuration
            .type_paths(ty, &spelled, &ty.canonical.name)
            .into_iter()
            .find(|path| resident_type(path, self.registry));
        let native = resident.as_deref().and_then(|resident| {
            self.registry
                .type_(&rawr_runtime::host::path::public(resident))
                .map(|definition| definition.identity().clone())
        });
        let why = match resident {
            None => "the running build holds no native type for it",
            Some(resident) if self.held_nowhere(ty, &resident) => {
                "the runner holds its members at no instance"
            }
            Some(_) => return None,
        };
        if let Some(native) = native {
            self.sourced
                .borrow_mut()
                .push((native, at.clone().into_boxed_str()));
        }
        if self.verbose {
            eprintln!(
                "rawr: crate type {at} is first used by the program's call of {}, as {why}: from \
                 source in this compile",
                path.join("::")
            );
        }
        found.push((
            seed,
            module.into_iter().map(ImmutableString::from).collect(),
        ));
        Some(true)
    }

    /// Whether the carrier holds the function at one of `paths` at some
    /// instance. A compile with no carrier says no.
    fn holds_call(&self, paths: &[&str]) -> bool {
        self.carrier.is_some_and(|carrier| {
            paths.iter().any(|path| {
                self.registry
                    .item(path)
                    .and_then(rawr_runtime::host::item::Definition::imported_identity)
                    .and_then(|selector| carrier.holds(selector))
                    == Some(true)
            })
        })
    }

    /// Whether the build holds `ty`, the resident type at `at`, nowhere
    /// ([`held_nowhere`]). A compile with no carrier says no.
    fn held_nowhere(&self, ty: &Fetched, at: &str) -> bool {
        self.carrier.is_some_and(|carrier| {
            held_nowhere((self.configuration, self.registry, carrier), ty, at)
        })
    }
}

/// Whether the carrier holds no member of `ty`'s impls, the resident type
/// at `at`, at any instance: each such member the registry declares with
/// its identity (`Carrier::holds`). A type the registry declares no member
/// of is held nowhere when the runner holds no structural row of it and
/// no held item names it ([`named_by_held`]) either, as iced_core's
/// `text::Input`, whose members all run from source, where M1's base uses
/// no text input. A type a field of a type the runner holds names is held
/// with that type ([`in_held_field`]).
fn held_nowhere(
    (configuration, registry, carrier): (
        &Configuration,
        &rawr_runtime::host::Registry,
        &rawr_import_model::runner::manifest::Carrier,
    ),
    ty: &Fetched,
    at: &str,
) -> bool {
    let mut asked = false;
    for name in configuration.member_names_of(ty) {
        let Some(selector) = registry
            .item(&format!("{at}::{name}"))
            .and_then(rawr_runtime::host::item::Definition::imported_identity)
        else {
            continue;
        };
        match carrier.holds(selector) {
            Some(true) => return false,
            Some(false) => asked = true,
            None => {}
        }
    }
    if in_held_field(registry, at) {
        return false;
    }
    asked || !(registry.holds_rows_of(at) || named_by_held(registry, carrier, at))
}

/// Whether a field of a type of the module of `at` that the runner holds a
/// structural row of names the type at `at`: rustc compiled the one into
/// the build with the other, as iced_core's `InputMethod<String>`, which
/// `Shell` holds, holds `Option<Preedit<String>>`, so it is resident
/// (D1156.1) and one compile never holds it from source too (D1143.1).
fn in_held_field(registry: &rawr_runtime::host::Registry, at: &str) -> bool {
    use rawr_runtime::host::type_def::Shape;
    let Some((module, _)) = at.rsplit_once("::") else {
        return false;
    };
    let names = names_type(registry, at);
    registry.children(module).iter().any(|name| {
        let path = format!("{module}::{name}");
        path != at
            && registry.type_(&path).is_some_and(|holder| {
                let names_it = match holder.shape() {
                    Shape::Struct { fields, .. } => {
                        fields.iter().any(|field| field.ty().mentions(&names))
                    }
                    Shape::Enum { variants, .. } => variants
                        .iter()
                        .flat_map(|variant| variant.fields())
                        .any(|field| field.ty().mentions(&names)),
                    Shape::Opaque | Shape::Trait(_) => false,
                };
                names_it && registry.holds_rows_of(&path)
            })
    })
}

/// Whether a type of a signature or a shape is the one at `at`, by its
/// path or its crate's identity of it.
fn names_type(
    registry: &rawr_runtime::host::Registry,
    at: &str,
) -> impl Fn(&rawr_runtime::host::type_ref::Type) -> bool {
    use rawr_runtime::host::type_ref::Shape;
    let identity = registry
        .type_(at)
        .and_then(|definition| definition.identity().imported())
        .cloned();
    let at = at.to_owned();
    move |ty| match ty.shape() {
        Shape::Registered { path, .. } => path.to_string() == at,
        Shape::Imported { identity: held, .. } => identity.as_ref() == Some(held),
        _ => false,
    }
}

/// Whether the function at `bytes` of `text` returns the type `name` by its
/// bare name, so at its parameters' defaults: `-> Preedit`, never `->
/// Self` or `-> Preedit<T>`.
fn returns_bare(text: &str, bytes: std::ops::Range<usize>, name: &str) -> bool {
    use rawr_resolve::project::polyglot::Token;
    let mut depth = 0_usize;
    let mut output = None;
    let tokens = rawr_resolve::project::polyglot::placed(text)
        .into_iter()
        .filter(|(_, at)| bytes.contains(at))
        .map(|(token, _)| token)
        .collect::<Vec<_>>();
    for (index, token) in tokens.iter().enumerate() {
        match token {
            Token::Punct(b'(') => depth += 1,
            Token::Punct(b')') => depth = depth.saturating_sub(1),
            Token::Punct(b'>')
                if depth == 0
                    && output.is_none()
                    && index > 0
                    && tokens[index - 1] == Token::Punct(b'-') =>
            {
                output = Some(index + 1);
            }
            Token::Punct(b'{') | Token::Ident("where", _) if depth == 0 => {
                return output.is_some_and(|output| {
                    (output..index).any(|at| {
                        matches!(tokens[at], Token::Ident(written, _) if written == name)
                            && tokens[at + 1] != Token::Punct(b'<')
                    })
                });
            }
            _ => {}
        }
    }
    false
}

/// Whether the carrier holds an item of the module of `at`, or a member of
/// a type of that module, whose signature names the type at `at`: rustc
/// compiled the type into the build with it, as a build that holds
/// `marked::<i32>` of `fn marked<T>(T, Option<Mark<T>>)` holds
/// `Mark<i32>`.
fn named_by_held(
    registry: &rawr_runtime::host::Registry,
    carrier: &rawr_import_model::runner::manifest::Carrier,
    at: &str,
) -> bool {
    let Some((module, _)) = at.rsplit_once("::") else {
        return false;
    };
    let names = names_type(registry, at);
    let holds = |path: &str| {
        registry.overloads(path).into_iter().flatten().any(|item| {
            let signature = item.signature();
            item.imported_identity()
                .is_some_and(|selector| carrier.holds(selector) == Some(true))
                && signature
                    .parameters()
                    .iter()
                    .chain([signature.output()])
                    .any(|ty| ty.mentions(&names))
        })
    };
    registry.children(module).iter().any(|name| {
        let path = format!("{module}::{name}");
        holds(&path)
            || registry
                .children(&path)
                .iter()
                .any(|member| holds(&format!("{path}::{member}")))
    })
}

/// Each path the body of the function at `bytes` of `text` writes a
/// struct literal at, by its segments, as `Menu` of `Menu { .. }` and
/// `Self` of `Self { .. }`: a path whose last segment starts upper case
/// and that a `{` follows. A path after `struct`, `enum`, `union`,
/// `impl`, `for`, `dyn` or `->` names a type an item writes, never a
/// literal. The path may name no struct, as a constant that a block
/// follows: the caller resolves it.
fn literal_paths(text: &str, bytes: std::ops::Range<usize>) -> Vec<Vec<String>> {
    use rawr_resolve::project::polyglot::Token;
    let tokens = rawr_resolve::project::polyglot::placed(text)
        .into_iter()
        .filter(|(_, at)| bytes.contains(at))
        .collect::<Vec<_>>();
    // The body starts at the first `{`: what comes before is the
    // signature, whose result type a `{` follows too.
    let Some(body) = tokens
        .iter()
        .position(|(token, _)| *token == Token::Punct(b'{'))
    else {
        return Vec::new();
    };
    let mut paths = BTreeSet::new();
    let mut index = body + 1;
    while index < tokens.len() {
        let Token::Ident(first, _) = tokens[index].0 else {
            index += 1;
            continue;
        };
        let before = tokens[..index].iter().rev().map(|(token, _)| *token);
        let after_path = matches!(tokens[index - 1].0, Token::Punct(b':'));
        let item_type = matches!(
            tokens[index - 1].0,
            Token::Ident("struct" | "enum" | "union" | "impl" | "for" | "dyn", _)
        ) || before.take(2).eq([Token::Punct(b'>'), Token::Punct(b'-')]);
        let mut path = vec![first.to_owned()];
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
            path.push((*next).to_owned());
            index += 3;
        }
        let literal = matches!(tokens.get(index), Some((Token::Punct(b'{'), _)))
            && path
                .last()
                .is_some_and(|name| name.starts_with(|first: char| first.is_ascii_uppercase()));
        if literal && !after_path && !item_type {
            paths.insert(path);
        }
    }
    paths.into_iter().collect()
}

/// The path of each generic type a field of a struct of `text` named in
/// `structs` writes with one of `structs` among its arguments, as
/// `Scrollable` of `list: Scrollable<'a, Message, List<'a, 'b, T, Message,
/// Theme>, Theme>` in `overlay::menu`'s `Overlay`, whose `List` is the
/// module's too.
fn field_generics(text: &str, structs: &BTreeSet<&str>) -> Vec<Vec<String>> {
    use rawr_resolve::project::polyglot::Token;
    let tokens = rawr_resolve::project::polyglot::placed(text)
        .into_iter()
        .map(|(token, _)| token)
        .collect::<Vec<_>>();
    let mut paths = BTreeSet::new();
    let mut index = 0;
    while index + 1 < tokens.len() {
        let is_struct = matches!(tokens[index], Token::Ident("struct", _))
            && matches!(tokens[index + 1], Token::Ident(name, _) if structs.contains(name));
        index += 1;
        if !is_struct {
            continue;
        }
        // The struct's body: its fields, from the first `{` or `(` after
        // its generics and `where` clause, to the one that closes it.
        let Some(open) = tokens[index..]
            .iter()
            .position(|token| matches!(token, Token::Punct(b'{' | b'(' | b';')))
            .map(|at| at + index)
        else {
            break;
        };
        let mut depth = 0_usize;
        let mut end = open;
        for (at, token) in tokens.iter().enumerate().skip(open) {
            match token {
                Token::Punct(b'{' | b'(') => depth += 1,
                Token::Punct(b'}' | b')') => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        end = at;
                        break;
                    }
                }
                _ => {}
            }
        }
        let fields = &tokens[open..end];
        for (at, token) in fields.iter().enumerate() {
            let Token::Ident(head, _) = token else {
                continue;
            };
            if fields.get(at + 1) != Some(&Token::Punct(b'<')) {
                continue;
            }
            // The path's segments before `head`, each after a `::`.
            let mut path = vec![(*head).to_owned()];
            let mut back = at;
            while back >= 3
                && fields[back - 1] == Token::Punct(b':')
                && fields[back - 2] == Token::Punct(b':')
            {
                let Token::Ident(segment, _) = fields[back - 3] else {
                    break;
                };
                path.insert(0, segment.to_owned());
                back -= 3;
            }
            let mut depth = 0_usize;
            let mut names_one = false;
            for (offset, argument) in fields[at + 1..].iter().enumerate() {
                // The `>` of a `->` closes no argument list.
                let arrow = fields[at + offset] == Token::Punct(b'-');
                match argument {
                    Token::Punct(b'<') => depth += 1,
                    Token::Punct(b'>') if !arrow => {
                        depth = depth.saturating_sub(1);
                        if depth == 0 {
                            break;
                        }
                    }
                    Token::Ident(name, _) if structs.contains(name) => names_one = true,
                    _ => {}
                }
            }
            if names_one && !structs.contains(head) {
                paths.insert(path);
            }
        }
        index = end;
    }
    paths.into_iter().collect()
}

/// The name of each function of its own type the body of the function
/// at `bytes` of `text` calls as `Self::name(..)`, as `Self` of
/// `Self::with_direction(content, Direction::default())`.
fn own_calls(text: &str, bytes: std::ops::Range<usize>) -> Vec<String> {
    use rawr_resolve::project::polyglot::Token;
    let tokens = rawr_resolve::project::polyglot::placed(text)
        .into_iter()
        .filter(|(_, at)| bytes.contains(at))
        .map(|(token, _)| token)
        .collect::<Vec<_>>();
    // The body starts at the first `{`, as in [`literal_paths`].
    let Some(body) = tokens.iter().position(|token| *token == Token::Punct(b'{')) else {
        return Vec::new();
    };
    let mut names = BTreeSet::new();
    for window in tokens[body..].windows(5) {
        if let [Token::Ident("Self", _), Token::Punct(b':'), Token::Punct(b':'), Token::Ident(name, _), Token::Punct(b'(')] =
            window
        {
            names.insert((*name).to_owned());
        }
    }
    names.into_iter().collect()
}

/// Each path that names a type in the signature of the function at
/// `bytes` of `text`, up to its body ([`type_paths`]).
fn signature_paths(text: &str, bytes: std::ops::Range<usize>) -> Vec<Vec<String>> {
    use rawr_resolve::project::polyglot::Token;
    let tokens = rawr_resolve::project::polyglot::placed(text);
    let end = tokens
        .iter()
        .find(|(token, at)| bytes.contains(at) && *token == Token::Punct(b'{'))
        .map_or(bytes.end, |(_, at)| *at);
    type_paths(&tokens, std::slice::from_ref(&(bytes.start..end)))
}

/// The path the function at `bytes` of `text` writes its result's type at,
/// as `Container` in `fn container<'a, W, Theme>(content: W) ->
/// Container<'a, W, Theme>`, where the result's type arguments name one of
/// the function's own type parameters, so its instance is the call's.
/// `None` for a function with no result, a result that isn't a path (`impl
/// Trait`, a reference, a tuple), or one at no parameter of the function.
fn written_result(text: &str, bytes: std::ops::Range<usize>) -> Option<Vec<String>> {
    use rawr_resolve::project::polyglot::Token;
    // A lifetime's name is no type parameter: the tokens drop its quote.
    let tokens = rawr_resolve::project::polyglot::placed(text)
        .into_iter()
        .filter(|(_, at)| bytes.contains(at) && !text[..*at].ends_with('\''))
        .map(|(token, _)| token)
        .collect::<Vec<_>>();
    let mut index = tokens
        .iter()
        .position(|token| matches!(token, Token::Ident("fn", _)))?
        + 2;
    // The function's own type parameters: each name after `<` or `,` at
    // the generics' top level.
    let mut parameters = BTreeSet::new();
    if tokens.get(index) == Some(&Token::Punct(b'<')) {
        let mut depth = 0_usize;
        let mut starts = true;
        while let Some(token) = tokens.get(index) {
            match token {
                Token::Punct(b'<') => {
                    depth += 1;
                    starts = depth == 1;
                }
                Token::Punct(b'>') => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                Token::Punct(b',') if depth == 1 => starts = true,
                Token::Ident("const", _) if starts => {}
                Token::Ident(name, _) if starts => {
                    parameters.insert(*name);
                    starts = false;
                }
                _ => starts = false,
            }
            index += 1;
        }
    }
    // The result follows the `->` at the top level of the signature, past
    // its parameters, whose closures' bounds write arrows of their own.
    let mut depth = 0_usize;
    let arrow = loop {
        match (tokens.get(index)?, tokens.get(index + 1)) {
            (Token::Punct(b'-'), Some(Token::Punct(b'>'))) if depth == 0 => break index + 2,
            (Token::Punct(b'-'), Some(Token::Punct(b'>'))) => index += 1,
            (Token::Punct(b'(' | b'[' | b'<'), _) => depth += 1,
            (Token::Punct(b')' | b']' | b'>'), _) => depth = depth.saturating_sub(1),
            (Token::Punct(b'{' | b';'), _) | (Token::Ident("where", _), _) if depth == 0 => {
                return None;
            }
            _ => {}
        }
        index += 1;
    };
    let mut index = arrow;
    let Some(Token::Ident(first, _)) = tokens.get(index) else {
        return None;
    };
    if matches!(*first, "impl" | "dyn") {
        return None;
    }
    let mut path = vec![(*first).to_owned()];
    index += 1;
    while let (Some(Token::Punct(b':')), Some(Token::Punct(b':')), Some(Token::Ident(next, _))) = (
        tokens.get(index),
        tokens.get(index + 1),
        tokens.get(index + 2),
    ) {
        path.push((*next).to_owned());
        index += 3;
    }
    if tokens.get(index) != Some(&Token::Punct(b'<')) {
        return None;
    }
    let mut depth = 0_usize;
    let mut generic = false;
    while let Some(token) = tokens.get(index) {
        match token {
            Token::Punct(b'<') => depth += 1,
            Token::Punct(b'>') => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Token::Ident(name, _) => generic |= parameters.contains(name),
            _ => {}
        }
        index += 1;
    }
    generic.then_some(path)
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
    use rawr_resolve::project::polyglot::Token;
    let tokens = rawr_resolve::project::polyglot::placed(text);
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
                Token::Ident(bound, _) if depth == 0 && rawr_lower::asks_beyond_class(bound) => {
                    return true;
                }
                _ => {}
            }
            index += 1;
        }
    }
    false
}

/// The crate types `used` gives at `positions`, a trait's stand-in's
/// (`verdict::Verdict::StandIn`), each by the path `registry`, the
/// build's, holds it at: each is first used, so it runs from source and
/// its values cross at the stand-in (D1152.5).
pub(crate) fn stood_in(
    used: &ImportedUse,
    positions: &[usize],
    registry: &rawr_runtime::host::Registry,
) -> Vec<ImmutableString> {
    positions
        .iter()
        .filter_map(|position| match used.types.get(*position)? {
            Type::Nominal { definition, .. } => {
                let identity =
                    rawr_runtime::host::type_def::import::Identity::new(*definition.as_bytes());
                Some(registry.imported_type_name(&identity)?.to_string().into())
            }
            _ => None,
        })
        .collect()
}

/// Whether `using` names a crate type itself, its declaration,
/// constructor, field or variant, of a type `registry`, the build's, holds
/// natively: the type is resident, so no round runs its module from
/// source (D1156.1), as iced's `Size<f32>` an opened `Container` makes
/// stays the floor's. [`of_uses`] takes it from each caller's registry.
pub(crate) fn resident(using: &ImportedUse, registry: &rawr_runtime::host::Registry) -> bool {
    matches!(namespace(&using.selector), Namespace::Type) && resident_type(&using.path, registry)
}

/// Whether the crate type at `path` is one `registry`, the build's, holds
/// natively: resident, so neither it nor a member of its impls runs from
/// source (D1156.1).
pub(crate) fn resident_type(path: &str, registry: &rawr_runtime::host::Registry) -> bool {
    registry
        .type_(&rawr_runtime::host::path::public(path))
        .is_some()
}

/// Whether `registry`, the build's, holds the crate item it binds at
/// `path` (`prepared::bound_at`) natively at some instance.
pub(crate) fn held(path: &str, registry: &rawr_runtime::host::Registry) -> bool {
    registry.entry(path).is_some()
}

/// The path of the crate item `using` names, by its segments: a trait's
/// member over its `Self` (`Widget::__rawr_self::_boxed`) is the trait's
/// own member, as rustc writes it, and a provided one runs from source
/// (D1144.5).
fn item_path(using: &ImportedUse) -> Vec<String> {
    rawr_import_vocabulary::surface::member::written(&using.path)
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
    source: rawr_runtime::program::source::Id,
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
