//! Crate instantiation: revealing the program's uses of imported crates,
//! and instantiating the generic crate items and impls they reach.

#[cfg(feature = "rust-import")]
use super::entry::Body;
#[cfg(feature = "rust-import")]
use super::instances::Instances;
use super::models::Models;
use super::sequence;
use super::ty::{Float, Int, Ty};
#[cfg(feature = "rust-import")]
use super::{
    body_source, contains_open_literal, holds_value, impl_surface_type, kept, lifetime_text,
    mentions_parameter, names_param, source_span, ImportedContext, ImportedUse, Parser,
};
#[cfg(feature = "rust-import")]
use rawr_resolve::instantiation::{Instantiated, Instantiation, Member};
#[cfg(feature = "rust-import")]
use rawr_resolve::method;
#[cfg(feature = "rust-import")]
use rawr_resolve::{item, Error, LoweringFailure, Program};
use rawr_runtime::resolved;
use rawr_runtime::{type_def, ImmutableString, Span};
#[cfg(feature = "rust-import")]
use rawr_runtime::{Engine, Shared};
#[cfg(feature = "rust-import")]
use std::collections::{BTreeMap, BTreeSet};

/// Each `impl Trait<A> for Owner` of a generic trait: the impl's own
/// parameters, the one each of the owner's type arguments is when it is
/// one (`T` of `Wrapper<T>`), and the trait's arguments.
pub(super) type ImplArguments = Vec<(
    Box<[ImmutableString]>,
    Box<[Option<ImmutableString>]>,
    Box<[resolved::Type]>,
)>;

#[cfg(feature = "rust-import")]
pub fn imported<A: rawr_runtime::host::ImportAllocation>(
    engine: &Engine,
    revealed: &Revealed,
    allocation: &mut A,
    mut kept: Option<&mut kept::Lowerings>,
    refused: &dyn Fn(&Error) -> bool,
) -> Result<ImportedOutput, rawr_resolve::ImportedFailure> {
    let (program, instances) = (revealed.program(), revealed.instances());
    // The models the compile's reveal built and extended (#2698).
    let models = revealed.models().clone();
    let mut uses = Vec::new();
    let mut dependencies = BTreeSet::new();
    let mut allocation_failure = None;
    let mut offset = 0;
    // A body that misses an item Rawr doesn't know doesn't stop the pass:
    // the next bodies' misses are asked for with it (#662).
    let mut missed = None;
    let bodies = checked_bodies(program, instances);
    // A check lent the lowerings of an owner that checks the program
    // again on each save lowers again only the sources whose check reads
    // something that changed: the others' uses are the earlier check's.
    let mut checks = kept
        .as_deref_mut()
        .and_then(|kept| kept::Checks::open(engine, kept, program, &models));
    let mut keys = BTreeMap::new();
    if let Some(checks) = &checks {
        for body in &bodies {
            keys.entry(body.source).or_insert_with(|| {
                checks.key(
                    body.source,
                    program,
                    bodies
                        .iter()
                        .filter(|other| other.source == body.source)
                        .map(|other| (other.key, &other.body)),
                )
            });
        }
    }
    let mut reused = BTreeSet::new();
    // The kept expansion sources the bodies lowered again read, which the
    // lowerings name once the checks give them back.
    let mut named = rawr_import_vocabulary::expand::kept::Named::new();
    // What each source lowered again found so far, and whether each of its
    // bodies lowered.
    let mut lowered_sources = BTreeMap::<rawr_runtime::program::source::Id, (Finding, bool)>::new();
    // Each program method whose body runs only where native code lends,
    // and each call of a program trait method outside its trait's method
    // (#2698).
    let mut lending = BTreeMap::new();
    let mut method_calls = Vec::new();
    let mut dropped = Vec::new();
    // Each instance each source's bodies looked up, those that bind
    // nothing among them, which a kept check is valid by (D1167.2).
    let mut looked =
        BTreeMap::<rawr_runtime::program::source::Id, super::demand::BoundInstances>::new();
    // The text of each source checked again but for its bodies', which
    // each body's key writes with its own text.
    let mut outlines = BTreeMap::new();
    for checked in &bodies {
        let source = checked.source;
        if reused.contains(&source) {
            continue;
        }
        if !lowered_sources.contains_key(&source)
            && let (Some(checks), Some(key)) = (checks.as_mut(), keys.get(&source))
            && let Some(kept) = checks.reuse((program, source), *key, &models)
        {
            kept.outside
                .charge(allocation)
                .map_err(rawr_resolve::ImportedFailure::Surface)?;
            // Kept by its identity, the source may be at another place in
            // this program than where its uses were found.
            uses.extend(kept.uses.iter().map(|used| ImportedUse {
                source,
                ..used.clone()
            }));
            dependencies.extend(kept.dependencies.iter().cloned());
            reused.insert(source);
            continue;
        }
        // A body whose own text and reads are as they were keeps what an
        // earlier check found of it, in a source checked again (#2736).
        let body_key = checks.as_ref().map(|checks| {
            let outline = *outlines.entry(source).or_insert_with(|| {
                super::entry::outline_of(
                    program.source().text_at(source),
                    bodies
                        .iter()
                        .filter(|other| other.source == source)
                        .filter_map(|other| other.body.span())
                        .collect(),
                )
            });
            let text = checked.body.text(program);
            checks.body_key((program, source), &outline, checked.body, &text)
        });
        if let (Some(checks), Some(body_key)) = (checks.as_mut(), &body_key)
            && let Some(kept) = checks.reuse_body(body_key, &models)
        {
            kept.outside
                .charge(allocation)
                .map_err(rawr_resolve::ImportedFailure::Surface)?;
            let kept_uses = kept.uses.iter().map(|used| ImportedUse {
                source,
                ..used.clone()
            });
            let entry = lowered_sources
                .entry(source)
                .or_insert_with(|| (Finding::default(), true));
            entry.0.uses.extend(kept_uses.clone());
            entry
                .0
                .dependencies
                .extend(kept.dependencies.iter().cloned());
            entry.0.charges.extend(kept.outside.charges.iter().copied());
            entry.0.reads.extend(kept.outside.reads().iter().cloned());
            uses.extend(kept_uses);
            dependencies.extend(kept.dependencies.iter().cloned());
            looked
                .entry(source)
                .or_default()
                .extend(kept.bound.iter().cloned());
            if let Some((method, item)) = &kept.lending {
                lending
                    .entry(method.clone())
                    .or_insert_with(|| item.clone());
            }
            method_calls.extend(
                kept.method_calls
                    .iter()
                    .map(|(callee, call)| (source, callee.clone(), *call)),
            );
            offset = uses.len();
            continue;
        }
        let before = uses.len();
        let mut found = BTreeSet::new();
        let mut charges = Vec::new();
        let mut reads = Vec::new();
        let mut bound = super::demand::BoundInstances::new();
        let mut lower = |recover: bool, failure: &mut Option<rawr_import_vocabulary::Error>| {
            let mut recording = kept::Recording {
                inner: &mut *allocation,
                charges: Vec::new(),
            };
            let asking = kept::Asking::begin();
            let lowered = checked.lower(
                (engine, program),
                &models,
                (offset, recover),
                ImportedContext {
                    native: None,
                    allocation: &mut recording,
                    failure,
                    source,
                    uses: &mut uses,
                    dependencies: &mut found,
                    reads: &mut reads,
                },
                &mut bound,
            );
            reads.extend(asking.end());
            charges.append(&mut recording.charges);
            lowered
        };
        let first = lower(false, &mut allocation_failure);
        // Only a body that lowered with no miss keeps what it found.
        let clean = first.0.is_ok() && first.1.is_empty();
        let (lowered, more) = again(first, || lower(true, &mut None));
        looked
            .entry(source)
            .or_default()
            .extend(bound.iter().cloned());
        // A function that binds a crate-source module's concrete item
        // binds nothing when rawr can't hold the item: nothing calls it,
        // and interpreted code that reaches the item fails at its call. A
        // miss is asked for, as any body's is, and one the importer was
        // asked for and refuses (`refused`) binds nothing too.
        if let Err(error) = &lowered
            && LoweringFailure::miss_of(error).is_none_or(refused)
            && let Some(key) = checked
                .key
                .filter(|key| rawr_runtime::naming::is_binding(key.modules(), key.name()))
        {
            // Never silently: the item the binding names is then missing
            // from every runner of the configuration, and a save that
            // reaches it is refused far from here (#2698).
            if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
                eprintln!(
                    "rawr: {} in `{}` binds nothing: {error}",
                    key.name(),
                    program.source().identity_at(source)
                );
            }
            dropped.push(Dropped {
                source,
                span: error.primary_span(),
                reason: error.to_string().into(),
            });
            uses.truncate(before);
            continue;
        }
        let entry = lowered_sources
            .entry(source)
            .or_insert_with(|| (Finding::default(), true));
        let outside = kept::Outside::new(charges.clone(), reads.clone());
        entry.0.charges.append(&mut charges);
        kept::name(&reads, &mut named);
        entry.0.reads.append(&mut reads);
        let lowered = body(lowered, more, &mut allocation_failure, source, &mut missed)?;
        let Some(lowered) = lowered else {
            entry.1 = false;
            dependencies.append(&mut found);
            if let Some(checks) = checks.as_mut() {
                checks.count_body();
            }
            continue;
        };
        let lends = match (&lowered.instances.lending, &checked.body) {
            (Some(item), Body::Method(definition)) => {
                Some((definition.key().clone(), item.clone()))
            }
            _ => None,
        };
        if let Some((method, item)) = &lends {
            lending
                .entry(method.clone())
                .or_insert_with(|| item.clone());
        }
        method_calls.extend(
            lowered
                .instances
                .method_calls
                .iter()
                .map(|(callee, call)| (source, callee.clone(), *call)),
        );
        for operation in &lowered.ops {
            found.extend(operation.dependencies());
        }
        if let Some(checks) = checks.as_mut() {
            match body_key.filter(|_| clean) {
                Some(key) => checks.keep_body(
                    key,
                    &uses[before..],
                    found.clone(),
                    outside,
                    bound,
                    lends,
                    lowered.instances.method_calls.clone().into_boxed_slice(),
                ),
                None => checks.count_body(),
            }
        }
        entry.0.uses.extend(uses[before..].iter().cloned());
        entry.0.dependencies.extend(found.iter().cloned());
        dependencies.append(&mut found);
        offset = uses.len();
    }
    super::entry::refuse_lending_calls(
        &lending,
        method_calls
            .iter()
            .map(|(source, callee, call)| (*source, callee, *call)),
    )
    .map_err(rawr_resolve::ImportedFailure::Lowering)?;
    let checked = lowered_sources.len();
    if let Some(checks) = checks.as_mut() {
        for (source, (found, lowered)) in lowered_sources {
            if let (true, Some(key)) = (lowered, keys.get(&source)) {
                checks.keep(
                    (program, source),
                    *key,
                    found.uses,
                    found.dependencies,
                    kept::Outside::new(found.charges, found.reads),
                    looked.get(&source),
                );
            }
        }
    }
    if let (None, Some(checks)) = (&missed, checks.as_mut()) {
        checks.succeeded();
    }
    // The checks give back what they kept before the count goes in.
    drop(checks);
    if let Some(kept) = kept {
        kept.named().append(&mut named);
        kept.count_checked(checked);
    }
    if let Some(missed) = missed {
        return Err(rawr_resolve::ImportedFailure::Lowering(missed));
    }
    // What the templates' generic reads reach at the crates' own types,
    // bound up front (`Instances::ahead`).
    let own = uses.len();
    uses.extend(instances.ahead.iter().cloned());
    one_spelling(&mut uses);
    defined(&mut uses, &models.host);
    let mut prepared = uses[own..].to_vec();
    prepared.sort_unstable();
    prepared.dedup();
    uses.sort_unstable();
    uses.dedup();
    let (rows, uses): (Vec<_>, Vec<_>) = uses.into_iter().partition(|used| used.stand_in_row);
    let programs = Programs::of(program);
    let impls = native_impls(program, &models, &programs)?.into_boxed_slice();
    Ok(ImportedOutput {
        uses: uses.into_boxed_slice(),
        rows: rows.into_boxed_slice(),
        prepared: prepared.into_boxed_slice(),
        impls,
        programs,
        dropped: dropped.into_boxed_slice(),
    })
}

/// Each use of a type's declaration or structure with the definition of
/// the type its path names, which the runner's coverage finds the type's
/// row by, whichever re-export reached it: iced_widget's
/// `core::mouse::Interaction` is iced_core's `mouse::Interaction` (#2810).
#[cfg(feature = "rust-import")]
pub(super) fn defined(uses: &mut [ImportedUse], host: &rawr_runtime::host::Registry) {
    for used in uses {
        if matches!(
            used.selector,
            rawr_identity::Selector::Declaration
                | rawr_identity::Selector::StructConstructor(_)
                | rawr_identity::Selector::StructField(_)
                | rawr_identity::Selector::EnumVariant { .. }
        ) {
            used.definition = host
                .type_(&used.path)
                .and_then(|ty| ty.identity().imported())
                .map(|identity| Box::new(*identity.as_bytes()));
        }
    }
}

/// Each use of an item its selector names, spelled by the least of the
/// paths its uses at the same types spell it by (a member of an opaque
/// type keeps its own, `opaque_member`): one defined item at one
/// instance is one adapter, whichever dependency, hidden segment or
/// re-export a body reaches it through (D1118), as iced's `Widget` is one
/// trait under `iced_core` and every crate that re-exports it.
#[cfg(feature = "rust-import")]
fn one_spelling(uses: &mut [ImportedUse]) {
    type Instance<'u> = (
        &'u rawr_identity::Selector,
        &'u [rawr_import_vocabulary::classify::representability::convert::Type],
        &'u [rawr_import_vocabulary::classify::representability::convert::Constant],
        &'u [rawr_resolve::imported_use::ImportedFunctionUse],
        &'u [rawr_resolve::imported_use::ImportedMapperUse],
        bool,
        &'u [rawr_import_vocabulary::surface::instance::Slot],
        Option<[u8; 32]>,
        Option<&'u str>,
    );
    fn instance(using: &ImportedUse) -> Option<Instance<'_>> {
        rawr_runtime::host::defined::crate_item(&using.selector)?;
        // A member of an opaque type, as the `next` of each iterator iced's
        // `Layout::iter` and `Layout::iter_mut` give, is its trait's item
        // at a `Self` only its path names.
        if rawr_runtime::host::defined::opaque_member(&using.path) {
            return None;
        }
        Some((
            &using.selector,
            &using.types,
            &using.constants,
            &using.functions,
            &using.mappers,
            using.callable,
            &using.slots,
            using.application,
            owner_name(using),
        ))
    }
    // A trait's provided method an impl leaves to the trait is one item
    // for every type whose impl does, as `Diffed::lifted` of `Label` and
    // of `Mark` is: its `Self` is the type its path names, whose name
    // tells the types apart, whichever path spells it.
    fn owner_name(using: &ImportedUse) -> Option<&str> {
        if !matches!(using.selector, rawr_identity::Selector::Method { .. }) {
            return None;
        }
        let (owner, _) = using.path.rsplit_once("::")?;
        Some(owner.rsplit_once("::").map_or(owner, |(_, name)| name))
    }
    let mut least = BTreeMap::<Instance<'_>, ImmutableString>::new();
    for using in uses.iter() {
        if let Some(key) = instance(using) {
            least
                .entry(key)
                .and_modify(|path| {
                    if using.path < *path {
                        path.clone_from(&using.path);
                    }
                })
                .or_insert_with(|| using.path.clone());
        }
    }
    let spelled = uses
        .iter()
        .map(|using| instance(using).and_then(|key| least.get(&key)).cloned())
        .collect::<Vec<_>>();
    for (using, path) in uses.iter_mut().zip(spelled) {
        if let Some(path) = path {
            using.path = path;
        }
    }
}

/// What the check of one source it lowered again found so far
/// (`imported`): its uses, the facades it depends on, and what it charged
/// and read outside the program.
#[cfg(feature = "rust-import")]
#[derive(Default)]
struct Finding {
    uses: Vec<ImportedUse>,
    dependencies: BTreeSet<rawr_runtime::host::facade::Dependency>,
    charges: Vec<kept::Charge>,
    reads: Vec<kept::Read>,
}

/// One body the check of the program lowers (`imported`).
#[cfg(feature = "rust-import")]
pub(super) struct CheckedBody<'p> {
    pub(super) body: Body<'p>,
    pub(super) source: rawr_runtime::program::source::Id,
    /// Its item's key; `None` for the entry's statements outside its items.
    key: Option<&'p rawr_runtime::item::Key>,
}

/// The bodies the check of `program` lowers, in the order it lowers them:
/// its functions, then its methods, then its entry's statements, so the
/// first failure reported is the first rustc reports. A template compiled
/// per instantiation is lowered as its instances only (D629).
#[cfg(feature = "rust-import")]
pub(super) fn checked_bodies<'p>(
    program: &'p Program,
    instances: &Instances,
) -> Vec<CheckedBody<'p>> {
    let functions = program.items().iter().filter_map(|shell| {
        let item::Kind::Function(definition) = &shell.kind else {
            return None;
        };
        let key = shell
            .key
            .as_ref()
            .expect("resolved functions retain stable item keys");
        if instances.templates.contains_key(key) {
            return None;
        }
        Some(CheckedBody {
            body: Body::Function(shell, definition),
            source: shell.source,
            key: Some(key),
        })
    });
    // An impl for a crate's or a builtin type is checked as the crate's own
    // are, so the native items its body uses are demanded too.
    let methods = program
        .methods()
        .iter()
        .chain(program.builtin_methods())
        .filter(|definition| !instances.templates.contains_key(definition.key()))
        .map(|definition| CheckedBody {
            body: Body::Method(definition),
            source: definition.source(),
            key: Some(definition.key()),
        });
    let script = program
        .scripts()
        .iter()
        .find(|script| script.source() == program.source().entry())
        .expect("resolved package programs retain their entry script");
    functions
        .chain(methods)
        .chain(std::iter::once(CheckedBody {
            body: Body::Script(script),
            source: script.source(),
            key: None,
        }))
        .collect()
}

#[cfg(feature = "rust-import")]
impl CheckedBody<'_> {
    /// Lower the body of `program` for its uses alone, its ops numbered
    /// after `offset`, going on past each miss when `recover`s (#662).
    /// Its text is built here, for a source the check lowers again, and
    /// never for its key (#1850). Each instance its calls looked up goes
    /// into `looked`, whether it lowers or not (D1167.2).
    pub(super) fn lower(
        &self,
        (engine, program): (&Engine, &Program),
        models: &Models,
        (offset, recover): (usize, bool),
        mut context: ImportedContext<'_>,
        looked: &mut super::demand::BoundInstances,
    ) -> (Result<super::entry::Lowered, Error>, Vec<Error>) {
        let models = models.for_source(self.source);
        let text = self.body.text(program);
        let context = Some(context.for_source(self.source));
        let template = self
            .key
            .is_some_and(|key| models.templates.contains_key(key));
        let mut parser = match self.body {
            Body::Function(_, definition) | Body::Instance(_, definition, ..) => {
                Parser::for_function(
                    engine,
                    &text,
                    models,
                    definition,
                    self.key
                        .cloned()
                        .expect("resolved functions retain stable item keys"),
                    offset,
                    0,
                    context,
                )
            }
            Body::Method(definition) => {
                match Parser::for_method(engine, &text, models, definition, offset, 0, context) {
                    Ok(parser) => parser,
                    Err(error) => return (Err(error), Vec::new()),
                }
            }
            Body::Script(_) => Parser::new_with_offset(engine, &text, models, offset, 0, context),
            Body::MethodInstance(..) => unreachable!("the check reads no instance"),
        };
        parser.symbolic_only = true;
        parser.recover_misses = recover;
        parser.template_read = template;
        let lowered = match self.body {
            Body::Function(_, definition) | Body::Instance(_, definition, ..) => {
                parser.parse_function_body(definition)
            }
            Body::Method(definition) => parser.parse_method_body(definition),
            Body::Script(_) => parser.parse(),
            Body::MethodInstance(..) => unreachable!("the check reads no instance"),
        };
        looked.append(&mut parser.bound_instances);
        (lowered, std::mem::take(&mut parser.recovered))
    }
}

/// A program whose bodies revealed its opaque outputs, with the instances
/// of its generic members the reveal added and what each instance's body
/// reads (D629): the program the lowering lowers, and its instance tables.
#[cfg(feature = "rust-import")]
pub struct Revealed {
    program: Program,
    instances: Instances,
    /// The compile's one build of the program's models, which its reveal's
    /// rounds extended (#2698).
    models: Models,
}

#[cfg(feature = "rust-import")]
impl Revealed {
    /// `program` with its opaque outputs revealed and the instances its
    /// uses reach added ([`reveal`]). A reveal lent a compiler's lowerings,
    /// `kept`, reads again only the bodies whose reading reads something
    /// that changed (#1646).
    pub fn new<A: rawr_runtime::host::ImportAllocation>(
        engine: &Engine,
        program: Program,
        host: &Shared<rawr_runtime::host::Registry>,
        allocation: &mut A,
        kept: Option<&mut kept::Lowerings>,
    ) -> Result<Self, rawr_resolve::ImportedFailure> {
        Self::sourcing(engine, program, host, allocation, kept, None)
    }

    /// [`Self::new`], each crate generic use a body makes at type
    /// arguments decided by `sourcing`, the verdict against the build the
    /// compile is for: a call it runs from source lowers to the program's
    /// declaration of its item, and every other stays native (D1186.2).
    pub fn sourcing<A: rawr_runtime::host::ImportAllocation>(
        engine: &Engine,
        program: Program,
        host: &Shared<rawr_runtime::host::Registry>,
        allocation: &mut A,
        kept: Option<&mut kept::Lowerings>,
        sourcing: Option<&dyn Sourcing>,
    ) -> Result<Self, rawr_resolve::ImportedFailure> {
        Self::for_purpose(
            Purpose::Plan,
            engine,
            program,
            host,
            allocation,
            (kept, sourcing),
        )
    }

    /// [`Self::sourcing`] for an executable a save swaps in, which lowers
    /// and collects its own uses: the reveal reads no demand ahead for a
    /// later save's adapters, which only the native build's plan reads
    /// (`Purpose`, #2698).
    pub fn executable<A: rawr_runtime::host::ImportAllocation>(
        engine: &Engine,
        program: Program,
        host: &Shared<rawr_runtime::host::Registry>,
        allocation: &mut A,
        kept: Option<&mut kept::Lowerings>,
        sourcing: Option<&dyn Sourcing>,
    ) -> Result<Self, rawr_resolve::ImportedFailure> {
        #[cfg(any(test, feature = "test-fixtures"))]
        let purpose = if READING_AHEAD.get() {
            Purpose::Plan
        } else {
            Purpose::Executable
        };
        #[cfg(not(any(test, feature = "test-fixtures")))]
        let purpose = Purpose::Executable;
        Self::for_purpose(purpose, engine, program, host, allocation, (kept, sourcing))
    }

    /// `program` revealed for `purpose` ([`Self::sourcing`]).
    fn for_purpose<A: rawr_runtime::host::ImportAllocation>(
        purpose: Purpose,
        engine: &Engine,
        program: Program,
        host: &Shared<rawr_runtime::host::Registry>,
        allocation: &mut A,
        (kept, sourcing): (Option<&mut kept::Lowerings>, Option<&dyn Sourcing>),
    ) -> Result<Self, rawr_resolve::ImportedFailure> {
        // What the kept lowerings keep on disk names what `host` holds,
        // which a check's registry holds apart from its engine's (#2736).
        let mut kept = kept;
        if let Some(kept) = kept.as_deref_mut() {
            kept.over(host);
        }
        let mut program = program;
        let mut instances = Instances {
            purpose,
            ..Instances::default()
        };
        // The compile's own generation, which its executable is issued for
        // (D553): its models are built once, here, and each round extends
        // them (#2698).
        rawr_resolve::steps::next("reveal › models and interface");
        let generation = rawr_runtime::program::GenerationId::issue();
        let mut models = Models::build(engine, &program, &instances, host, generation);
        reveal(
            engine,
            (&mut program, &mut instances),
            &mut models,
            allocation,
            (kept, sourcing),
        )
        .map_err(|failure| failure.placed(program.source()))?;
        rawr_resolve::steps::next("reveal › extending with the last instances");
        models.extend(engine, &program, &instances);
        Ok(Self {
            program,
            instances,
            models,
        })
    }

    /// The generation the compile is issued for, which its runtime model
    /// is of.
    pub fn generation(&self) -> rawr_runtime::program::GenerationId {
        self.models.runtime.generation()
    }

    /// The runtime's model of the revealed program, for its generation.
    pub fn model(&self) -> &rawr_runtime::program::model::Model {
        &self.models.runtime
    }

    /// The models of the revealed program, which its lowering reads.
    pub(super) const fn models(&self) -> &Models {
        &self.models
    }

    /// The revealed program.
    pub const fn program(&self) -> &Program {
        &self.program
    }

    /// The instance tables the reveal filled.
    pub const fn instances(&self) -> &Instances {
        &self.instances
    }
}

/// What a reveal is for (#2698). Each reveal selects templates, finds the
/// instances native code calls back and those the program's calls reach,
/// and binds the exact native instances its bodies' calls fix. Only a
/// plan for the native build also reads ahead, at the runner's fixed
/// arguments, for the adapters a later save may need (`demand::read`,
/// `Instances::ahead`): an executable a save swaps in lowers its own
/// operations and collects their uses, which never read that list.
#[cfg(feature = "rust-import")]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Purpose {
    /// The native build's plan, which binds what a later save may need.
    #[default]
    Plan,
    /// An executable a save swaps in.
    Executable,
}

#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
thread_local! {
    /// Whether an executable's reveal reads ahead as the native build's
    /// plan's does: what a test of a save that skips that walk compares
    /// the save with (#2698).
    static READING_AHEAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `compile` with each executable's reveal reading ahead
/// (`READING_AHEAD`).
#[cfg(all(any(test, feature = "test-fixtures"), feature = "rust-import"))]
pub(super) fn reading_ahead<T>(compile: impl FnOnce() -> T) -> T {
    READING_AHEAD.set(true);
    let compiled = compile();
    READING_AHEAD.set(false);
    compiled
}

/// rustc's opaque return types of imported traits (`fn app() -> impl
/// IntoElement`): the hidden type is the body's, so each such function's
/// body is checked once against an inference variable in the `impl
/// Trait`'s place, and the signature names the type it binds from then on.
/// Callers, the runner and the native side then see one concrete type, as
/// rustc's codegen does; that callers may use more than the trait's methods
/// is a leniency `cargo check` reports. A body that calls another such
/// function waits for that one's reveal, round by round.
#[cfg(feature = "rust-import")]
fn reveal<A: rawr_runtime::host::ImportAllocation>(
    engine: &Engine,
    (program, instances): (&mut Program, &mut Instances),
    models: &mut Models,
    allocation: &mut A,
    (kept, sourcing): (Option<&mut kept::Lowerings>, Option<&dyn Sourcing>),
) -> Result<(), rawr_resolve::ImportedFailure> {
    rawr_resolve::steps::next("reveal › instance templates");
    instance_templates(program, instances);
    // A program that runs crate code from source reads its bodies' crate
    // uses in the instance rounds, which decide each by the verdict, as
    // where a template's calls are read (D1186.2).
    let sourcing = sourcing.filter(|sourcing| sourcing.appends() || from_source(program));
    // A reveal lent a compiler's lowerings reads again only the bodies
    // whose reading reads something that changed (#1646), and replays the
    // last reveal while the program differs from that one's only inside
    // bodies whose readings find what they found (#2698).
    let mut readings = kept.map(|kept| kept::Readings::open(engine, kept));
    if let Some(readings) = readings.as_mut() {
        readings.start(
            (program, models),
            kept::How {
                purpose: match instances.purpose {
                    Purpose::Plan => 0,
                    Purpose::Executable => 1,
                },
                sourcing: sourcing.map(Sourcing::appends),
            },
        );
    }
    let instancing = body_templates(
        engine,
        (program, instances),
        models,
        allocation,
        (readings.as_mut(), Candidates::Program),
    )?;
    let instancing = instancing || sourcing.is_some();
    let opaque = |output: Option<&resolved::Type>| output.is_some_and(resolved::Type::has_opaque);
    let mut pending = program
        .items()
        .iter()
        .enumerate()
        .filter(|(_, shell)| {
            matches!(&shell.kind, item::Kind::Function(definition)
                if opaque(definition.output.as_ref()))
                && !shell
                    .key
                    .as_ref()
                    .is_some_and(|key| instances.templates.contains_key(key))
        })
        .map(|(index, _)| Member::Function(index))
        .chain(
            // A program's methods, and those of its impls for builtin
            // types, as a crate's `impl<T: Fn(&S) -> W> ViewFn<S> for T`
            // run from source is for every callable (`FN_OWNER`).
            program
                .methods()
                .iter()
                .chain(program.builtin_methods())
                .filter(|definition| {
                    opaque(Some(definition.output()))
                        && !instances.templates.contains_key(definition.key())
                })
                .map(|definition| Member::Method(definition.id())),
        )
        .collect::<Vec<_>>();
    // Generic functions compiled per instantiation (D629) take part round
    // by round: a call's types may come from a revealed output, and an
    // instance's own output may be opaque.
    let mut instance_rounds = 0;
    loop {
        let added = if instancing && instance_rounds < MAX_INSTANCE_ROUNDS {
            instance_rounds += 1;
            instance_round(
                engine,
                (program, instances),
                models,
                allocation,
                (readings.as_mut(), sourcing),
            )?
        } else {
            Vec::new()
        };
        // An instance comes before its callers, so a round that reveals
        // nothing reports the instance's own failure first.
        for &added in added.iter().rev() {
            match added {
                Member::Function(index) => {
                    if let item::Kind::Function(definition) = &program.items()[index].kind
                        && opaque(definition.output.as_ref())
                    {
                        pending.insert(0, added);
                    }
                }
                Member::Method(id) => {
                    if opaque(Some(program.method(id).output())) {
                        pending.insert(0, added);
                    }
                }
            }
        }
        if pending.is_empty() {
            if added.is_empty() && !std::mem::take(&mut instances.appended) {
                break;
            }
            continue;
        }
        rawr_resolve::steps::next("reveal › opaque outputs");
        models.extend(engine, program, instances);
        let mut revealed = Vec::new();
        let mut waiting = Vec::new();
        let mut first_failure = None;
        let mut first_unknown = None;
        // A reveal's failure is the program's, so a miss against native
        // code it meets is recorded as the lowering's would be (#2004).
        let native = program.native().cloned();
        for &next in &pending {
            // A body whose calls this round's pieces declare reveals once
            // the next round reads them so (`Instances::unsettled`).
            let key = match next {
                Member::Function(index) => program.items()[index].key.as_ref(),
                Member::Method(id) => Some(program.method(id).key()),
            };
            if key.is_some_and(|key| instances.unsettled.contains(key)) {
                waiting.push(next);
                continue;
            }
            let mut uses = Vec::new();
            let mut dependencies = BTreeSet::new();
            // Nothing keeps what revealing an opaque body reads.
            let mut reads = Vec::new();
            let mut allocation_failure = None;
            let recovered;
            let (source, result) = match next {
                Member::Function(index) => {
                    let shell = &program.items()[index];
                    let item::Kind::Function(definition) = &shell.kind else {
                        unreachable!("pending functions are function items");
                    };
                    let body_source = body_source(
                        definition
                            .body
                            .text
                            .as_deref()
                            .unwrap_or_else(|| program.source().text_at(shell.source)),
                        &definition.body,
                    );
                    let output = definition
                        .output
                        .as_ref()
                        .expect("an opaque function declares its output");
                    let mut lower =
                        |recover: bool, failure: &mut Option<rawr_import_vocabulary::Error>| {
                            let mut parser = Parser::for_function(
                                engine,
                                &body_source,
                                models.for_source(shell.source),
                                definition,
                                shell
                                    .key
                                    .clone()
                                    .expect("resolved functions retain stable item keys"),
                                0,
                                0,
                                Some(ImportedContext {
                                    native: native.as_deref(),
                                    allocation: &mut *allocation,
                                    failure,
                                    source: shell.source,
                                    uses: &mut uses,
                                    dependencies: &mut dependencies,
                                    reads: &mut reads,
                                }),
                            );
                            parser.symbolic_only = true;
                            parser.recover_misses = recover;
                            let result = parser.opaque_expected(output).and_then(|expected| {
                                parser.return_ty = Some(expected.clone());
                                parser.revealing = Some(expected.clone());
                                parser.parse_function_body(definition)?;
                                parser.fix_opaque(output, &expected)?;
                                let hidden = parser.inference.resolve(&expected);
                                named_output(output, &hidden, &parser.models)
                            });
                            (result, std::mem::take(&mut parser.recovered))
                        };
                    let first = lower(false, &mut allocation_failure);
                    let (result, more) = again(first, || lower(true, &mut None));
                    recovered = more;
                    (shell.source, result)
                }
                Member::Method(id) => {
                    let definition = program.method(id);
                    let body_source = source_span(
                        definition
                            .body_text()
                            .unwrap_or_else(|| program.source().text_at(definition.source())),
                        definition.body(),
                    );
                    let mut lower =
                        |recover: bool, failure: &mut Option<rawr_import_vocabulary::Error>| {
                            let mut parser = match Parser::for_method(
                                engine,
                                &body_source,
                                models.for_source(definition.source()),
                                definition,
                                0,
                                0,
                                Some(ImportedContext {
                                    native: native.as_deref(),
                                    allocation: &mut *allocation,
                                    failure,
                                    source: definition.source(),
                                    uses: &mut uses,
                                    dependencies: &mut dependencies,
                                    reads: &mut reads,
                                }),
                            ) {
                                Ok(parser) => parser,
                                Err(error) => return (Err(error), Vec::new()),
                            };
                            parser.symbolic_only = true;
                            parser.recover_misses = recover;
                            let output = definition.output();
                            let result = parser.opaque_expected(output).and_then(|expected| {
                                parser.return_ty = Some(expected.clone());
                                parser.revealing = Some(expected.clone());
                                parser.parse_method_body(definition)?;
                                parser.fix_opaque(output, &expected)?;
                                let hidden = parser.inference.resolve(&expected);
                                named_output(output, &hidden, &parser.models)
                            });
                            (result, std::mem::take(&mut parser.recovered))
                        };
                    let first = lower(false, &mut allocation_failure);
                    let (result, more) = again(first, || lower(true, &mut None));
                    recovered = more;
                    (definition.source(), result)
                }
            };
            if let Some(readings) = readings.as_mut() {
                readings.name(&reads);
            }
            match recovered_result(result, recovered, &mut allocation_failure, source) {
                Ok(output) => revealed.push((next, output)),
                Err(rawr_resolve::ImportedFailure::Surface(error)) => {
                    return Err(rawr_resolve::ImportedFailure::Surface(error));
                }
                // A body that passes another body's opaque output to a
                // crate before that output is revealed, as
                // `center(window.view(id))` does when `Window::view` comes
                // later, waits for it. When nothing reveals, a failure that
                // names an item Rawr doesn't know comes first: the crate is
                // asked for it, after which `Window::view` may reveal.
                Err(rawr_resolve::ImportedFailure::Lowering(failure)) => {
                    waiting.push(next);
                    if failure.names_unknown() {
                        // Every body's miss is asked for at once (#662).
                        match &mut first_unknown {
                            Some(first) => LoweringFailure::also(first, failure),
                            None => first_unknown = Some(failure),
                        }
                    } else {
                        match &mut first_failure {
                            Some(first) => LoweringFailure::also(first, failure),
                            None => first_failure = Some(failure),
                        }
                    }
                }
            }
        }
        // What the rounds after it read of the program, which a replay
        // holds while it is what the last reveal's stage revealed.
        if let Some(readings) = readings.as_mut() {
            readings.revealed(&revealed, &waiting);
        }
        // A round that reveals nothing, adds no instance and appends no
        // piece has no other reveal to wait for. A body that calls a crate
        // function whose piece the round appended, as M1's `view` calls
        // iced's `container(..)` on a base that never named it, reveals
        // once the next round reads it with the piece's declaration
        // (D1187.3, #2698).
        if revealed.is_empty() && added.is_empty() && !std::mem::take(&mut instances.appended) {
            // A check's round that missed what a crate may give still
            // lowers the bodies that read no unrevealed output, for what
            // they miss, so the next round asks for it all (D1189.2).
            let mut failure = match (first_unknown, first_failure) {
                (Some(mut unknown), Some(failure)) => {
                    unknown.also(failure);
                    Some(unknown)
                }
                (unknown, failure) => unknown.or(failure),
            }
            .expect("an unrevealed round keeps its failure");
            if failure.missed() && instances.purpose == Purpose::Plan {
                failure.keep(super::gather::unrevealed_misses(
                    engine,
                    (&*program, &*instances),
                    &*models,
                    &mut *allocation,
                    &waiting,
                ));
            }
            return Err(rawr_resolve::ImportedFailure::Lowering(failure));
        }
        let members = revealed.iter().map(|(next, _)| *next).collect::<Vec<_>>();
        for (next, output) in revealed {
            program.reveal_output(next, output);
        }
        models.reveal(engine, program, instances, &members);
        pending = waiting;
    }
    // What the reveal keeps of its readings, on disk among it, which the
    // last round's own step would otherwise be billed for.
    rawr_resolve::steps::next("reveal › keeping readings");
    if let Some(readings) = &mut readings {
        readings.succeeded();
    }
    drop(readings);
    Ok(())
}

/// `written` with each opaque `impl Trait` replaced by the hidden type the
/// body bound in its place (`hidden` is the whole output, resolved).
#[cfg(feature = "rust-import")]
pub(super) fn named_output(
    written: &resolved::Type,
    hidden: &Ty,
    models: &Models,
) -> Result<resolved::Type, Error> {
    let span = match written {
        resolved::Type::Unit(span)
        | resolved::Type::Tuple { span, .. }
        | resolved::Type::Reference { span, .. } => *span,
        resolved::Type::Path(path) => path.span,
    };
    if let Some(trait_name) = written.opaque_trait() {
        // The item's own type parameter names itself, as `W` does where
        // `impl<T: Fn(&S) -> W, W: Widget> ViewFn<S> for T`'s `fn view(&self,
        // state: &S) -> impl Widget { self(state) }` returns it.
        if let Ty::Param(name, super::ty::Parameter::Declared) = hidden {
            return Ok(resolved::Type::Path(resolved::Path {
                name: name.clone(),
                target: resolved::Target::Parameter,
                arguments: Box::new([]),
                span,
            }));
        }
        return named_type(hidden, models, span).ok_or_else(|| Error::UnsupportedNominalSyntax {
            construct: format!(
                "`impl {trait_name}` whose body returns `{}`, a type that can't be named in a \
                 signature,",
                hidden.name(models)
            )
            .into(),
            source: span,
        });
    }
    if !written.has_opaque() {
        return Ok(written.clone());
    }
    Ok(match (written, hidden) {
        (resolved::Type::Tuple { members, span }, Ty::Tuple(hidden)) => resolved::Type::Tuple {
            members: members
                .iter()
                .zip(hidden.iter())
                .map(|(member, hidden)| named_output(member, hidden, models))
                .collect::<Result<_, _>>()?,
            span: *span,
        },
        (
            resolved::Type::Reference {
                mutable,
                lifetime,
                target,
                span,
            },
            Ty::Reference { target: hidden, .. },
        ) => resolved::Type::Reference {
            mutable: *mutable,
            lifetime: *lifetime,
            target: Box::new(named_output(target, hidden, models)?),
            span: *span,
        },
        (resolved::Type::Path(path), _) => {
            let mut inner = match hidden {
                Ty::Option(element)
                | Ty::Array { element, .. }
                | Ty::Boxed(element)
                | Ty::Counted(_, element)
                | Ty::Weak(_, element) => {
                    vec![&**element]
                }
                Ty::Result(ok, err) => vec![&**ok, &**err],
                Ty::Host { arguments, .. } | Ty::Script(_, arguments) => arguments.iter().collect(),
                _ => Vec::new(),
            }
            .into_iter();
            let mut arguments = Vec::with_capacity(path.arguments.len());
            for argument in &path.arguments {
                arguments.push(match argument {
                    resolved::Argument::Type(ty) => {
                        let hidden = inner.next().unwrap_or(&Ty::Unknown);
                        resolved::Argument::Type(named_output(ty, hidden, models)?)
                    }
                    resolved::Argument::Lifetime(span) => resolved::Argument::Lifetime(*span),
                });
            }
            resolved::Type::Path(resolved::Path {
                arguments: arguments.into_boxed_slice(),
                ..path.clone()
            })
        }
        _ => written.clone(),
    })
}

/// The header type naming `ty`, a body's resolved type, as a signature
/// writes it: `None` for a type no signature names (a closure, an
/// iterator chain) or one still unknown.
pub(super) fn named_type(ty: &Ty, models: &Models, span: Span) -> Option<resolved::Type> {
    let builtin = |name: &str, arguments: Vec<resolved::Type>| {
        resolved::Type::Path(resolved::Path {
            name: name.into(),
            target: resolved::Target::Builtin,
            arguments: arguments
                .into_iter()
                .map(resolved::Argument::Type)
                .collect(),
            span,
        })
    };
    let named = |ty: &Ty| named_type(ty, models, span);
    let all = |types: &[Ty]| types.iter().map(named).collect::<Option<Vec<_>>>();
    Some(match ty {
        Ty::Unit => resolved::Type::Unit(span),
        Ty::Bool => builtin("bool", Vec::new()),
        Ty::Char => builtin("char", Vec::new()),
        Ty::String => builtin("String", Vec::new()),
        Ty::UnsizedStr => builtin(rawr_runtime::resolved::UNSIZED_STR, Vec::new()),
        // A `&str` is the `String` path with the reference's lifetime.
        Ty::Str => resolved::Type::Path(resolved::Path {
            name: "String".into(),
            target: resolved::Target::Builtin,
            arguments: Box::new([resolved::Argument::Lifetime(span)]),
            span,
        }),
        // An unsuffixed literal falls back to `i32` or `f64`, as in rustc.
        Ty::Int(Int::Var(_)) => builtin("i32", Vec::new()),
        Ty::Int(kind) => builtin(kind.name(), Vec::new()),
        Ty::Float(Float::Var(_)) => builtin("f64", Vec::new()),
        Ty::Float(kind) => builtin(kind.name(), Vec::new()),
        // `!`, as iced's `Never` is std's `Infallible`: a message no widget
        // sends.
        Ty::Never => builtin(rawr_runtime::item::type_ref::NEVER_TYPE, Vec::new()),
        // std's errors of a parse, by name.
        Ty::ParseError(error) => builtin(error.name(), Vec::new()),
        Ty::Ordering => builtin("Ordering", Vec::new()),
        Ty::Time(time) => builtin(time.name(), Vec::new()),
        Ty::Option(element) => builtin("Option", vec![named(element)?]),
        Ty::Result(ok, err) => builtin("Result", vec![named(ok)?, named(err)?]),
        Ty::Array { element, kind } => builtin(
            &match kind {
                sequence::Kind::Array(sequence::Length::Fixed(length)) => {
                    rawr_runtime::item::type_ref::array_name(*length)
                }
                sequence::Kind::Array(sequence::Length::Param(name)) => {
                    rawr_runtime::item::type_ref::named_array_name(name)
                }
                sequence::Kind::Array(sequence::Length::Infer(_)) => return None,
                sequence::Kind::Vec => "Vec".into(),
                sequence::Kind::Slice => rawr_runtime::item::type_ref::SLICE_TYPE.into(),
                sequence::Kind::Deque => "VecDeque".into(),
            },
            vec![named(element)?],
        ),
        Ty::Boxed(target) => builtin("Box", vec![named(target)?]),
        Ty::Counted(counter, target) => builtin(counter.name(), vec![named(target)?]),
        Ty::Weak(counter, target) => builtin(counter.weak_name(), vec![named(target)?]),
        Ty::Tuple(members) => resolved::Type::Tuple {
            members: all(members)?.into_boxed_slice(),
            span,
        },
        Ty::Reference { mutable, target } => resolved::Type::Reference {
            mutable: *mutable,
            lifetime: None,
            target: Box::new(named(target)?),
            span,
        },
        Ty::Host { proof, arguments } => resolved::Type::Path(resolved::Path {
            name: proof.definition.path().into(),
            target: resolved::Target::Host {
                definition: proof.definition.clone(),
                owner: proof.owner.clone(),
            },
            arguments: arguments
                .iter()
                .map(|argument| match argument {
                    // A closure a crate value holds, as iced's `Map<W, F,
                    // A>` from `Widget::map` does: `fn(A) -> B`, as the
                    // bridge boxes it (T417).
                    Ty::Callable { inputs, output, .. }
                    | Ty::Fn { inputs, output }
                    | Ty::FnItem { inputs, output, .. }
                    | Ty::FnChoice { inputs, output, .. } => {
                        let mut types = all(inputs)?;
                        types.push(named(output)?);
                        Some(builtin(rawr_runtime::item::type_ref::FN_TYPE, types))
                    }
                    argument => named(argument),
                })
                .collect::<Option<Vec<_>>>()?
                .into_iter()
                .map(resolved::Argument::Type)
                .collect(),
            span,
        }),
        Ty::Script(definition, arguments) => {
            let declared = models.definition(*definition).definition();
            resolved::Type::Path(resolved::Path {
                name: declared.name().into(),
                target: resolved::Target::Script {
                    definition: *definition,
                    identity: type_def::Identity::Script(declared.key().clone()),
                },
                arguments: all(arguments)?
                    .into_iter()
                    .map(resolved::Argument::Type)
                    .collect(),
                span,
            })
        }
        // The runner's stand-in for a crate trait, which a program
        // callable's output crosses as (D1200.1): the trait's object,
        // marked apart from its boxed one.
        #[cfg(feature = "rust-import")]
        Ty::Dyn(trait_name, bindings, super::ty::Auto::StandIn) => {
            let mut arguments = super::dyn_arguments(bindings)
                .iter()
                .map(named)
                .collect::<Option<Vec<_>>>()?;
            for (name, ty) in bindings
                .iter()
                .filter(|(name, _)| name.parse::<usize>().is_err())
            {
                arguments.push(builtin(
                    &format!("{}{name}", rawr_runtime::item::type_ref::BINDING_PREFIX),
                    vec![named(ty)?],
                ));
            }
            arguments.push(builtin(
                &format!(
                    "{}{}",
                    rawr_runtime::item::type_ref::BINDING_PREFIX,
                    resolved::OBJECT_STAND_IN
                ),
                vec![resolved::Type::Unit(span)],
            ));
            builtin(&format!("{}{trait_name}", resolved::DYN_PREFIX), arguments)
        }
        // A boxed closure, as iced's `Catalog::Class<'a>` of `Theme` is:
        // `fn(A) -> B`, as the bridge boxes it (T417). A function item is
        // its signature's callable stand-in (D1137.5), a function value at
        // runtime as a `fn` pointer is.
        Ty::Callable { inputs, output, .. }
        | Ty::Fn { inputs, output }
        | Ty::FnItem { inputs, output, .. } => {
            let mut types = all(inputs)?;
            types.push(named(output)?);
            builtin(rawr_runtime::item::type_ref::FN_TYPE, types)
        }
        _ => return None,
    })
}

/// Whether rawr compiles `function` once per instantiation its callers use:
/// a generic parameter of its touches a crate's types, by its signature
/// naming it inside a crate type, by a bound naming a crate's trait, or by
/// an `Into` bound into a std type Rawr's std holds (D629).
#[cfg(feature = "rust-import")]
pub(super) fn instanced(function: &item::Function) -> bool {
    function
        .generics
        .iter()
        .any(|generic| generic.host || host_into(generic).is_some())
}

/// The native type `generic`'s `Into` bound converts into: `PathBuf` of
/// `impl Into<PathBuf>`, a std type Rawr's std holds, or `Background` of
/// a crate's `impl Into<Background>`. A crate's `impl From<Its> for
/// PathBuf` is a member of `Its` (the `into` of core's blanket `Into`), as
/// iced's `impl From<Color> for Background` is of `Color`, so only a body
/// that reads the parameter at the caller's type reaches it, as rustc's
/// monomorphised body does.
#[cfg(feature = "rust-import")]
fn host_into(generic: &item::Generic) -> Option<&resolved::Type> {
    generic
        .trait_arguments
        .iter()
        .find_map(|(trait_name, arguments)| match &arguments[..] {
            [target @ resolved::Type::Path(resolved::Path {
                target: resolved::Target::Host { .. },
                ..
            })] if trait_name.as_str() == "Into" => Some(target),
            _ => None,
        })
}

/// Each of `parameters` its signature writes as one of `generics` bounded
/// by an `Into` into a native type (`host_into`), with that type at
/// `substituted`, an instance's types: `path` of `fn load(path: impl
/// Into<PathBuf>)`.
#[cfg(feature = "rust-import")]
pub(super) fn into_conversions(
    parameters: &[item::Parameter],
    generics: &[item::Generic],
    substituted: &[(ImmutableString, resolved::Type)],
) -> Box<[(ImmutableString, resolved::Type)]> {
    parameters
        .iter()
        .filter_map(|parameter| {
            let resolved::Type::Path(resolved::Path {
                name,
                target: resolved::Target::Parameter,
                arguments,
                ..
            }) = &parameter.ty
            else {
                return None;
            };
            if !arguments.is_empty() {
                return None;
            }
            let generic = generics.iter().find(|generic| generic.name.text == *name)?;
            Some((
                parameter.name.text.clone(),
                substitute_parameters(host_into(generic)?, substituted),
            ))
        })
        .collect()
}

/// Whether rawr compiles the script method `definition` once per
/// instantiation its callers use, as `instanced` decides for a function: a
/// generic parameter of its impl or its own touches a crate's types (D629).
/// That holds for a trait impl's method as for an inherent one: `impl<T>
/// Add<Vector<T>> for Point<T>`'s `add` reads a crate's `Vector<T>` at
/// each `T` its callers give, as rustc monomorphises it.
/// A crate-source module's generic impl method is crate code, which rustc
/// compiles only at the types its callers give, whether its impl is
/// inherent or of a trait: any type parameter makes it a template (D1144.5),
/// as iced's `State::new<T: 'static>`, whose body boxes its `T` as `dyn
/// Any`, and iced_runtime's `impl<T> Debug for Task<T>`, whose `fmt` spells
/// `type_name::<T>()` at each instance.
/// Its key starts at the crate-source module, or, for a crate type that
/// stays native, its generic inherent methods are held by the trait
/// `crate_source::inherent` names, keyed at the type as any builtin
/// owner's method is: `Tally::diff_children(&mut self, items: &mut [impl
/// Shown])`.
#[cfg(feature = "rust-import")]
pub(super) fn instanced_method(definition: &method::Definition) -> bool {
    let crate_source = definition
        .key()
        .modules()
        .first()
        .is_some_and(|module| rawr_runtime::naming::is_name(module))
        || definition
            .trait_name()
            .is_some_and(|name| rawr_runtime::naming::is_inherent(name));
    if crate_source {
        return definition
            .generics()
            .iter()
            .any(|generic| generic.constant.is_none());
    }
    // A method of an impl for every callable of a signature, as a crate's
    // `impl<T: Fn(&S) -> W, W: Widget> ViewFn<S> for T`, is the program's
    // at each callable, as a script type's is.
    let callable = definition.builtin_owner().is_some_and(|owner| {
        rawr_resolve::builtin_owner(owner).is_some_and(|(code, _)| code == rawr_resolve::FN_OWNER)
    });
    (definition.builtin_owner().is_none() || callable)
        && definition
            .generics()
            .iter()
            .any(|generic| generic.host || host_into(generic).is_some())
}

/// Whether rawr compiles the `from` of a script `impl From<S>` for a
/// crate's type once per instantiation its callers use: the impl's own
/// parameter is one of the crate type's arguments, as `M` of `impl<'a, M>
/// From<Mine> for Slot<'a, M>`, which the crate takes at one type at each
/// use (D629). Each conversion binds its instance (`select_conversion`).
#[cfg(feature = "rust-import")]
pub(super) fn instanced_crate_impl(definition: &method::Definition) -> bool {
    definition.conversion().is_some()
        && definition.builtin_owner().is_some_and(|owner| {
            matches!(
                owner,
                resolved::Type::Path(resolved::Path {
                    target: resolved::Target::Host { .. },
                    ..
                })
            ) && mentions_parameter(owner)
        })
}

/// What names an instance among its template's: a digest of the names of
/// the types its parameters take, so one instance has one name in every
/// generation, whatever order a generation adds its instances in (D1141.3,
/// D1165.1). A held value's call reaches it by that name.
#[cfg(feature = "rust-import")]
pub(super) fn identity_suffix(names: &[ImmutableString]) -> String {
    use sha2::Digest as _;
    let mut digest = sha2::Sha256::new();
    for name in names {
        digest.update(name.as_bytes());
        digest.update([0]);
    }
    digest.finalize()[..8]
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// An instance a compile's rounds added (D1165.1): its template and the
/// type each of its parameters took, as that round had them, so a later
/// generation's rounds add it again at the same types, under the same
/// name, and lower it as it was unless what it reads changed (D1165.4).
#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CarriedInstance {
    template: rawr_runtime::item::Key,
    types: Box<[Ty]>,
}

/// By its template and its types' outlines (`Ty::hash_outline`): two equal
/// instances hash alike.
#[cfg(feature = "rust-import")]
impl std::hash::Hash for CarriedInstance {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.template.hash(state);
        self.types.len().hash(state);
        for ty in &self.types {
            ty.hash_outline(state);
        }
    }
}

/// The script types and the functions and methods a program has, by
/// their identities, which a carried instance's types must all name: a
/// carried instance at a type a save removed is no instance of the new
/// generation's (D1165.1). Made once a round, as each carried instance's
/// types ask it.
#[cfg(feature = "rust-import")]
struct Held<'p> {
    types: BTreeSet<type_def::Id>,
    functions: BTreeSet<&'p rawr_runtime::item::Key>,
}

#[cfg(feature = "rust-import")]
impl<'p> Held<'p> {
    /// What `program` has.
    fn of(program: &'p Program) -> Self {
        Self {
            types: program
                .types()
                .iter()
                .map(type_def::Definition::id)
                .collect(),
            functions: program
                .items()
                .iter()
                .filter_map(|shell| shell.key.as_ref())
                .chain(program.methods().iter().map(method::Definition::key))
                .collect(),
        }
    }

    /// Whether the program still has each script type and named function
    /// `ty` holds.
    fn holds(&self, ty: &Ty) -> bool {
        !super::ty::contains(ty, &|leaf| match leaf {
            Ty::Script(id, _) => !self.types.contains(id),
            Ty::FnItem { key, .. } => !self.functions.contains(key.as_ref()),
            _ => false,
        })
    }
}

/// The names of `types`, which key an instance, when each is a type a
/// signature can name: each written by what it is, whichever path reaches
/// it, as rustc compiles one instance per type and not per spelling. One
/// type reached as `iced::Theme` and as `__rawr_source_iced_widget::Theme`
/// is one instance, under one name in every generation (D1118, D1141.3).
#[cfg(feature = "rust-import")]
pub(super) fn instance_names(types: &[Ty], models: &Models) -> Option<Vec<ImmutableString>> {
    types
        .iter()
        .map(|ty| {
            named_type(ty, models, Span::NONE)?;
            Some(callable_stand_in(ty).spelled(models, super::ty::Spelling::Identity))
        })
        .collect()
}

/// The type an instance takes at a position `ty` holds (D1137.5): a
/// function item or a closure crosses as the callable stand-in of its
/// signature, so each signature at a position is one instance, as the
/// `fn` pointer `named_type` writes for it.
#[cfg(feature = "rust-import")]
fn callable_stand_in(ty: &Ty) -> std::borrow::Cow<'_, Ty> {
    match ty {
        Ty::FnItem { inputs, output, .. } => std::borrow::Cow::Owned(Ty::Fn {
            inputs: inputs.clone(),
            output: output.clone(),
        }),
        ty => std::borrow::Cow::Borrowed(ty),
    }
}

#[cfg(feature = "rust-import")]
pub(super) use rawr_runtime::resolved::substitute_parameters;

/// The calls of generic functions compiled per instantiation that a body
/// makes, with the types each gives, resolved once the body is read, and
/// each call's span.
#[cfg(feature = "rust-import")]
pub(super) fn take_instance_calls(
    parser: &mut Parser<'_>,
) -> Vec<(rawr_runtime::item::Key, Vec<Ty>, Span)> {
    std::mem::take(&mut parser.instance_calls)
        .into_iter()
        .map(|(key, types, call)| {
            let types = types
                .iter()
                .map(|ty| parser.inference.resolve(ty))
                .collect::<Vec<_>>();
            (key, types, call)
        })
        // A literal still open is one of a body that stopped before its
        // end, which settles it: `50` may be the `u32` a bound's impl
        // picks, so its call waits for a reading that settles it.
        .filter(|(_, types, _)| !types.iter().any(contains_open_literal))
        .collect()
}

/// Rust's fallback once a body is read to its end: a literal its calls
/// leave open, as `24` of `.rounded(24)` that only `impl Into<Radius>`
/// bounds, is an `i32` or `f64`, as rustc settles it, so the call has an
/// instance at that type (`take_instance_calls`).
#[cfg(feature = "rust-import")]
pub(super) fn fall_back_open_literals(parser: &mut Parser<'_>) {
    let open = parser
        .instance_calls
        .iter()
        .flat_map(|(_, types, _)| types.iter())
        .map(|ty| parser.inference.resolve(ty))
        .filter_map(|ty| super::ty::literal_fallback(&ty).map(|fallback| (ty, fallback)))
        .collect::<Vec<_>>();
    for (ty, fallback) in open {
        parser.unify_type(&ty, &fallback);
    }
}

/// Each template whose instances a body's reading read: each one its calls
/// bind (`bind_instance`), those `take_instance_calls` drops among them.
#[cfg(feature = "rust-import")]
pub(super) fn called_templates(parser: &Parser<'_>) -> BTreeSet<rawr_runtime::item::Key> {
    parser
        .instance_calls
        .iter()
        .map(|(key, ..)| key.clone())
        .collect()
}

/// A use of a script impl of a crate's trait (`Parser::impl_uses`): the
/// impl item's index, its parameters' types, and the trait's arguments
/// with its defaults filled in.
pub(super) type ImplUse = (usize, Vec<(ImmutableString, Ty)>, UseArguments);

/// A trait's arguments at a use of a script impl, its defaults filled in.
pub(super) type UseArguments = Vec<Ty>;

/// The uses a body makes of script impls of crate traits (`Parser::
/// impl_uses`), resolved once the body is read.
#[cfg(feature = "rust-import")]
pub(super) fn take_impl_uses(parser: &mut Parser<'_>) -> Vec<ImplUse> {
    std::mem::take(&mut parser.impl_uses)
        .into_iter()
        .map(|(index, types, arguments)| {
            let types = types
                .into_iter()
                .map(|(name, ty)| (name, parser.inference.resolve(&ty)))
                .collect();
            let arguments = arguments
                .iter()
                .map(|ty| parser.inference.resolve(ty))
                .collect();
            (index, types, arguments)
        })
        .collect()
}

/// Compiles each generic function that touches a crate's types once per
/// instantiation its checked callers use, as Rust monomorphises it (D629).
/// Every body but the templates' is read for its calls, round by round
/// beside `reveal`'s, as an instance's own calls may need instances in turn
/// and a call's types may come from a revealed output. Each instance is a
/// function item of its own, whose signature names the types its template's
/// parameters take and whose body reads them as those types. Each call
/// binds to its instance (`bind_instance`), and a template's own body is
/// never lowered.
/// Lists each template (`instanced`), and whether there is one.
#[cfg(feature = "rust-import")]
pub(super) fn instance_templates(program: &Program, instances: &mut Instances) -> bool {
    let templates = program
        .items()
        .iter()
        .filter_map(|shell| match &shell.kind {
            item::Kind::Function(definition) if instanced(definition) => shell.key.clone(),
            _ => None,
        })
        .chain(
            program
                .methods()
                .iter()
                .filter(|definition| instanced_method(definition))
                .map(|definition| definition.key().clone()),
        )
        .chain(
            program
                .builtin_methods()
                .iter()
                .filter(|definition| {
                    instanced_crate_impl(definition) || instanced_method(definition)
                })
                .map(|definition| definition.key().clone()),
        )
        .collect::<Vec<_>>();
    for template in &templates {
        instances.templates.entry(template.clone()).or_default();
    }
    // A script impl of a crate's trait whose own parameters touch a crate's
    // types (`impl<R: renderer::Renderer> Widget<M, T, R> for Quad`): its
    // functions are templates, compiled for each use a crate's bound makes
    // of the impl.
    for (index, shell) in program.items().iter().enumerate() {
        if let item::Kind::Impl(implementation) = &shell.kind {
            impl_templates(program, instances, index, implementation);
        }
    }
    !instances.templates.is_empty()
}

/// List the impl at `index` and its functions as templates when it is a
/// script impl of a crate's trait whose own parameters touch a crate's
/// types ([`instance_templates`]).
#[cfg(feature = "rust-import")]
fn impl_templates(
    program: &Program,
    instances: &mut Instances,
    index: usize,
    implementation: &item::Impl,
) {
    // Its parameters touch a crate's types where a crate's trait bounds
    // one, or where a function's signature names one, which the runner
    // writes at a type (a component's `update(..) -> Option<Message>`).
    let signatures = || {
        implementation.functions.iter().any(|function| {
            function
                .parameters
                .iter()
                .map(|parameter| &parameter.ty)
                .chain(function.output.as_ref())
                .any(mentions_parameter)
        })
    };
    if !matches!(implementation.trait_, Some(item::TraitImpl::Native { .. }))
        || implementation.generics.is_empty()
        || !(implementation.generics.iter().any(|generic| generic.host) || signatures())
    {
        return;
    }
    instances.impls.entry(index).or_default();
    for function in implementation.functions.iter() {
        if let item::Lowering::NominalMethod(id) = function.body.lowering
            && let Some(definition) = program.methods().get(id.index())
        {
            instances
                .templates
                .entry(definition.key().clone())
                .or_default();
        }
    }
}

/// Which of a program's generic members [`body_templates`] reads.
#[cfg(feature = "rust-import")]
#[derive(Clone, Copy)]
pub(super) enum Candidates<'a> {
    /// Each of the program's.
    Program,
    /// The function items a round's pieces appended, by their indices
    /// (`Program::append_piece`, D1187.3): no other member changed. What
    /// appended them may hold their crate's template facts
    /// (`Sourcing::erased`, D1188.1).
    Appended(&'a [usize], &'a dyn Sourcing),
}

#[cfg(feature = "rust-import")]
impl<'a> Candidates<'a> {
    fn holds(self, member: Member) -> bool {
        match (self, member) {
            (Self::Program, _) => true,
            (Self::Appended(items, _), Member::Function(index)) => items.contains(&index),
            (Self::Appended(..), Member::Method(_)) => false,
        }
    }

    /// What decides these candidates' erased reads from their crate's
    /// template facts, when anything does.
    fn sourcing(self) -> Option<&'a dyn Sourcing> {
        match self {
            Self::Program => None,
            Self::Appended(_, sourcing) => Some(sourcing),
        }
    }
}

/// Each member of `appended`, the items a round's pieces appended
/// (`Program::append_piece`), that is compiled per instance, as
/// [`instance_templates`] finds of the program's: a function, a method of
/// an appended type's impl, and an impl of a crate's trait with its
/// functions, so the next round instantiates what a coercion of the type
/// to that trait's object dispatches to (D1186 (d), #2698). No earlier
/// member changed.
#[cfg(feature = "rust-import")]
fn appended_templates(program: &Program, instances: &mut Instances, appended: &[usize]) {
    for &index in appended {
        let Some(shell) = program.items().get(index) else {
            continue;
        };
        match &shell.kind {
            item::Kind::Function(definition) if instanced(definition) => {
                if let Some(key) = &shell.key {
                    instances.templates.entry(key.clone()).or_default();
                }
            }
            item::Kind::Impl(implementation) => {
                for function in implementation.functions.iter() {
                    if let item::Lowering::NominalMethod(id) = function.body.lowering
                        && let Some(definition) = program.methods().get(id.index())
                        && instanced_method(definition)
                    {
                        instances
                            .templates
                            .entry(definition.key().clone())
                            .or_default();
                    }
                }
                impl_templates(program, instances, index, implementation);
            }
            _ => {}
        }
    }
}

/// The generic functions and methods whose signatures name no crate type
/// but whose bodies pass a generic parameter of theirs to a crate's item, or
/// to a generic compiled per instantiation: they touch a crate's types only
/// in their bodies, and are compiled per instantiation too (D629). Each is
/// read once with its parameters erased, and again while another joins the
/// templates. Whether any template is listed.
#[cfg(feature = "rust-import")]
pub(super) fn body_templates<A: rawr_runtime::host::ImportAllocation>(
    engine: &Engine,
    (program, instances): (&Program, &mut Instances),
    models: &mut Models,
    allocation: &mut A,
    (mut readings, read): (Option<&mut kept::Readings<'_>>, Candidates<'_>),
) -> Result<bool, rawr_resolve::ImportedFailure> {
    // A method of an impl of the program's own trait is one too, as the
    // blanket `impl<'a, T, Message> IntoView<'a, Message> for T` whose
    // `into_content` calls a generic compiled per instantiation: rustc
    // selects its impl at each call's types.
    let traits = program
        .items()
        .iter()
        .filter_map(|shell| match &shell.kind {
            item::Kind::Trait(declared) => Some(declared.name.text.clone()),
            _ => None,
        })
        .collect::<BTreeSet<_>>();
    // A function's or method's key, with its index among its kind.
    let mut candidates = program
        .items()
        .iter()
        .enumerate()
        .filter_map(|(index, shell)| match &shell.kind {
            item::Kind::Function(definition) if !definition.generics.is_empty() => {
                shell.key.clone().map(|key| (key, Member::Function(index)))
            }
            _ => None,
        })
        .chain(
            program
                .methods()
                .iter()
                .enumerate()
                .filter(|(_, definition)| {
                    !definition.generics().is_empty()
                        && definition
                            .trait_name()
                            .is_none_or(|name| traits.contains(name))
                        && definition.builtin_owner().is_none()
                })
                .map(|(index, definition)| {
                    (
                        definition.key().clone(),
                        Member::Method(method::Id::from_index(index)),
                    )
                }),
        )
        .chain(
            program
                .builtin_methods()
                .iter()
                .filter(|definition| {
                    definition.owner().builtin_code() == Some(rawr_resolve::BLANKET_OWNER)
                        && definition
                            .trait_name()
                            .is_some_and(|name| traits.contains(name))
                })
                .map(|definition| (definition.key().clone(), Member::Method(definition.id()))),
        )
        .filter(|(key, member)| !instances.templates.contains_key(key) && read.holds(*member))
        .collect::<Vec<_>>();
    let sourcing = read.sourcing();
    // One native code calls at the types its check recorded is compiled per
    // instantiation whatever its body reaches, as `Sidebar::into_element`
    // boxing a crate's widget into an `Element<'a, Message>`: its erased
    // body can't give a crate's item the types it is called at (D869).
    #[cfg(not(target_arch = "wasm32"))]
    {
        let called = program
            .natives()
            .iter()
            .map(|native| native.path.as_str())
            .collect::<BTreeSet<_>>();
        let native = program
            .items()
            .iter()
            .filter_map(|shell| match &shell.kind {
                item::Kind::Function(definition) if !definition.generics.is_empty() => {
                    shell.key.clone()
                }
                _ => None,
            })
            .chain(
                program
                    .methods()
                    .iter()
                    .filter(|definition| !definition.generics().is_empty())
                    .map(|definition| definition.key().clone()),
            )
            .filter(|key| {
                key.island_path()
                    .is_some_and(|(_, path)| called.contains(path.as_str()))
            })
            .collect::<Vec<_>>();
        for key in native {
            instances.templates.entry(key).or_default();
        }
        candidates.retain(|(key, _)| !instances.templates.contains_key(key));
    }
    for _ in 0..MAX_INSTANCE_ROUNDS {
        if candidates.is_empty() {
            break;
        }
        rawr_resolve::steps::next("reveal › erased bodies round");
        models.extend(engine, program, instances);
        if let Some(readings) = readings.as_deref_mut() {
            readings.begin(program, models);
        }
        let mut promoted = Vec::new();
        let mut wanted = Vec::new();
        for (key, candidate) in &candidates {
            // A crate function's kept template facts decide its read where
            // they can, against this build (D1188.1).
            if let Some(erased) = sourcing.and_then(|sourcing| sourcing.erased(key, program)) {
                if erased.reaches(key, instances) {
                    promoted.push(key.clone());
                }
                continue;
            }
            let body = match *candidate {
                Member::Function(index) => {
                    let shell = &program.items()[index];
                    let item::Kind::Function(definition) = &shell.kind else {
                        continue;
                    };
                    Body::Function(shell, definition)
                }
                Member::Method(id) => Body::Method(program.method(id)),
            };
            wanted.push((key, body));
        }
        let none = Sourced::new();
        let wave = wanted
            .iter()
            .map(|&(key, body)| {
                let reading = kept::Reading {
                    program,
                    source: body.source(),
                    key,
                    body: Some(body),
                    purpose: kept::Purpose::Erased,
                };
                (reading, &none)
            })
            .collect::<Vec<_>>();
        let reads = kept::read_each(
            readings.as_deref_mut(),
            &wave,
            models,
            allocation,
            &|at, allocation, reads| {
                read_erased(engine, (program, models), wanted[at], (allocation, reads))
            },
        );
        for ((key, _), found) in wanted.into_iter().zip(reads) {
            let found = found.map_err(rawr_resolve::ImportedFailure::Surface)?;
            if let Some(sourcing) = sourcing {
                sourcing.read_erased(key, found.reaches);
            }
            if found.reaches {
                promoted.push(key.clone());
            }
        }
        if promoted.is_empty() {
            break;
        }
        for key in &promoted {
            instances.templates.entry(key.clone()).or_default();
        }
        candidates.retain(|(key, _)| !promoted.contains(key));
    }
    Ok(!instances.templates.is_empty())
}

/// Read `body`, `key`'s, with its parameters erased, for whether it
/// touches a crate's types (`reaches_host`). An erased body may fail where
/// a crate's item takes its parameter; it fails again where it is lowered,
/// if it isn't compiled per instantiation.
#[cfg(feature = "rust-import")]
fn read_erased(
    engine: &Engine,
    (program, models): (&Program, &Models),
    (key, body): (&rawr_runtime::item::Key, Body<'_>),
    (allocation, reads): (
        &mut dyn rawr_runtime::host::ImportAllocation,
        &mut Vec<kept::Read>,
    ),
) -> Result<kept::Found, rawr_import_vocabulary::Error> {
    let source = body.source();
    let text = body.text(program);
    let mut uses = Vec::new();
    let mut dependencies = BTreeSet::new();
    let mut allocation_failure = None;
    let context = ImportedContext {
        native: None,
        allocation,
        failure: &mut allocation_failure,
        source,
        uses: &mut uses,
        dependencies: &mut dependencies,
        reads,
    };
    let none = Sourced::new();
    let parsed = match body {
        Body::Function(_, definition) => {
            let mut parser = Parser::for_function(
                engine,
                &text,
                models.for_source(source),
                definition,
                key.clone(),
                0,
                0,
                Some(context),
            );
            parser.collect_calls(&none);
            let _ = parser
                .expect_output(definition.output.as_ref())
                .and_then(|()| parser.parse_function_body(definition));
            Some(parser)
        }
        Body::Method(definition) => Parser::for_method(
            engine,
            &text,
            models.for_source(source),
            definition,
            0,
            0,
            Some(context),
        )
        .ok()
        .map(|mut parser| {
            parser.collect_calls(&none);
            let _ = parser
                .expect_output(Some(definition.output()))
                .and_then(|()| parser.parse_method_body(definition));
            parser
        }),
        Body::Script(_) | Body::Instance(..) | Body::MethodInstance(..) => None,
    };
    Ok(parsed.map_or_else(kept::Found::default, |mut parser| {
        let templates = called_templates(&parser);
        kept::Found {
            reaches: reaches_host(&mut parser),
            templates,
            ..kept::Found::default()
        }
    }))
}

/// Whether a body read with its parameters erased touches a crate's types
/// (`Parser::reaches_host`), or calls a crate function no facade holds,
/// whose piece's declaration the verdict gives each of its instances
/// (`Parser::crate_sources`, D1187.3): where it is read, or at a call of a template
/// whose types only the rest of the body fixes to its own parameters, as
/// the tail `Sidebar::default()` of a fn returning `Sidebar<'a, Message>`
/// takes `Message` from the fn's return type, as rustc's expected type
/// gives it. A `let` annotation, an argument and a field fix one alike.
#[cfg(feature = "rust-import")]
fn reaches_host(parser: &mut Parser<'_>) -> bool {
    parser.reaches_host
        || !parser.crate_sources.is_empty()
        || take_instance_calls(parser)
            .iter()
            .any(|(_, types, _)| types.iter().any(names_param))
}

/// The generic read of each of `templates` not read yet (D629): the crate
/// trait each call on one of its parameters selects through the
/// parameter's bound, by the method's position (`Instances::selections`).
/// A read stops at what it can't lower generically; the calls it reached
/// keep their selection, and the rest are their instances' own. Each read
/// is kept in `readings` by its template and valid by what it read, as a
/// body's reading for its calls is, so a save that leaves a template's
/// source as it was selects nothing again (#2698).
#[cfg(feature = "rust-import")]
fn select_templates(
    engine: &Engine,
    program: &Program,
    models: &Models,
    templates: &BTreeSet<rawr_runtime::item::Key>,
    allocation: &mut dyn rawr_runtime::host::ImportAllocation,
    readings: Option<&mut kept::Readings<'_>>,
    ahead: &mut Vec<ImportedUse>,
) -> Vec<Picked> {
    // Each template not selected yet, found in one walk of the program
    // (D1166.4): a method's key is its own before a function's.
    let mut found = BTreeMap::new();
    for definition in program
        .methods()
        .iter()
        .chain(program.builtin_methods().iter())
    {
        let key = definition.key();
        if templates.contains(key) && !models.instances.selections.contains_key(key) {
            found.entry(key).or_insert(Selected::Method(definition));
        }
    }
    for shell in program.items().iter() {
        if let (item::Kind::Function(definition), Some(key)) = (&shell.kind, &shell.key)
            && templates.contains(key)
            && !models.instances.selections.contains_key(key)
        {
            found
                .entry(key)
                .or_insert(Selected::Function(shell, definition));
        }
    }
    let found = found.into_iter().collect::<Vec<_>>();
    let none = Sourced::new();
    let wave = found
        .iter()
        .map(|&(key, template)| {
            let body = match template {
                Selected::Function(shell, definition) => Body::Function(shell, definition),
                Selected::Method(definition) => Body::Method(definition),
            };
            let reading = kept::Reading {
                program,
                source: body.source(),
                key,
                body: Some(body),
                purpose: kept::Purpose::Selection,
            };
            (reading, &none)
        })
        .collect::<Vec<_>>();
    let reads = kept::read_each(
        readings,
        &wave,
        models,
        allocation,
        &|at, allocation, reads| {
            select_template(engine, (program, models), found[at], allocation, reads)
        },
    );
    let mut selected = Vec::new();
    for ((key, _), read) in found.iter().zip(reads) {
        // A read the allocation stopped selects nothing: the program's own
        // check reports what ran out.
        let Ok(kept::Found {
            selections: Some(selections),
            ahead: mut uses,
            crate_sources,
            ..
        }) = read
        else {
            continue;
        };
        ahead.append(&mut uses);
        selected.push(((*key).clone(), selections, crate_sources));
    }
    selected
}

/// One template's generic read: its key, its selections and its calls of
/// crate functions no facade holds (`select_templates`).
#[cfg(feature = "rust-import")]
type Picked = (
    rawr_runtime::item::Key,
    super::instances::Selections,
    Vec<(rawr_runtime::Position, ImmutableString)>,
);

/// A template `select_templates` reads.
#[cfg(feature = "rust-import")]
#[derive(Clone, Copy)]
enum Selected<'p> {
    Function(&'p item::Shell, &'p item::Function),
    Method(&'p method::Definition),
}

/// The selections of the generic read of `template`, whose key is `key`,
/// the native uses it reached and the crate functions no facade holds it
/// calls; what `allocation` refused, when it
/// stopped the read.
#[cfg(feature = "rust-import")]
fn select_template(
    engine: &Engine,
    (program, models): (&Program, &Models),
    (key, template): (&rawr_runtime::item::Key, Selected<'_>),
    allocation: &mut dyn rawr_runtime::host::ImportAllocation,
    reads: &mut Vec<kept::Read>,
) -> Result<kept::Found, rawr_import_vocabulary::Error> {
    let source = match template {
        Selected::Function(shell, _) => shell.source,
        Selected::Method(definition) => definition.source(),
    };
    let mut uses = Vec::new();
    let mut dependencies = BTreeSet::new();
    let mut allocation_failure = None;
    let context = ImportedContext {
        native: None,
        allocation,
        failure: &mut allocation_failure,
        source,
        uses: &mut uses,
        dependencies: &mut dependencies,
        reads,
    };
    let selections = match template {
        Selected::Function(shell, definition) => {
            let body_source = body_source(
                definition
                    .body
                    .text
                    .as_deref()
                    .unwrap_or_else(|| program.source().text_at(shell.source)),
                &definition.body,
            );
            let mut parser = Parser::for_function(
                engine,
                &body_source,
                models.for_source(shell.source),
                definition,
                key.clone(),
                0,
                0,
                Some(context),
            );
            parser.symbolic_only = true;
            parser.collecting_instances = true;
            parser.selecting = true;
            let _ = parser
                .expect_output(definition.output.as_ref())
                .and_then(|()| parser.parse_function_body(definition));
            (
                parser.all_native_uses(),
                std::mem::take(&mut parser.selections),
                std::mem::take(&mut parser.crate_sources),
            )
        }
        Selected::Method(definition) => {
            let body_source = source_span(
                definition
                    .body_text()
                    .unwrap_or_else(|| program.source().text_at(definition.source())),
                definition.body(),
            );
            match Parser::for_method(
                engine,
                &body_source,
                models.for_source(definition.source()),
                definition,
                0,
                0,
                Some(context),
            ) {
                Ok(mut parser) => {
                    parser.symbolic_only = true;
                    parser.collecting_instances = true;
                    parser.selecting = true;
                    let _ = parser
                        .expect_output(Some(definition.output()))
                        .and_then(|()| parser.parse_method_body(definition));
                    (
                        parser.all_native_uses(),
                        std::mem::take(&mut parser.selections),
                        std::mem::take(&mut parser.crate_sources),
                    )
                }
                Err(_) => (Vec::new(), Vec::new(), Vec::new()),
            }
        }
    };
    let (ahead, selections, crate_sources) = selections;
    allocation_failure.map_or(
        Ok(kept::Found {
            selections: Some(selections.into_boxed_slice()),
            ahead,
            crate_sources,
            ..kept::Found::default()
        }),
        Err,
    )
}

/// The crate-trait bounds `generics` declare, at the types `substituted`
/// gives them: an instance's param-env (`Instances::bounds`).
#[cfg(feature = "rust-import")]
pub(super) fn instance_bounds(
    generics: &[item::Generic],
    substituted: &[(ImmutableString, resolved::Type)],
) -> Box<[(resolved::Type, resolved::Type)]> {
    generics
        .iter()
        .filter_map(|generic| {
            let (_, bounded) = substituted
                .iter()
                .find(|(name, _)| *name == generic.name.text)?;
            Some(
                generic
                    .crate_bounds
                    .iter()
                    .map(move |bound| (bounded.clone(), substitute_parameters(bound, substituted))),
            )
        })
        .flatten()
        .collect()
}

/// The trait bounds `generics` declare by a trait and its arguments, at
/// the types `substituted` gives them (`Instances::trait_bounds`).
#[cfg(feature = "rust-import")]
pub(super) fn instance_trait_bounds(
    generics: &[item::Generic],
    substituted: &[(ImmutableString, resolved::Type)],
) -> Box<[super::instances::InstanceTraitBound]> {
    generics
        .iter()
        .filter_map(|generic| {
            let (_, bounded) = substituted
                .iter()
                .find(|(name, _)| *name == generic.name.text)?;
            Some(
                generic
                    .trait_arguments
                    .iter()
                    .map(move |(trait_name, arguments)| {
                        (
                            bounded.clone(),
                            trait_name.clone(),
                            arguments
                                .iter()
                                .map(|argument| substitute_parameters(argument, substituted))
                                .collect(),
                        )
                    }),
            )
        })
        .flatten()
        .collect()
}

/// The types of `template`'s generic parameters after those `named` gives,
/// the lifted `impl Trait`s a native call's record leaves out (D869): each
/// the owned stand-in the trampoline gives the call, the `T` of an `impl
/// Into<T>`, or for an `impl` of the program's own trait one instance for
/// each of the trait's impls, by what that impl gives ([`given_types`]).
/// Each comes with what the trampoline adds to the instance's key for it:
/// the impls' names. `None` when one has no such stand-in.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn stood_types(
    program: &Program,
    template: &rawr_runtime::item::Key,
    named: &[Ty],
    models: &Models,
) -> Option<Vec<(Vec<Ty>, String)>> {
    let generics = match program
        .methods()
        .iter()
        .chain(program.builtin_methods().iter())
        .find(|definition| definition.key() == template)
    {
        Some(definition) => definition.generics(),
        None => match &program
            .items()
            .iter()
            .find(|shell| shell.key.as_ref() == Some(template))?
            .kind
        {
            item::Kind::Function(definition) => &definition.generics,
            _ => return None,
        },
    };
    // The named parameters at the types native code calls them at.
    let substituted = generics
        .iter()
        .zip(named)
        .map(|(generic, ty)| {
            Some((
                generic.name.text.clone(),
                named_type(ty, models, Span::NONE)?,
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    let mut alternatives = vec![(Vec::new(), String::new())];
    for generic in generics.get(named.len()..)? {
        let into = generic
            .trait_arguments
            .iter()
            .find(|(name, _)| name.as_str() == "Into");
        let choices = match into {
            Some((_, arguments)) => match &arguments[..] {
                [target] => vec![(Ty::from_resolved(target), String::new())],
                _ => return None,
            },
            None => given_types(program, generic, &substituted)?,
        };
        alternatives = alternatives
            .into_iter()
            .flat_map(|(types, key)| {
                choices.iter().map(move |(ty, given)| {
                    let mut types = types.clone();
                    types.push(ty.clone());
                    (types, format!("{key}{given}"))
                })
            })
            .collect();
    }
    Some(alternatives)
}

/// What each impl of the program's own trait that bounds the lifted
/// `impl Trait` `generic` gives a call native code makes, its trait's type
/// arguments at `substituted`: the impl's own type, or for an impl for
/// every type of a bound `IntoIterator<Item = T>`, the `Vec<T>` its
/// trampoline drains the value into. Each comes with `+` and the impl's
/// type's name as written, `+Content`, or `+_` for an impl for every type
/// of a bound, as the impl's `__rawr_given` names it to the trampoline
/// (D869). `None` when the trait has no impl rawr can name.
#[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
fn given_types(
    program: &Program,
    generic: &item::Generic,
    substituted: &[(ImmutableString, resolved::Type)],
) -> Option<Vec<(Ty, String)>> {
    let (trait_name, arguments) = generic.trait_arguments.first()?;
    let arguments = arguments
        .iter()
        .map(|argument| resolved::substitute_parameters(argument, substituted))
        .collect::<Vec<_>>();
    let mut given = Vec::new();
    for shell in program.items() {
        let item::Kind::Impl(implementation) = &shell.kind else {
            continue;
        };
        let Some(item::TraitImpl::User {
            name,
            arguments: written,
        }) = &implementation.trait_
        else {
            continue;
        };
        if name.text != *trait_name {
            continue;
        }
        // Each impl parameter the trait's arguments are written as.
        let bound = written
            .iter()
            .zip(&arguments)
            .filter_map(|(written, argument)| match written {
                resolved::Type::Path(path)
                    if matches!(path.target, resolved::Target::Parameter) =>
                {
                    Some((path.name.clone(), argument.clone()))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        // An impl for a type no path names gives native code nothing.
        let resolved::Type::Path(owner) = &implementation.owner else {
            continue;
        };
        let (ty, name) = match implementation.owner.iterated_element() {
            // An impl for every type of a bound `IntoIterator<Item = T>`,
            // its type read as that bound, gives the `Vec<T>` its items are
            // drained into.
            Some(item) => {
                let ty = resolved::Type::Path(resolved::Path {
                    name: "Vec".into(),
                    target: resolved::Target::Builtin,
                    arguments: Box::new([resolved::Argument::Type(
                        resolved::substitute_parameters(item, &bound),
                    )]),
                    span: Span::NONE,
                });
                (ty, "_")
            }
            None => (
                resolved::substitute_parameters(&implementation.owner, &bound),
                owner.name.rsplit("::").next().unwrap_or_default(),
            ),
        };
        given.push((Ty::from_resolved(&ty), format!("+{name}")));
    }
    (!given.is_empty()).then_some(given)
}

/// The instances one round adds, in the order it found them, and the
/// names each template's are added at, so a use asks whether its instance
/// is added already without walking each one added before it.
#[cfg(feature = "rust-import")]
#[derive(Default)]
struct Adding {
    list: Vec<(rawr_runtime::item::Key, Vec<ImmutableString>, Vec<Ty>)>,
    named: BTreeMap<rawr_runtime::item::Key, BTreeSet<Vec<ImmutableString>>>,
}

#[cfg(feature = "rust-import")]
impl Adding {
    /// Whether the instance of `template` at `names` is added already.
    fn holds(&self, template: &rawr_runtime::item::Key, names: &[ImmutableString]) -> bool {
        self.named
            .get(template)
            .is_some_and(|added| added.contains(names))
    }

    /// Add the instance of `template` at `names`, whose types are `types`.
    fn push(
        &mut self,
        template: rawr_runtime::item::Key,
        names: Vec<ImmutableString>,
        types: Vec<Ty>,
    ) {
        self.named
            .entry(template.clone())
            .or_default()
            .insert(names.clone());
        self.list.push((template, names, types));
    }
}

/// What decides where each crate generic use a reveal's reading makes at
/// type arguments runs (D1186.1): the verdict the check and the runner
/// share, against the build each compiles for.
#[cfg(feature = "rust-import")]
pub trait Sourcing {
    /// Where the program declares the crate item `using` lowers to when
    /// the verdict runs it from source: `impls` are the program's impls of
    /// crate traits, and `program` the program the use's source is in.
    /// `None` when it stays native.
    fn source(&self, using: &ImportedUse, impls: &[NativeImpl], program: &str) -> Option<Declared>;

    /// The crate types `using` gives where the verdict holds it at a
    /// trait's stand-in, by their paths: each runs from source (D1152.5).
    /// `impls` and `program` are [`Self::source`]'s.
    fn stand_ins(
        &self,
        using: &ImportedUse,
        impls: &[NativeImpl],
        program: &str,
    ) -> Vec<ImmutableString> {
        let _ = (using, impls, program);
        Vec::new()
    }

    /// Where the program would declare the crate function at `path`, one
    /// no facade holds (`Import::CrateSource`), which runs from source.
    fn declared(&self, path: &str) -> Option<Declared> {
        let _ = path;
        None
    }

    /// Whether a call of the crate function at `path` runs the same item
    /// from source whichever types its caller is read at: a function or an
    /// inherent member no facade holds, never a trait's member, which the
    /// caller's types select.
    fn fixed(&self, path: &str) -> bool {
        let _ = path;
        false
    }

    /// The crate type the crate function at `path`, one no facade holds,
    /// writes as its result at its own type parameters, by its path, where
    /// it has a source form and the build holds it natively at other
    /// instances: it joins before the function's piece, so the piece's
    /// signature and body name the same type (D1187.5, D1188.2). No round
    /// knows the call's instance before the piece's declaration types the
    /// call, so the type joins whatever the instance. Empty when the
    /// result is no such type.
    fn result_types(&self, path: &str) -> Vec<ImmutableString> {
        let _ = path;
        Vec::new()
    }

    /// The crate type `using`, a use the round runs from source, writes as
    /// its result where that is `hidden`, the hidden type of the opaque
    /// output of the body that makes it, by its path, and no stand-in of
    /// the build holds a native value of `hidden`: the output crosses as
    /// its bound's stand-in (D1200.1), which takes it only as a program
    /// value, so the type joins before the use's piece, which then builds
    /// the program's type (D1187.5, D1200.2). The body's output is read
    /// before its reveal, so this round knows it before the next reads
    /// the stand-in's row. Empty otherwise.
    fn revealed_types(
        &self,
        using: &ImportedUse,
        hidden: &rawr_import_vocabulary::classify::representability::convert::Type,
    ) -> Vec<ImmutableString> {
        let _ = (using, hidden);
        Vec::new()
    }

    /// Each crate type whose literal the body of `need`'s item writes, a
    /// function or member the round runs from source, where the build
    /// holds the type nowhere: no member of it at any instance, and no
    /// row. No native value of it exists, so the type runs from source
    /// from birth, as a first-used type does, and joins before the item's
    /// piece, which then builds the program's type (D1152.5, D1156.1), as
    /// iced_widget's `Menu::new` writes `Menu { .. }`. Empty otherwise.
    fn built_types(&self, need: &Need) -> Vec<ImmutableString> {
        let _ = need;
        Vec::new()
    }

    /// Whether a reveal may append the pieces the compile needs
    /// ([`Self::piece`]).
    fn appends(&self) -> bool {
        false
    }

    /// Each crate type the runner's earlier successful compiles joined as
    /// a piece whose piece this compile couldn't join before its reveal,
    /// by its path: each round needs it as a [`Need::Type`], so a save
    /// that stops naming it still declares it, as a live value of it
    /// needs (D1165.1).
    fn carried(&self) -> &[ImmutableString] {
        &[]
    }

    /// The program admitted the piece [`Self::piece`] last gave: the
    /// runner carries it once the compile succeeds, and its later
    /// compiles join it before their reveals (D1165.1, D1165.4).
    fn admitted(&self) {}

    /// The piece of its crate module's program module that declares what
    /// `need` runs from source, for `program`, which declares nothing of
    /// it yet (D1187.3): the source after `program`'s. `None` when it has
    /// no such piece.
    fn piece(&self, need: &Need, program: &Program) -> Option<rawr_resolve::append::Piece> {
        let _ = (need, program);
        None
    }

    /// Whether the piece [`Self::piece`] last gave comes before another of
    /// the same need, which the program asks for once it admits this one:
    /// a module the crate module declares inline, which the need's piece
    /// names, as iced_widget's `scrollable::internals` before the piece
    /// that declares `Scrollable`.
    fn more(&self) -> bool {
        false
    }

    /// What the crate code `roots`, the needs a round found, call reaches
    /// by their crate's typed call edges (D1188.2): each callee a round
    /// would need once it read its caller's instance, by that need, which
    /// `runs` decides as the round does (the verdict, and that nothing
    /// declares it yet), and in turn each callee its edges reach. A
    /// callee the edges can't decide is left to the rounds, so the batch
    /// is a subset of what they would append. Empty where no template row
    /// says.
    fn batch(&self, roots: &[Need], runs: &mut dyn FnMut(&Need) -> bool) -> Vec<Need> {
        let _ = (roots, runs);
        Vec::new()
    }

    /// What the erased read of the function `key`, which a piece appended,
    /// finds, from its crate's kept template facts against this build
    /// (D1188.1), in `program`. `None` when no fact decides it: the parser
    /// reads it.
    fn erased(&self, key: &rawr_runtime::item::Key, program: &Program) -> Option<Erased> {
        let _ = (key, program);
        None
    }

    /// What the parser's erased read of the function `key`, which a piece
    /// appended, found: whether it reaches.
    fn read_erased(&self, key: &rawr_runtime::item::Key, reaches: bool) {
        let _ = (key, reaches);
    }
}

/// What an appended crate function's erased read finds, from its crate's
/// key-pure template facts evaluated against the build (D1188.1,
/// `Sourcing::erased`).
#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Erased {
    /// Whether a call the build decides reaches: a native item at the
    /// body's parameters, or a crate function no facade holds.
    pub reaches: bool,
    /// Each function of its own program module it calls at its
    /// parameters, by name: such a call reaches once its callee is
    /// compiled per instance, as an instance call does.
    pub siblings: Vec<ImmutableString>,
}

#[cfg(feature = "rust-import")]
impl Erased {
    /// Whether the body of `key` reaches, its module's functions that are
    /// compiled per instance being `instances`'.
    fn reaches(&self, key: &rawr_runtime::item::Key, instances: &Instances) -> bool {
        self.reaches
            || self
                .siblings
                .iter()
                .any(|name| instances.templates.contains_key(&key.renamed(name.clone())))
    }
}

/// What a reveal's round runs from source that no piece of the program
/// declares yet (`Sourcing::piece`).
#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    /// A crate type a use gives where the build holds the use at a
    /// trait's stand-in, by its path: it runs from source with its impls
    /// and its values cross as the stand-in (D1152.5, D1186 (d)). A type
    /// joins before the functions of its round, so a piece that builds it
    /// names the program's declaration.
    Type(ImmutableString),
    /// A use at type arguments the verdict runs from source.
    Use(Box<ImportedUse>),
    /// A crate function no facade holds, by its path.
    Path(ImmutableString),
}

/// Where the program declares a crate item a use runs from source
/// (`Sourcing::source`).
#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Declared {
    /// A function of the program module of its crate module.
    Function {
        module: ImmutableString,
        name: ImmutableString,
    },
    /// A method of a crate type's inherent impl, which a program module of
    /// its crate module gives the type as its inherent trait's
    /// (`crate_source::inherent`): the type by its path from its crate's
    /// root (`host::path::public`), and the method's name.
    Method {
        owner: ImmutableString,
        name: ImmutableString,
    },
}

#[cfg(feature = "rust-import")]
impl Declared {
    /// Each function a program module of a crate module declares, and
    /// each method of a crate type's inherent impl one gives it, or a
    /// piece declares as a function over its owner, by where it is
    /// declared.
    fn all(program: &Program) -> BTreeMap<Self, rawr_runtime::item::Key> {
        let functions = program.items().iter().filter_map(|shell| {
            if !matches!(&shell.kind, item::Kind::Function(_)) || !crate_source_key(shell) {
                return None;
            }
            let key = shell.key.clone()?;
            let module = key.modules().first()?.clone();
            // A member of a crate type's inherent impl a piece declares
            // over its owner (`naming::member`, D1187.3) is the method's.
            let declared = match rawr_runtime::naming::member_of(key.name()) {
                Some((owner, name)) => {
                    let mut path = rawr_runtime::naming::path_of(&module)?;
                    path.push(owner);
                    Self::Method {
                        owner: rawr_runtime::host::path::public(&path.join("::"))
                            .as_ref()
                            .into(),
                        name: name.into(),
                    }
                }
                None => Self::Function {
                    module,
                    name: key.name().into(),
                },
            };
            Some((declared, key))
        });
        let methods = program
            .methods()
            .iter()
            .chain(program.builtin_methods())
            .filter(|definition| {
                definition
                    .trait_name()
                    .is_some_and(|name| rawr_runtime::naming::is_inherent(name))
            })
            .map(|definition| {
                let method = Self::Method {
                    owner: rawr_runtime::host::path::public(definition.owner_name())
                        .as_ref()
                        .into(),
                    name: definition.name().into(),
                };
                (method, definition.key().clone())
            });
        // A method of an inherent impl of a crate type a piece declares
        // (`Program::append_piece`, D1186 (d)) is the method of its owner's
        // crate path.
        let pieced = program
            .methods()
            .iter()
            .filter(|definition| definition.trait_name().is_none())
            .filter_map(|definition| {
                let rawr_runtime::type_def::Identity::Script(owner) = definition.owner_identity()
                else {
                    return None;
                };
                let [module] = owner.modules() else {
                    return None;
                };
                let mut path = rawr_runtime::naming::path_of(module)?;
                path.push(owner.name());
                let method = Self::Method {
                    owner: rawr_runtime::host::path::public(&path.join("::"))
                        .as_ref()
                        .into(),
                    name: definition.name().into(),
                };
                Some((method, definition.key().clone()))
            });
        functions.chain(methods).chain(pieced).collect()
    }
}

/// Where a crate use that starts at `start` and ends at `end` is kept
/// among a body's calls the verdict runs from source (`Instances::sourced`):
/// a function's call by where it starts, and a method's by where it ends,
/// since a method call starts at its receiver, which may be another call.
#[cfg(feature = "rust-import")]
pub(super) fn sourced_at(
    selector: &rawr_identity::Selector,
    start: rawr_runtime::Position,
    end: rawr_runtime::Position,
) -> rawr_runtime::Position {
    match selector {
        rawr_identity::Selector::Method { .. } => end,
        _ => start,
    }
}

/// The calls the verdict runs from source of one body
/// (`Instances::sourced`): by where each starts, the declaration it
/// lowers to.
#[cfg(feature = "rust-import")]
type Sourced = super::instances::BodySourced;

/// Whether `program` runs crate code from source: it declares a function
/// in a program module of a crate module, or a method of a crate type's
/// inherent impl one gives it.
#[cfg(feature = "rust-import")]
fn from_source(program: &Program) -> bool {
    !Declared::all(program).is_empty()
}

/// Whether `shell`'s key is one of a program module of a crate module.
#[cfg(feature = "rust-import")]
fn crate_source_key(shell: &item::Shell) -> bool {
    shell.key.as_ref().is_some_and(
        |key| matches!(key.modules(), [module] if rawr_runtime::naming::is_name(module)),
    )
}

/// The uses of `uses` at type arguments, or of an item generic over the
/// closure it takes alone, as iced's `container::layout`: those the
/// verdict decides (D1186.1).
#[cfg(feature = "rust-import")]
fn generic_uses(uses: Vec<ImportedUse>) -> Vec<ImportedUse> {
    uses.into_iter()
        .filter(|using| !using.types.is_empty() || using.callable)
        .collect()
}

/// One instance round's verdicts (D1186.2): what asks them, and what
/// asking reads of the program, each made once, the first time a use
/// needs it.
#[cfg(feature = "rust-import")]
struct Deciding<'s> {
    sourcing: &'s dyn Sourcing,
    programs: Option<Programs>,
    /// The program's impls that cross with a use, or `None` inside where
    /// one can't be read yet, as an impl whose function gives an opaque
    /// output the round hasn't revealed: a use that names a program type
    /// then stays native this round, as the check decided it, where no
    /// crossing impl would tell the verdict the build holds it (#2698).
    impls: Option<Option<Vec<NativeImpl>>>,
    /// Each function a program module of a crate module declares, and
    /// each method of a crate type's inherent impl one gives it, by where
    /// it is declared.
    declared: Option<BTreeMap<Declared, rawr_runtime::item::Key>>,
    /// What the round runs from source that nothing declares yet.
    needs: BTreeSet<Need>,
    /// What the needs' crate code calls by its typed edges, by depth
    /// (`Sourcing::batch`, D1188.2): the round appends it after them.
    batched: Vec<Need>,
    /// Each body whose reading added to `needs` (`Instances::unsettled`).
    needing: BTreeSet<rawr_runtime::item::Key>,
    /// Where the program would declare each need that is a function or a
    /// use's.
    places: BTreeMap<Need, Declared>,
    /// Each body the round read, with what its uses need that nothing
    /// declared as it was read.
    waits: Vec<(rawr_runtime::item::Key, BTreeSet<Need>)>,
}

#[cfg(feature = "rust-import")]
impl<'s> Deciding<'s> {
    fn new(sourcing: &'s dyn Sourcing) -> Self {
        Self {
            sourcing,
            programs: None,
            impls: None,
            declared: None,
            needs: BTreeSet::new(),
            batched: Vec::new(),
            needing: BTreeSet::new(),
            places: BTreeMap::new(),
            waits: Vec::new(),
        }
    }

    /// Add to `sourced` each of `natives`, a body's crate uses at type
    /// arguments, that the verdict runs from source and that `program`
    /// declares the item of. Whether it added one.
    fn decide(
        &mut self,
        (program, models): (&Program, &Models),
        (natives, crate_sources, revealing): (
            &[ImportedUse],
            &[(rawr_runtime::Position, ImmutableString)],
            Option<&rawr_import_vocabulary::classify::representability::convert::Type>,
        ),
        sourced: &mut Sourced,
    ) -> bool {
        let mut added = false;
        // A crate function no facade holds runs from source at every
        // instance: its call lowers to its piece's declaration, or the
        // round appends its piece (D1186.2, D1187.3).
        for (at, path) in crate_sources {
            let Some(place) = self.sourcing.declared(path) else {
                continue;
            };
            let declared = self.declared.get_or_insert_with(|| Declared::all(program));
            match declared.get(&place) {
                // Each call at a place keeps its own declaration there, as
                // two calls of one crate macro's expansion do.
                Some(key) => {
                    let kept = sourced.entry(*at).or_default();
                    if !kept.contains(key) {
                        kept.push(key.clone());
                        added = true;
                    }
                }
                None => {
                    // The type its result first uses, and each its body
                    // builds that the build holds nowhere, joins before it
                    // (`Sourcing::result_types`, `Sourcing::built_types`).
                    let need = Need::Path(path.clone());
                    self.needs
                        .extend(self.sourcing.result_types(path).into_iter().map(Need::Type));
                    self.needs
                        .extend(self.sourcing.built_types(&need).into_iter().map(Need::Type));
                    self.places.insert(need.clone(), place);
                    self.needs.insert(need);
                }
            }
        }
        for using in natives {
            let at = sourced_at(&using.selector, using.span.start(), using.span.end());
            let programs = self.programs.get_or_insert_with(|| Programs::of(program));
            // An impl the reveal can't make yet crosses with no use.
            let impls = self
                .impls
                .get_or_insert_with(|| native_impls(program, models, programs).ok());
            let Some(impls) = crossing_known(impls.as_deref(), using) else {
                continue;
            };
            let Some(place) = self
                .sourcing
                .source(using, impls, programs.source(using.source))
            else {
                // A type the use gives at a stand-in joins the program
                // with its impls (D1186 (d)).
                let stand_ins =
                    self.sourcing
                        .stand_ins(using, impls, programs.source(using.source));
                self.needs.extend(stand_ins.into_iter().map(Need::Type));
                continue;
            };
            let declared = self.declared.get_or_insert_with(|| Declared::all(program));
            // A use whose item nothing declares yet stays native this
            // round, and the round appends its piece (D1187.3).
            match declared.get(&place) {
                Some(key) => {
                    let kept = sourced.entry(at).or_default();
                    if !kept.contains(key) {
                        kept.push(key.clone());
                        added = true;
                    }
                }
                None => {
                    // The crate type its result is, where that is the
                    // body's hidden output, which crosses at a stand-in
                    // holding no native row of it, joins before it
                    // (`Sourcing::revealed_types`).
                    if let Some(hidden) = revealing {
                        self.needs.extend(
                            self.sourcing
                                .revealed_types(using, hidden)
                                .into_iter()
                                .map(Need::Type),
                        );
                    }
                    let need = Need::Use(Box::new(using.clone()));
                    self.needs
                        .extend(self.sourcing.built_types(&need).into_iter().map(Need::Type));
                    self.places.insert(need.clone(), place);
                    self.needs.insert(need);
                }
            }
        }
        added
    }

    /// For each instance no round read yet, its template's calls of crate
    /// functions that run from source at any types
    /// (`Instances::crate_calls`) whose declarations have joined: it is
    /// read with them from its first reading, rather than once to find
    /// them and again with them.
    fn known(&mut self, program: &Program, instances: &Instances) -> super::instances::Sourced {
        let mut seeds = super::instances::Sourced::new();
        for (template, calls) in &instances.crate_calls {
            let Some(listed) = instances.templates.get(template) else {
                continue;
            };
            let mut unread = listed
                .iter()
                .map(|(_, key)| key)
                .filter(|key| !instances.sourced.contains_key(*key))
                .peekable();
            if unread.peek().is_none() {
                continue;
            }
            let declared = self.declared.get_or_insert_with(|| Declared::all(program));
            let mut sourced = Sourced::new();
            for (at, path) in calls {
                if let Some(key) = self
                    .sourcing
                    .declared(path)
                    .and_then(|place| declared.get(&place))
                {
                    let kept = sourced.entry(*at).or_default();
                    if !kept.contains(key) {
                        kept.push(key.clone());
                    }
                }
            }
            if !sourced.is_empty() {
                seeds.extend(unread.map(|key| (key.clone(), sourced.clone())));
            }
        }
        seeds
    }

    /// Need each crate function an instance listed or `added` this round
    /// calls whatever its types are (`Instances::crate_calls`) and nothing
    /// declares yet: the next round's reading of the instance would need
    /// it, so its piece joins a round sooner (D1188.2).
    fn ahead(
        &mut self,
        program: &Program,
        instances: &Instances,
        added: &BTreeSet<&rawr_runtime::item::Key>,
    ) {
        for (template, calls) in &instances.crate_calls {
            let instanced = added.contains(template)
                || instances
                    .templates
                    .get(template)
                    .is_some_and(|listed| !listed.is_empty());
            if !instanced {
                continue;
            }
            let declared = self.declared.get_or_insert_with(|| Declared::all(program));
            for (_, path) in calls {
                let need = Need::Path(path.clone());
                if self.needs.contains(&need)
                    || self
                        .sourcing
                        .declared(path)
                        .is_none_or(|place| declared.contains_key(&place))
                {
                    continue;
                }
                self.needs
                    .extend(self.sourcing.result_types(path).into_iter().map(Need::Type));
                self.needs
                    .extend(self.sourcing.built_types(&need).into_iter().map(Need::Type));
                self.needs.insert(need);
            }
        }
    }

    /// Say in `readings` which bodies wait for the next round, now that
    /// the round's pieces joined `program` for each need of `answered`: a
    /// body whose need a piece declares is read afresh, for the piece may
    /// declare what its reading looked up, as a trait's provided function
    /// its qualified call names (`Readings::waits`). One whose needs no
    /// piece declares, as a use of a type the build holds that has no
    /// source form, reads what it read.
    fn wait(
        &self,
        program: &Program,
        answered: &BTreeSet<Need>,
        readings: &mut kept::Readings<'_>,
    ) {
        let declared = (!answered.is_empty()).then(|| Declared::all(program));
        for (key, needs) in &self.waits {
            let waits = declared.as_ref().is_some_and(|declared| {
                needs.iter().any(|need| match self.places.get(need) {
                    Some(place) => answered.contains(need) || declared.contains_key(place),
                    None => true,
                })
            });
            readings.waits(key, waits);
        }
    }

    /// Finds what the round's needs' crate code calls by its typed call
    /// edges (`Sourcing::batch`, D1188.2), each decided as `decide`
    /// decides a use: the verdict for a use at type arguments, and a
    /// declaration for a crate function no facade holds. The needs stay
    /// the authority: a callee the edges miss is the next round's.
    fn batch(&mut self, (program, models): (&Program, &Models)) {
        if self.needs.is_empty() {
            return;
        }
        let roots = self.needs.iter().cloned().collect::<Vec<_>>();
        let Self {
            sourcing,
            programs,
            impls,
            declared,
            needs,
            batched,
            ..
        } = self;
        let declared = declared.get_or_insert_with(|| Declared::all(program));
        let mut runs = |need: &Need| {
            let place = match need {
                Need::Path(path) => sourcing.declared(path),
                Need::Use(using) => {
                    let programs = programs.get_or_insert_with(|| Programs::of(program));
                    let impls =
                        impls.get_or_insert_with(|| native_impls(program, models, programs).ok());
                    crossing_known(impls.as_deref(), using).and_then(|impls| {
                        sourcing.source(using, impls, programs.source(using.source))
                    })
                }
                Need::Type(_) => None,
            };
            place.is_some_and(|place| !declared.contains_key(&place))
        };
        let batch = sourcing.batch(&roots, &mut runs);
        *batched = batch
            .into_iter()
            .filter(|need| !needs.contains(need))
            .collect();
        // A batched function's result type, and each type its body builds
        // that the build holds nowhere, joins before it, as a round's do:
        // the round appends its needs' pieces first, types first.
        for need in &*batched {
            if let Need::Path(path) = need {
                needs.extend(sourcing.result_types(path).into_iter().map(Need::Type));
            }
            needs.extend(sourcing.built_types(need).into_iter().map(Need::Type));
        }
    }
}

/// What reading each of `bodies` finds, by its key, each of its crate uses
/// at type arguments decided by `deciding` (D1186.2): a body is read with
/// the calls an earlier round ran from source, and read again with each
/// this round adds lowered to its declaration, which `sourced`, the
/// instance tables', keeps for its lowering. `readings` keeps each
/// reading by the calls it is read with, so each round's and each
/// compile's reads of the body reuse it.
///
/// The bodies are read beside one another (`wave`): no reading takes
/// anything from another of the round. A wave reads each body with the
/// calls known so far, the uses it found are decided in the bodies'
/// order, and the next reads again those that gained calls.
#[cfg(feature = "rust-import")]
fn read_deciding(
    engine: &Engine,
    (mut readings, mut deciding): (Option<&mut kept::Readings<'_>>, Option<&mut Deciding<'_>>),
    (program, models): (&Program, &Models),
    bodies: &[(&rawr_runtime::item::Key, Body<'_>)],
    (seeds, sourced): (&super::instances::Sourced, &mut super::instances::Sourced),
    allocation: &mut dyn rawr_runtime::host::ImportAllocation,
) -> Result<Vec<kept::Found>, rawr_resolve::ImportedFailure> {
    /// One body's reads so far.
    struct Read {
        calls: Sourced,
        /// Whether deciding added to `calls`.
        added: bool,
        found: kept::Found,
        /// What its uses need that nothing declares yet.
        needs: BTreeSet<Need>,
    }
    // Where `RAWR_KEPT_CHECK=1` asks, each instance finds its calls for
    // itself, those its template's generic read found among them.
    let checking = rawr_resolve::miss::checks_kept();
    let mut reads = bodies
        .iter()
        .map(|(key, _)| Read {
            calls: sourced
                .get(*key)
                .or_else(|| seeds.get(*key).filter(|_| !checking))
                .cloned()
                .unwrap_or_default(),
            added: !checking && seeds.contains_key(*key),
            found: kept::Found::default(),
            needs: BTreeSet::new(),
        })
        .collect::<Vec<_>>();
    let mut pending = (0..bodies.len()).collect::<Vec<_>>();
    while !pending.is_empty() {
        let wave = pending
            .iter()
            .map(|&at| {
                let (key, body) = bodies[at];
                let reading = kept::Reading {
                    program,
                    source: body.source(),
                    key,
                    body: Some(body),
                    purpose: kept::Purpose::Calls,
                };
                (reading, &reads[at].calls)
            })
            .collect::<Vec<_>>();
        let found = kept::read_each(
            readings.as_deref_mut(),
            &wave,
            models,
            allocation,
            &|at, allocation, outside| {
                let (reading, calls) = &wave[at];
                read_calls(
                    engine,
                    (program, models),
                    (reading.key, bodies[pending[at]].1),
                    calls,
                    (allocation, outside),
                )
            },
        );
        let mut again = Vec::new();
        for (at, found) in pending.into_iter().zip(found) {
            let read = &mut reads[at];
            read.found = found.map_err(rawr_resolve::ImportedFailure::Surface)?;
            let Some(deciding) = deciding.as_deref_mut() else {
                continue;
            };
            // A reading with more calls lowered to their declarations may
            // meet more uses, as a call past one the reading failed at:
            // each is decided in turn (D1187.3).
            let needs = std::mem::replace(&mut deciding.needs, std::mem::take(&mut read.needs));
            let added = deciding.decide(
                (program, models),
                (
                    &read.found.natives,
                    &read.found.crate_sources,
                    read.found.revealing.as_ref(),
                ),
                &mut read.calls,
            );
            read.needs = std::mem::replace(&mut deciding.needs, needs);
            if added {
                read.added = true;
                again.push(at);
            }
        }
        pending = again;
    }
    let mut founds = Vec::with_capacity(reads.len());
    for ((key, _), read) in bodies.iter().zip(reads) {
        let key = *key;
        if checking && let Some(seeds) = seeds.get(key) {
            for (at, declared) in seeds {
                assert!(
                    read.calls
                        .get(at)
                        .is_some_and(|calls| declared.iter().all(|call| calls.contains(call))),
                    "the instance {key:?} makes the call at {at:?} its template's generic read \
                     found: a rawr bug"
                );
            }
        }
        if let Some(deciding) = deciding.as_deref_mut() {
            let needed = deciding.needs.len();
            deciding.needs.extend(read.needs.iter().cloned());
            if deciding.needs.len() > needed {
                deciding.needing.insert(key.clone());
            }
            deciding.waits.push((key.clone(), read.needs));
            if read.added {
                sourced.insert(key.clone(), read.calls);
            }
        }
        founds.push(read.found);
    }
    Ok(founds)
}

/// Read `body`, `key`'s, for the templates it calls and the crate uses it
/// makes, with its calls in `sourced` lowered to their declarations: a
/// body that fails here fails again where it is lowered.
#[cfg(feature = "rust-import")]
fn read_calls(
    engine: &Engine,
    (program, models): (&Program, &Models),
    (key, body): (&rawr_runtime::item::Key, Body<'_>),
    sourced: &Sourced,
    (allocation, reads): (
        &mut dyn rawr_runtime::host::ImportAllocation,
        &mut Vec<kept::Read>,
    ),
) -> Result<kept::Found, rawr_import_vocabulary::Error> {
    let source = body.source();
    let text = body.text(program);
    let mut uses = Vec::new();
    let mut dependencies = BTreeSet::new();
    let mut allocation_failure = None;
    let context = ImportedContext {
        native: None,
        allocation,
        failure: &mut allocation_failure,
        source,
        uses: &mut uses,
        dependencies: &mut dependencies,
        reads,
    };
    // Its output fixes what its calls leave open, as a `-> impl
    // Widget<Message>` fixes a theme by the trait's defaults.
    let parsed = match body {
        Body::Function(_, definition) => {
            let mut parser = Parser::for_function(
                engine,
                &text,
                models.for_source(source),
                definition,
                key.clone(),
                0,
                0,
                Some(context),
            );
            parser.collect_calls(sourced);
            let read = parser
                .expect_output(definition.output.as_ref())
                .and_then(|()| parser.parse_function_body(definition));
            Some((parser, read.is_ok()))
        }
        Body::Method(definition) => Parser::for_method(
            engine,
            &text,
            models.for_source(source),
            definition,
            0,
            0,
            Some(context),
        )
        .ok()
        .map(|mut parser| {
            parser.collect_calls(sourced);
            let read = parser
                .expect_output(Some(definition.output()))
                .and_then(|()| parser.parse_method_body(definition));
            (parser, read.is_ok())
        }),
        Body::Script(_) | Body::Instance(..) | Body::MethodInstance(..) => None,
    };
    let mut found = kept::Found::default();
    if let Some((mut parser, read)) = parsed {
        if read {
            fall_back_open_literals(&mut parser);
            found.revealing = revealing(&parser);
        }
        found.crate_sources = std::mem::take(&mut parser.crate_sources);
        found.templates = called_templates(&parser);
        found.calls = take_instance_calls(&mut parser);
        found.impl_uses = take_impl_uses(&mut parser);
        found.seeds = std::mem::take(&mut parser.demand_seeds);
    }
    found.natives = generic_uses(uses);
    allocation_failure.map_or(Ok(found), Err)
}

#[cfg(feature = "rust-import")]
impl Parser<'_> {
    /// Read a body for its calls alone, those in `sourced` lowered to
    /// their declarations.
    fn collect_calls(&mut self, sourced: &Sourced) {
        self.symbolic_only = true;
        self.collecting_instances = true;
        self.sourced.clone_from(sourced);
    }
}

/// The hidden type the body `parser` read binds its opaque output to,
/// where the output isn't revealed yet, as a crate signature names it
/// (`kept::Found::revealing`).
#[cfg(feature = "rust-import")]
fn revealing(
    parser: &Parser<'_>,
) -> Option<rawr_import_vocabulary::classify::representability::convert::Type> {
    let hidden = parser.inference.resolve(parser.revealing.as_ref()?);
    super::surface::instance_surface_type(&parser.inference, &parser.models, &hidden)
}

/// Polymorphic recursion would make instances without end.
#[cfg(feature = "rust-import")]
pub(super) const MAX_INSTANCE_ROUNDS: usize = 32;

/// One round of `monomorphize`: the instance items and methods added.
#[cfg(feature = "rust-import")]
pub(super) fn instance_round<A: rawr_runtime::host::ImportAllocation>(
    engine: &Engine,
    (program, instances): (&mut Program, &mut Instances),
    models: &mut Models,
    allocation: &mut A,
    (mut readings, sourcing): (Option<&mut kept::Readings<'_>>, Option<&dyn Sourcing>),
) -> Result<Vec<Member>, rawr_resolve::ImportedFailure> {
    let templates = instances.templates.keys().cloned().collect::<BTreeSet<_>>();
    instances.unsettled.clear();
    let mut deciding = sourcing.map(Deciding::new);
    // The crate types the runner carries join as pieces where the program
    // doesn't declare them yet (D1165.1).
    if let Some(deciding) = deciding.as_mut()
        && deciding.sourcing.appends()
    {
        let carried = deciding.sourcing.carried();
        deciding
            .needs
            .extend(carried.iter().cloned().map(Need::Type));
    }
    {
        rawr_resolve::steps::next("reveal › instance round: interface");
        models.extend(engine, program, instances);
        if let Some(readings) = readings.as_deref_mut() {
            readings.begin(program, models);
        }
        rawr_resolve::steps::next("reveal › instance round: selecting templates");
        let mut ahead = Vec::new();
        let selections = select_templates(
            engine,
            program,
            models,
            &templates,
            allocation,
            readings.as_deref_mut(),
            &mut ahead,
        );
        for (template, selections, mut calls) in selections {
            calls.retain(|(_, path)| sourcing.is_some_and(|sourcing| sourcing.fixed(path)));
            if !calls.is_empty() {
                instances.crate_calls.insert(template.clone(), calls);
            }
            instances.selections.insert(template, selections);
        }
        instances.ahead.append(&mut ahead);
        let known = deciding
            .as_mut()
            .map(|deciding| deciding.known(program, instances))
            .unwrap_or_default();
        // Each call, by the body that makes it: the template and its types.
        let mut found = Vec::<(
            rawr_runtime::item::Key,
            rawr_runtime::item::Key,
            Vec<Ty>,
            Span,
        )>::new();
        let mut impl_uses = Vec::new();
        let mut seeds = Vec::new();
        rawr_resolve::steps::next("reveal › instance round: reading bodies");
        // A builtin type's methods too, as an impl for every type of a bound
        // `IntoIterator`, whose instance calls `Content::with_children`.
        let bodies = program
            .items()
            .iter()
            .filter_map(|shell| match &shell.kind {
                item::Kind::Function(definition) => {
                    let key = shell.key.as_ref()?;
                    Some((key, Body::Function(shell, definition)))
                }
                _ => None,
            })
            .chain(
                program
                    .methods()
                    .iter()
                    .chain(program.builtin_methods().iter())
                    .map(|definition| (definition.key(), Body::Method(definition))),
            )
            .filter(|(key, _)| !templates.contains(*key))
            .collect::<Vec<_>>();
        let reads = read_deciding(
            engine,
            (readings.as_deref_mut(), deciding.as_mut()),
            (program, &*models),
            &bodies,
            (&known, &mut instances.sourced),
            allocation,
        )?;
        for ((key, _), read) in bodies.into_iter().zip(reads) {
            found.extend(
                read.calls
                    .into_iter()
                    .map(|(template, types, call)| (key.clone(), template, types, call)),
            );
            impl_uses.extend(read.impl_uses);
            seeds.extend(read.seeds);
        }
        // The opened bodies the runner's fixed arguments settle, read for
        // their native uses alone (decision 3), each once per check: what
        // a later save may need, which only the native build's plan reads
        // (`Purpose`).
        if instances.purpose == Purpose::Plan {
            rawr_resolve::steps::next("reveal › instance round: demanded instances");
            let mut done = std::mem::take(&mut instances.demanded);
            let mut demanded = super::demand::read(
                engine,
                (program, &*instances, models),
                allocation,
                readings.as_deref_mut(),
                &seeds,
                &mut done,
            );
            instances.demanded = done;
            instances.ahead.append(&mut demanded);
        }
        rawr_resolve::steps::next("reveal › instance round: natives' instances");
        let mut added = Adding::default();
        // Each instance native code calls a template at, named by the key
        // its trampoline calls it by, ahead of marked callers', which then
        // share it (D869).
        let mut keyed =
            BTreeMap::<(rawr_runtime::item::Key, Vec<ImmutableString>), ImmutableString>::new();
        #[cfg(not(target_arch = "wasm32"))]
        for native in program.natives() {
            // The template native code's call names: a function, or a
            // method, by the path the running program's calls find it by.
            let Some(template) = instances
                .templates
                .keys()
                .find(|key| {
                    key.island_path()
                        .is_some_and(|(_, path)| *path == *native.path)
                })
                .cloned()
            else {
                continue;
            };
            let listed = &instances.templates[&template];
            let types = native
                .types
                .iter()
                .map(Ty::from_resolved)
                .collect::<Vec<_>>();
            // Each lifted `impl Trait` after the named parameters takes the
            // type its trampoline's owned stand-in is, and an `impl` of the
            // program's own trait one instance for each impl, keyed by it
            // (D869).
            let Some(alternatives) = stood_types(program, &template, &types, models) else {
                continue;
            };
            for (stood, given) in alternatives {
                let mut types = types.clone();
                types.extend(stood);
                let Some(names) = instance_names(&types, models) else {
                    continue;
                };
                let known = listed
                    .iter()
                    .any(|(written, _)| written.as_ref() == names.as_slice())
                    || added.holds(&template, &names);
                if !known {
                    keyed.insert(
                        (template.clone(), names.clone()),
                        format!("{}{given}", native.key).into(),
                    );
                    added.push(template.clone(), names, types);
                }
            }
        }
        // Two calls a macro gives one span may take two instances: neither
        // is known by its span.
        rawr_resolve::steps::next("reveal › instance round: calls' instances");
        let mut calls =
            BTreeMap::<(rawr_runtime::item::Key, Span), Option<Box<[ImmutableString]>>>::new();
        for (caller, template, types, call) in found {
            let Some(names) = instance_names(&types, models) else {
                continue;
            };
            calls
                .entry((caller, call))
                .and_modify(|known| {
                    if known.as_deref() != Some(names.as_slice()) {
                        *known = None;
                    }
                })
                .or_insert_with(|| Some(names.clone().into_boxed_slice()));
            let Some(listed) = instances.templates.get(&template) else {
                continue;
            };
            let known = listed
                .iter()
                .any(|(written, _)| written.as_ref() == names.as_slice())
                || added.holds(&template, &names);
            if !known {
                added.push(template, names, types);
            }
        }
        instances.calls = calls
            .into_iter()
            .filter_map(|(call, names)| Some((call, names?)))
            .collect();
        // Each new use of a script impl of a crate's trait whose parameters
        // touch a crate's types is an instance of the impl, and of each of
        // its functions.
        for (index, types, arguments) in impl_uses {
            let Some(known) = instances.impls.get(&index) else {
                continue;
            };
            let tys = types.iter().map(|(_, ty)| ty.clone()).collect::<Vec<_>>();
            let Some(names) = instance_names(&tys, models) else {
                continue;
            };
            if known
                .iter()
                .any(|instance| instance.names.as_ref() == names.as_slice())
            {
                continue;
            }
            let span = Span::NONE;
            let Some(named) = types
                .iter()
                .map(|(name, ty)| named_type(ty, models, span).map(|ty| (name.clone(), ty)))
                .collect::<Option<Box<[_]>>>()
            else {
                continue;
            };
            let Some(arguments) = arguments
                .iter()
                .map(|ty| named_type(ty, models, span))
                .collect::<Option<Box<[_]>>>()
            else {
                continue;
            };
            let item::Kind::Impl(implementation) = &program.items()[index].kind else {
                continue;
            };
            for function in implementation.functions.iter() {
                if let item::Lowering::NominalMethod(id) = function.body.lowering
                    && let Some(definition) = program.methods().get(id.index())
                {
                    added.push(definition.key().clone(), names.clone(), tys.clone());
                }
            }
            instances
                .impls
                .get_mut(&index)
                .expect("a known impl template")
                .push(super::instances::ImplInstance {
                    names: names.into_boxed_slice(),
                    types: named,
                    arguments,
                });
        }
        // Each instance the runner's earlier compiles added whose template
        // and types the program still has, at the types the generation that
        // added it lowered it at (D1165.1, D1152.2), after the round's own
        // uses, which come first.
        rawr_resolve::steps::next("reveal › instance round: carried instances");
        // Once one is listed or added, the program lists it in each later
        // round, which doesn't look at it again, nor at what the program
        // holds when none is left.
        let mut held = None;
        let mut listed_carried = Vec::new();
        let mut adds_carried = Vec::new();
        for (at, carried) in readings
            .as_deref()
            .into_iter()
            .flat_map(kept::Readings::carried)
        {
            let Some(listed) = instances.templates.get(&carried.template) else {
                continue;
            };
            let held = held.get_or_insert_with(|| Held::of(program));
            if !carried.types.iter().all(|ty| held.holds(ty)) {
                continue;
            }
            let Some(names) = instance_names(&carried.types, models) else {
                continue;
            };
            let known = listed
                .iter()
                .any(|(written, _)| written.as_ref() == names.as_slice())
                || added.holds(&carried.template, &names);
            if !known {
                added.push(carried.template.clone(), names, carried.types.to_vec());
                adds_carried.push(at);
            }
            listed_carried.push(at);
        }
        if let Some(readings) = readings.as_deref_mut() {
            readings.carries(&adds_carried);
            readings.list(listed_carried);
        }
        // One instance is added once, however many uses reach it, in this
        // round or an earlier one: a carried impl function and the impl's
        // use alike, as its name is its identity (D1141.3).
        rawr_resolve::steps::next("reveal › instance round: inserting instances");
        let mut once = BTreeSet::new();
        let mut added = added.list;
        added.retain(|(template, names, _)| {
            let listed = instances.templates.get(template).is_some_and(|listed| {
                listed
                    .iter()
                    .any(|(written, _)| written.as_ref() == names.as_slice())
            });
            !listed && once.insert((template.clone(), names.clone()))
        });
        // Each piece the round needs joins the program, checked by
        // rawr-resolve, and the next round reads what it declares
        // (D1187.3, D1187.4). What the needs' crate code calls by its
        // typed edges joins with them, types first (D1188.2).
        if let (Some(mut deciding), Some(sourcing)) = (deciding, sourcing) {
            deciding.ahead(
                program,
                instances,
                &added.iter().map(|(template, ..)| template).collect(),
            );
            deciding.batch((program, &*models));
            let mut appended = Vec::new();
            let mut answered = BTreeSet::new();
            for need in deciding.needs.iter().chain(&deciding.batched) {
                while let Some(piece) = sourcing.piece(need, program) {
                    let more = sourcing.more();
                    match program.append_piece(piece, &models.host) {
                        Ok(items) => {
                            sourcing.admitted();
                            appended.extend(items);
                            answered.insert(need.clone());
                        }
                        Err(refused) => {
                            if rawr_resolve::miss::verbose() {
                                eprintln!(
                                    "rawr: a piece the reveal needs was refused: {}",
                                    refused.error()
                                );
                            }
                            break;
                        }
                    }
                    if !more {
                        break;
                    }
                }
            }
            if let Some(readings) = readings.as_deref_mut() {
                deciding.wait(program, &answered, readings);
            }
            if !appended.is_empty() {
                instances.appended = true;
                instances.unsettled = std::mem::take(&mut deciding.needing);
                appended_templates(program, instances, &appended);
                // The tables take the appended items and sources by key, as
                // a round's instances join them (`Models::extend`).
                models.extend(engine, program, instances);
                // An appended generic whose body calls a crate's generic at
                // its parameters is compiled per instance, as the reveal's
                // first reading finds of the program's (D629).
                body_templates(
                    engine,
                    (program, instances),
                    models,
                    allocation,
                    (
                        readings.as_deref_mut(),
                        Candidates::Appended(&appended, sourcing),
                    ),
                )?;
            }
        }
        if added.is_empty() {
            return Ok(Vec::new());
        }
        // What a runner whose compile succeeds carries (D1165.1). None is
        // carried yet: each instance this compile added is listed with its
        // template, and the round adds only those not listed.
        if let Some(readings) = readings {
            readings.add(added.iter().map(|(template, _, types)| CarriedInstance {
                template: template.clone(),
                types: types.clone().into_boxed_slice(),
            }));
        }
        // Where each template is, found in one walk of the program rather
        // than one per instance.
        let placed = program.places(added.iter().map(|(template, ..)| template));
        let mut wanted = Vec::with_capacity(added.len());
        let mut listed = Vec::with_capacity(added.len());
        for (template, names, types) in added {
            let member = *placed
                .get(&template)
                .expect("a listed template is a function item or a method");
            let (generics, span) = match member {
                Member::Function(index) => {
                    let item::Kind::Function(definition) = &program.items()[index].kind else {
                        unreachable!("templates are function items");
                    };
                    (&definition.generics[..], definition.name.span)
                }
                Member::Method(id) => {
                    let definition = program.method(id);
                    (definition.generics(), definition.name_span())
                }
            };
            let substituted = generics
                .iter()
                .zip(&types)
                .map(|(generic, ty)| {
                    let named = named_type(ty, models, span)
                        .expect("an instance's types are each one a signature names");
                    (generic.name.text.clone(), named)
                })
                .collect::<Box<[_]>>();
            // A trait impl's function keeps its trait in its name, by which
            // native code reaches it (`Widget<M, T, R>::draw#1`); one native
            // code calls is named by the key its trampoline calls it by
            // (D869).
            let suffix = match keyed.get(&(template.clone(), names.clone())) {
                Some(key) => key.clone(),
                None => identity_suffix(&names).into(),
            };
            wanted.push(Instantiation::new(member, suffix, substituted.clone()));
            listed.push((template, member, names, substituted));
        }
        let instantiated = program.instantiate(wanted);
        for ((template, member, names, substituted), instance) in
            listed.into_iter().zip(&instantiated)
        {
            let key = instance.key();
            instances
                .templates
                .get_mut(&template)
                .expect("each template is listed")
                .push((names.into_boxed_slice(), key.clone()));
            let (parameters, generics) = match member {
                Member::Function(index) => {
                    let item::Kind::Function(definition) = &program.items()[index].kind else {
                        unreachable!("templates are function items");
                    };
                    (&definition.parameters[..], &definition.generics[..])
                }
                Member::Method(id) => {
                    let definition = program.method(id);
                    (definition.parameters(), definition.generics())
                }
            };
            let conversions = into_conversions(parameters, generics, &substituted);
            let bounds = instance_bounds(generics, &substituted);
            let trait_bounds = instance_trait_bounds(generics, &substituted);
            if !conversions.is_empty() {
                instances.conversions.insert(key.clone(), conversions);
            }
            if !bounds.is_empty() {
                instances.bounds.insert(key.clone(), bounds);
            }
            if !trait_bounds.is_empty() {
                instances.trait_bounds.insert(key.clone(), trait_bounds);
            }
            let scoped = generics
                .iter()
                .flat_map(|generic| generic.traits.iter().map(|name| name.text.clone()))
                .collect::<Box<[_]>>();
            if !scoped.is_empty() {
                instances.scoped.insert(key.clone(), scoped);
            }
            instances.types.insert(key.clone(), substituted);
        }
        // An instance of a function of an impl for a crate's type is read
        // for its calls in the next round too, as iced's `Tree::diff` at a
        // widget's types calls `Self::new` at them. Function items come
        // first, then methods, those of impls for builtin and crate types
        // last, each in the order added (`Member`'s order).
        let mut members: Vec<Member> = instantiated.iter().map(Instantiated::member).collect();
        members.sort_unstable();
        Ok(members)
    }
}

#[cfg(feature = "rust-import")]
pub struct ImportedOutput {
    pub uses: Box<[ImportedUse]>,
    /// Each row a runner's stand-in holds a native value by, where a
    /// program callable's output crosses as it (`ImportedUse::stand_in_row`,
    /// D1200.2): its `types` are the stand-in and the value's type.
    pub rows: Box<[ImportedUse]>,
    /// Those of `uses` the configuration's prepared set gives whatever the
    /// program is (`Instances::ahead`), sorted: the uses a runner built
    /// from the prepared set alone holds (D1121.7).
    pub prepared: Box<[ImportedUse]>,
    /// The script's impls of dependencies' traits (D594).
    pub impls: Box<[NativeImpl]>,
    /// The program each source is in.
    pub programs: Programs,
    /// Each prepared binding the check lowered without its uses, because
    /// rawr can't hold what it binds: where its lowering failed and why,
    /// which the check keeps with its refusals (#2698).
    pub dropped: Box<[Dropped]>,
}

/// A prepared binding that binds nothing (`ImportedOutput::dropped`): the
/// source and span its lowering failed at, and the error.
#[cfg(feature = "rust-import")]
pub struct Dropped {
    pub source: rawr_runtime::program::source::Id,
    pub span: Span,
    pub reason: Box<str>,
}

/// One script impl of a dependency's trait (D594): the script path of the
/// type it is for, and the program that declares the type.
#[cfg(feature = "rust-import")]
pub struct NativeImpl {
    pub owner: Box<str>,
    pub program: Box<str>,
    pub script: rawr_import_vocabulary::surface::instance::ScriptImpl,
}

/// The programs of a universe runner's crate (#1000), each a module with
/// its own `main`, and the program each source is in. A universe runner
/// names each program's script types by their index, so the same path
/// names a type in each program, and an impl crosses only with its own
/// program's uses. Outside a universe runner the crate is one program.
#[cfg(feature = "rust-import")]
pub struct Programs {
    mains: Box<[Box<[ImmutableString]>]>,
    sources: BTreeMap<rawr_runtime::program::source::Id, Box<str>>,
}

#[cfg(feature = "rust-import")]
impl Programs {
    pub(super) fn of(program: &Program) -> Self {
        let mut programs = Self {
            mains: Box::default(),
            sources: BTreeMap::new(),
        };
        if !rawr_import_vocabulary::universe::enabled() {
            return programs;
        }
        programs.mains = program
            .items()
            .iter()
            .filter(|shell| matches!(shell.kind, item::Kind::Function(_)))
            .filter_map(|shell| shell.key.as_ref())
            .filter(|key| key.owner().is_none() && key.name() == "main")
            .map(|key| Box::from(key.modules()))
            .collect();
        // A source is its file's module, the shortest its items are in.
        let mut modules = BTreeMap::<_, &[ImmutableString]>::new();
        for shell in program.items().iter() {
            let Some(key) = shell.key.as_ref() else {
                continue;
            };
            let shortest = modules.entry(shell.source).or_insert(key.modules());
            if key.modules().len() < shortest.len() {
                *shortest = key.modules();
            }
        }
        programs.sources = modules
            .into_iter()
            .map(|(source, modules)| (source, programs.space(modules)))
            .collect();
        programs
    }

    /// The program `modules` is in: the longest of the programs' modules
    /// it starts with, or the crate root's.
    fn space(&self, modules: &[ImmutableString]) -> Box<str> {
        (0..=modules.len())
            .rev()
            .map(|length| &modules[..length])
            .find(|space| self.mains.iter().any(|main| **main == **space))
            .unwrap_or_default()
            .iter()
            .map(ImmutableString::as_str)
            .collect::<Vec<_>>()
            .join("::")
            .into_boxed_str()
    }

    /// The program `source` is in.
    pub fn source(&self, source: rawr_runtime::program::source::Id) -> &str {
        self.sources.get(&source).map_or("", |program| program)
    }
}

/// A body's lowering in a pass that goes on past misses (#662), as
/// `recovered_result` and then `missing` take it.
#[cfg(feature = "rust-import")]
pub(super) fn body<T>(
    lowered: Result<T, Error>,
    more: Vec<Error>,
    allocation_failure: &mut Option<rawr_import_vocabulary::Error>,
    source: rawr_runtime::program::source::Id,
    missed: &mut Option<LoweringFailure>,
) -> Result<Option<T>, rawr_resolve::ImportedFailure> {
    missing(
        recovered_result(lowered, more, allocation_failure, source),
        missed,
    )
}

/// A body's first lowering is its result. One that missed an item Rawr
/// doesn't know is lowered once more, going on past each miss
/// (`recover_miss`), for what else it misses (#662). Only the first
/// lowering decides: going on past a miss would also take a candidate
/// that the first lowering tried and set aside. A first lowering that
/// failed otherwise keeps what it missed on the way, as the `deref` a
/// coercion through a crate type looked for.
#[cfg(feature = "rust-import")]
pub(super) fn again<T>(
    (lowered, missed): (Result<T, Error>, Vec<Error>),
    recover: impl FnOnce() -> (Result<T, Error>, Vec<Error>),
) -> (Result<T, Error>, Vec<Error>) {
    match lowered {
        Err(error) if LoweringFailure::miss_of(&error).is_some() => {
            let (second, mut more) = recover();
            more.extend(second.err());
            more.retain(|other| *other != error);
            (Err(error), more)
        }
        Err(error) => (Err(error), missed),
        lowered => (lowered, Vec::new()),
    }
}

/// A body's lowering, with what a second lowering of it missed besides
/// (`again`) kept beside its failure.
#[cfg(feature = "rust-import")]
pub(super) fn recovered_result<T>(
    lowered: Result<T, Error>,
    more: Vec<Error>,
    allocation_failure: &mut Option<rawr_import_vocabulary::Error>,
    source: rawr_runtime::program::source::Id,
) -> Result<T, rawr_resolve::ImportedFailure> {
    match imported_result(lowered, allocation_failure, source) {
        Err(rawr_resolve::ImportedFailure::Lowering(mut failure)) => {
            failure.keep(more);
            Err(rawr_resolve::ImportedFailure::Lowering(failure))
        }
        result => result,
    }
}

/// A body's result in a pass that goes on past misses (#662): `None` for a
/// body that failed once an earlier body missed an item Rawr doesn't know,
/// whose miss is kept with that one when it names one too. The first
/// failure is the pass's error, as when the pass stopped at it.
#[cfg(feature = "rust-import")]
pub(super) fn missing<T>(
    result: Result<T, rawr_resolve::ImportedFailure>,
    missed: &mut Option<LoweringFailure>,
) -> Result<Option<T>, rawr_resolve::ImportedFailure> {
    match (result, missed.as_mut()) {
        (Ok(value), _) => Ok(Some(value)),
        (Err(rawr_resolve::ImportedFailure::Lowering(failure)), Some(first)) => {
            first.also(failure);
            Ok(None)
        }
        (Err(rawr_resolve::ImportedFailure::Lowering(failure)), None) if failure.missed() => {
            *missed = Some(failure);
            Ok(None)
        }
        (Err(failure), _) => Err(failure),
    }
}

#[cfg(feature = "rust-import")]
pub(super) fn imported_result<T>(
    result: Result<T, Error>,
    allocation_failure: &mut Option<rawr_import_vocabulary::Error>,
    source: rawr_runtime::program::source::Id,
) -> Result<T, rawr_resolve::ImportedFailure> {
    match result {
        Ok(value) => Ok(value),
        Err(_) if allocation_failure.is_some() => Err(rawr_resolve::ImportedFailure::Surface(
            allocation_failure
                .take()
                .expect("guard proves a retained allocation failure"),
        )),
        Err(error) => Err(rawr_resolve::ImportedFailure::Lowering(
            LoweringFailure::original(source, error.into()),
        )),
    }
}

/// The script's impls of a dependency's traits for its own types (D594),
/// each with the script path of its owner, which crosses into native code
/// as its proxy: `impl canvas::Program<Message> for Arc`. Native code calls
/// each function through the runner's impl for the proxy.
#[cfg(feature = "rust-import")]
pub(super) fn native_impls(
    program: &Program,
    models: &Models,
    programs: &Programs,
) -> Result<Vec<NativeImpl>, rawr_resolve::ImportedFailure> {
    let mut impls = Vec::new();
    for (index, shell) in program.items().iter().enumerate() {
        let item::Kind::Impl(implementation) = &shell.kind else {
            continue;
        };
        let script = |ty: &resolved::Type| match ty {
            resolved::Type::Path(resolved::Path {
                target: resolved::Target::Script { definition, .. },
                ..
            }) => Some(*definition),
            _ => None,
        };
        // `impl canvas::Program<Message> for Arc`, of a dependency's trait
        // for a script type; or `impl From<Shade> for iced::Color`, of the
        // prelude's conversion from a script type into a crate's, which a
        // crate's `impl Into<Color>` takes. So is `impl From<Language> for
        // String`, into a std type the runner names, which a crate's `impl
        // Into<String>` takes (#1987). Each crosses with its script type.
        let (path, arguments, definition): (&str, &[resolved::Type], _) =
            match &implementation.trait_ {
                Some(item::TraitImpl::Native {
                    path, arguments, ..
                }) => match script(&implementation.owner) {
                    Some(definition) => (path.as_str(), arguments, definition),
                    None => continue,
                },
                Some(item::TraitImpl::User { name, arguments })
                    if name.text == "From"
                        && script(&implementation.owner).is_none()
                        && match &implementation.owner {
                            resolved::Type::Path(resolved::Path {
                                target: resolved::Target::Host { .. },
                                ..
                            }) => true,
                            resolved::Type::Path(resolved::Path {
                                target: resolved::Target::Builtin,
                                ..
                            }) => impl_surface_type(
                                models,
                                &Ty::from_resolved(&implementation.owner),
                                &[],
                            )
                            .is_some(),
                            _ => false,
                        } =>
                {
                    match arguments.as_ref() {
                        [argument] => match script(argument) {
                            Some(definition) => ("::core::convert::From", arguments, definition),
                            None => continue,
                        },
                        _ => continue,
                    }
                }
                _ => continue,
            };
        // An impl whose associated type the runner would hold as its class
        // where the trait asks what the class can't answer crosses as no
        // adapter: each use whose bound it meets runs from source.
        if models.script_impls.iter().any(|implementation| {
            implementation.index == index
                && super::surface::associated_beyond_class(models, implementation)
        }) {
            continue;
        }
        // An impl compiled for each use a crate's bound makes of it (D629)
        // is one impl of the runner's per instance, at its types; any other
        // is one, at its own parameters.
        let instances = match models.instances.impls.get(&index) {
            Some(instances) => instances.iter().map(Some).collect::<Vec<_>>(),
            None => vec![None],
        };
        let owner = models.definition(definition).definition().key().modules();
        for instance in instances {
            impls.push(NativeImpl {
                owner: models.script_path(definition),
                program: programs.space(owner),
                script: native_impl(
                    program,
                    models,
                    shell,
                    implementation,
                    path,
                    arguments,
                    instance,
                )?,
            });
        }
    }
    Ok(impls)
}

/// The program's impls the verdict of `using` reads: `impls` where the
/// round read them, none for a use that names no program type, and `None`
/// for one that names a program type where the round couldn't read them,
/// whose verdict waits for a round that can.
#[cfg(feature = "rust-import")]
fn crossing_known<'i>(
    impls: Option<&'i [NativeImpl]>,
    using: &ImportedUse,
) -> Option<&'i [NativeImpl]> {
    match impls {
        Some(impls) => Some(impls),
        None if using.types.iter().any(names_script) => None,
        None => Some(&[]),
    }
}

/// Whether `ty` names a program type.
#[cfg(feature = "rust-import")]
fn names_script(ty: &rawr_import_vocabulary::classify::representability::convert::Type) -> bool {
    use rawr_import_vocabulary::classify::representability::convert::Type;
    match ty {
        Type::Script { .. } => true,
        Type::Nominal { arguments, .. } | Type::Tuple(arguments) => {
            arguments.iter().any(names_script)
        }
        Type::Option(inner)
        | Type::Range(inner)
        | Type::Borrowed { ty: inner, .. }
        | Type::Sequence { element: inner, .. }
        | Type::ConstArray { element: inner, .. }
        | Type::ProfileMessage { payload: inner, .. }
        | Type::Projection { base: inner, .. } => names_script(inner),
        Type::Result(ok, error) => names_script(ok) || names_script(error),
        Type::FunctionItem { input, output } => names_script(input) || names_script(output),
        Type::Object(object) => object.arguments().iter().any(names_script),
        Type::Unit
        | Type::Never
        | Type::Builtin(_)
        | Type::Parameter(_)
        | Type::Inferred
        | Type::Constant(_) => false,
    }
}

/// One impl of the runner's for the script's impl `implementation` of the
/// trait at `path` (`native_impls`): at `instance`'s types, or at its own
/// parameters.
#[cfg(feature = "rust-import")]
#[allow(clippy::too_many_lines)]
pub(super) fn native_impl(
    program: &Program,
    models: &Models,
    shell: &item::Shell,
    implementation: &item::Impl,
    path: &str,
    arguments: &[resolved::Type],
    instance: Option<&super::instances::ImplInstance>,
) -> Result<rawr_import_vocabulary::surface::instance::ScriptImpl, rawr_resolve::ImportedFailure> {
    use rawr_import_vocabulary::surface::instance::{ImplReceiver, ScriptImpl, ScriptImplFunction};
    {
        let generics = match instance {
            Some(_) => Vec::new(),
            None => implementation
                .generics
                .iter()
                .map(|generic| generic.name.text.clone())
                .collect::<Vec<_>>(),
        };
        let at_instance = |ty: &resolved::Type| match instance {
            Some(instance) => substitute_parameters(ty, &instance.types),
            None => ty.clone(),
        };
        // An associated type Rust code holds as a script value, as a
        // program's `type State = RefCell<Vec<Cache>>`, has none of the
        // bounds the trait may ask of it, such as `Default`. The runner
        // names it by a proxy of its own beside the owner's, whose
        // `Default` is the type's (`model::associated_path`), and the
        // impl's signatures name it by that proxy where they name the type.
        let owner_path = match &implementation.owner {
            resolved::Type::Path(resolved::Path {
                target: resolved::Target::Script { definition, .. },
                ..
            }) => Some(models.script_path(*definition)),
            _ => None,
        };
        let proxies = implementation
            .associated
            .iter()
            .filter_map(|(name, ty)| {
                let (krate, owner) = owner_path.as_deref()?.split_once("::")?;
                let converted =
                    impl_surface_type(models, &Ty::from_resolved(&at_instance(ty)), &generics)?;
                holds_value(&converted).then(|| {
                    (
                        rawr_runtime::resolved::full_type_name(ty),
                        rawr_import_vocabulary::classify::representability::convert::Type::Script {
                            path: format!(
                                "{krate}::{}",
                                rawr_runtime::program::model::associated_path(owner, &name.text)
                            )
                            .into(),
                            arguments: Box::default(),
                            holder: rawr_import_vocabulary::classify::representability::convert::Holder::Proxy,
                        },
                    )
                })
            })
            .collect::<Vec<_>>();
        let proxy = |ty: &resolved::Type| {
            let text = rawr_runtime::resolved::full_type_name(ty);
            proxies
                .iter()
                .find(|(written, _)| *written == text)
                .map(|(_, proxy)| proxy.clone())
        };
        // A type the impl names that has no Rust type in the runner can't
        // cross, and rustc would refuse the runner without the impl.
        let convert = |ty: &resolved::Type| {
            if let Some(proxy) = proxy(ty) {
                return Ok(proxy);
            }
            if let resolved::Type::Reference {
                mutable, target, ..
            } = ty
                && let Some(proxy) = proxy(target)
            {
                return Ok(
                    rawr_import_vocabulary::classify::representability::convert::Type::Borrowed {
                        mutable: *mutable,
                        ty: Box::new(proxy),
                    },
                );
            }
            impl_surface_type(models, &Ty::from_resolved(&at_instance(ty)), &generics).ok_or_else(
                || {
                    rawr_resolve::ImportedFailure::Lowering(LoweringFailure::original(
                        shell.source,
                        Error::UnsupportedNominalSyntax {
                            construct: rawr_resolve::Unsupported::said(format!(
                                "`{}` in an impl of `{path}` whose functions native code calls \
                                 is not supported in Rawr yet: the type has no Rust type for the \
                                 impl to name",
                                rawr_runtime::resolved::full_type_name(ty)
                            )),
                            source: rawr_resolve::type_span(ty),
                        }
                        .into(),
                    ))
                },
            )
        };
        let owner = convert(&implementation.owner)?;
        // An instance writes every argument of the trait, its defaults too.
        let arguments = match instance {
            Some(instance) => &instance.arguments[..],
            None => arguments,
        };
        let arguments = arguments
            .iter()
            .map(convert)
            .collect::<Result<Box<[_]>, _>>()?;
        let associated = implementation
            .associated
            .iter()
            .map(|(name, ty)| Ok((Box::<str>::from(name.text.as_str()), convert(ty)?)))
            .collect::<Result<Box<[_]>, rawr_resolve::ImportedFailure>>()?;
        let mut functions = Vec::new();
        for function in implementation.functions.iter() {
            let item::Lowering::NominalMethod(id) = function.body.lowering else {
                continue;
            };
            let Some(definition) = program.get_method(id) else {
                continue;
            };
            // At an instance, the function's instance, whose signature is at
            // the instance's types and whose opaque output is revealed.
            let definition =
                match instance {
                    Some(instance) => {
                        let Some(key) = models.instances.templates.get(definition.key()).and_then(
                            |instances| {
                                instances
                                    .iter()
                                    .find(|(names, _)| *names == instance.names)
                                    .map(|(_, key)| key)
                            },
                        ) else {
                            continue;
                        };
                        let Some(found) =
                            program.methods().iter().find(|method| method.key() == key)
                        else {
                            continue;
                        };
                        found
                    }
                    None => definition,
                };
            // The member as the running program holds it: its owner's path,
            // as the runner names the owner (`crossing_path`), then its name
            // (`rawr_runtime::island::shared`).
            let owner_path = match definition.key().owner() {
                Some(type_def::Identity::Script(owner)) => models.tables.runtime.crossing_path(
                    &owner
                        .modules()
                        .iter()
                        .map(ImmutableString::as_str)
                        .chain([owner.name()])
                        .collect::<Vec<_>>()
                        .join("::"),
                ),
                _ => continue,
            };
            let receiver = match &function.receiver {
                None => ImplReceiver::None,
                Some(rawr_runtime::item::Receiver::Shared(_)) => ImplReceiver::Shared,
                Some(rawr_runtime::item::Receiver::Mutable(_)) => ImplReceiver::Mutable,
                Some(
                    rawr_runtime::item::Receiver::Owned(_)
                    | rawr_runtime::item::Receiver::OwnedMutable(_)
                    | rawr_runtime::item::Receiver::Boxed { .. },
                ) => ImplReceiver::Owned,
            };
            let (inputs, output) = match instance {
                Some(_) => (
                    definition
                        .parameters()
                        .iter()
                        .map(|parameter| convert(&parameter.ty))
                        .collect::<Result<Box<[_]>, _>>()?,
                    match &function.output {
                        Some(_) => convert(definition.output())?,
                        None => {
                            rawr_import_vocabulary::classify::representability::convert::Type::Unit
                        }
                    },
                ),
                None => (
                    function
                        .parameters
                        .iter()
                        .map(|parameter| convert(&parameter.ty))
                        .collect::<Result<Box<[_]>, _>>()?,
                    // An opaque output, as a viewer's `fn image(..) -> impl
                    // Widget<Message> + 'a`, is the type its body revealed
                    // (`lower_nominal::reveal`), which no `impl Trait`
                    // names: the impl gives that type, as rustc lets an impl
                    // refine its trait's `impl Trait` (#83).
                    match &function.output {
                        Some(output) if output.has_opaque() => convert(definition.output())?,
                        Some(output) => convert(output)?,
                        None => {
                            rawr_import_vocabulary::classify::representability::convert::Type::Unit
                        }
                    },
                ),
            };
            // Each type parameter native code fills, with its bounds as
            // the impl writes them (#593).
            let mut generics = Vec::with_capacity(function.opaque.len());
            for generic in function.opaque.iter() {
                let mut bounds = Vec::with_capacity(generic.bounds.len());
                for bound in generic.bounds.iter() {
                    bounds.push(rawr_import_vocabulary::surface::instance::ImplBound::new(
                        bound.path.as_str().into(),
                        bound.lifetimes.iter().map(lifetime_text).collect(),
                        bound
                            .arguments
                            .iter()
                            .map(&convert)
                            .collect::<Result<Box<[_]>, _>>()?,
                    ));
                }
                generics.push(rawr_import_vocabulary::surface::instance::ImplGeneric::new(
                    generic.name.as_str().into(),
                    bounds.into_boxed_slice(),
                ));
            }
            functions.push(
                ScriptImplFunction::new(
                    function.name.text.as_str().into(),
                    format!("{owner_path}::{}", definition.key().name()).into(),
                    receiver,
                    inputs,
                    output,
                )
                .with_generics(generics.into_boxed_slice())
                .with_formatter(function.formatter.as_ref().and_then(|formatter| {
                    let position = function
                        .parameters
                        .iter()
                        .position(|parameter| parameter.name.text == *formatter)?;
                    u32::try_from(position).ok()
                })),
            );
        }
        let (lifetimes, lifetime_names) = match &implementation.trait_ {
            Some(item::TraitImpl::Native {
                lifetimes,
                lifetime_names,
                ..
            }) => (*lifetimes, lifetime_names.clone()),
            _ => (0, Box::default()),
        };
        Ok(ScriptImpl::new(
            owner,
            path.into(),
            arguments,
            generics.iter().map(|name| name.as_str().into()).collect(),
            associated,
            functions.into_boxed_slice(),
        )
        .with_lifetimes(u32::try_from(lifetimes).unwrap_or(u32::MAX))
        .with_lifetime_names(lifetime_names.iter().map(lifetime_text).collect()))
    }
}

#[cfg(all(test, feature = "rust-import"))]
mod tests {
    use super::Adding;
    use rawr_resolve::instantiation::Member;
    use rawr_resolve::item;
    use rawr_resolve::method;

    /// A round finds where each template of the instances it adds is in
    /// one walk of the program, and whether an instance is added already
    /// by its template and names, not by walking those added before it.
    #[test]
    fn a_round_finds_each_templates_place_and_each_added_instance_by_key() {
        let engine = rawr_runtime::Engine::new();
        let program = rawr_resolve::resolve(
            engine
                .parse_unit(
                    "fn pick<T>(value: T) -> T { value }\n\
                     struct S;\n\
                     impl S { fn get<T>(&self, value: T) -> T { value } }\n\
                     fn main() {}\n",
                )
                .unwrap(),
            engine.host_registry(),
        )
        .unwrap();
        let (function, pick) = program
            .items()
            .iter()
            .enumerate()
            .find_map(|(at, shell)| match &shell.kind {
                item::Kind::Function(definition) if definition.name.text.as_str() == "pick" => {
                    Some((at, shell.key.clone().unwrap()))
                }
                _ => None,
            })
            .unwrap();
        let (method, get) = program
            .methods()
            .iter()
            .enumerate()
            .find(|(_, definition)| definition.name() == "get")
            .map(|(at, definition)| (at, definition.key().clone()))
            .unwrap();
        let placed = program.places([&pick, &get, &pick]);
        assert_eq!(placed.get(&pick), Some(&Member::Function(function)));
        assert_eq!(
            placed.get(&get),
            Some(&Member::Method(method::Id::from_index(method)))
        );
        assert_eq!(placed.len(), 2, "only the templates asked for are placed");

        let mut added = Adding::default();
        let names = vec![rawr_runtime::ImmutableString::from("i64")];
        assert!(!added.holds(&pick, &names));
        added.push(pick.clone(), names.clone(), Vec::new());
        assert!(added.holds(&pick, &names));
        assert!(!added.holds(&get, &names), "another template's instance");
        assert!(!added.holds(&pick, &[rawr_runtime::ImmutableString::from("f64")]));
        assert_eq!(added.list.len(), 1);
    }

    /// A round asks whether the program still has a carried instance's
    /// types from what it made of the program once, its script types and
    /// its functions by identity.
    #[test]
    fn a_round_asks_whether_a_carried_instances_types_are_held_from_one_index() {
        use super::super::ty::Ty;
        let engine = rawr_runtime::Engine::new();
        let program = rawr_resolve::resolve(
            engine
                .parse_unit("struct S;\nfn pick() {}\nfn main() {}\n")
                .unwrap(),
            engine.host_registry(),
        )
        .unwrap();
        let held = super::Held::of(&program);
        let id = program.types()[0].id();
        assert!(held.holds(&Ty::Script(id, Box::default())));
        let mut taken = std::collections::BTreeSet::from([id]);
        let removed = rawr_runtime::type_def::Id::keyed(program.types()[0].key(), &mut taken);
        assert!(
            !held.holds(&Ty::Script(removed, Box::default())),
            "a type the program no longer declares"
        );
        assert!(held.holds(&Ty::Unit));
    }

    /// A carried instance a round of a reveal found listed or added is
    /// one no later round of that reveal looks at again; the next reveal
    /// looks at each carried instance again (#2698).
    #[test]
    fn a_carried_instance_a_round_listed_is_left_to_the_reveals_later_rounds() {
        use super::super::ty::Ty;
        let engine = rawr_runtime::Engine::new();
        let program = rawr_resolve::resolve(
            engine
                .parse_unit("fn pick() {}\nfn take() {}\nfn main() {}\n")
                .unwrap(),
            engine.host_registry(),
        )
        .unwrap();
        let key = |name: &str| {
            program
                .items()
                .iter()
                .find_map(|shell| shell.key.clone().filter(|key| key.name() == name))
                .unwrap()
        };
        let carried = [key("pick"), key("take")].map(|template| super::CarriedInstance {
            template,
            types: Box::new([Ty::Unit]),
        });
        let mut lowerings = super::super::Lowerings::new();
        {
            let mut readings = super::kept::Readings::open(&engine, &mut lowerings);
            readings.add(carried.iter().cloned());
            readings.succeeded();
        }
        lowerings.carry();
        let looked = |readings: &super::kept::Readings<'_>| {
            readings
                .carried()
                .map(|(at, instance)| (at, instance.template.name().to_string()))
                .collect::<Vec<_>>()
        };
        let mut readings = super::kept::Readings::open(&engine, &mut lowerings);
        assert_eq!(looked(&readings), [(0, "pick".into()), (1, "take".into())]);
        readings.list([0]);
        assert_eq!(
            looked(&readings),
            [(1, "take".into())],
            "a later round looks only at the one no round listed"
        );
        drop(readings);
        let readings = super::kept::Readings::open(&engine, &mut lowerings);
        assert_eq!(
            looked(&readings).len(),
            2,
            "the next reveal looks at each again"
        );
    }
    /// A compile's rounds that add an instance already carried carry it
    /// once, in the place it was first carried, and one at other types
    /// beside it.
    #[test]
    fn carrying_an_instance_again_keeps_one_in_its_first_place() {
        use super::super::ty::Ty;
        let engine = rawr_runtime::Engine::new();
        let program = rawr_resolve::resolve(
            engine
                .parse_unit("fn pick() {}\nfn take() {}\nfn main() {}\n")
                .unwrap(),
            engine.host_registry(),
        )
        .unwrap();
        let key = |name: &str| {
            program
                .items()
                .iter()
                .find_map(|shell| shell.key.clone().filter(|key| key.name() == name))
                .unwrap()
        };
        let instance = |name: &str, ty: Ty| super::CarriedInstance {
            template: key(name),
            types: Box::new([ty]),
        };
        let mut lowerings = super::super::Lowerings::new();
        let rounds = [
            vec![instance("pick", Ty::Unit), instance("take", Ty::Unit)],
            vec![
                instance("take", Ty::Unit),
                instance("pick", Ty::Bool),
                instance("pick", Ty::Unit),
            ],
        ];
        for added in rounds {
            let mut readings = super::kept::Readings::open(&engine, &mut lowerings);
            readings.add(added);
            readings.succeeded();
            drop(readings);
            lowerings.carry();
        }
        assert_eq!(
            lowerings.carried(),
            [
                instance("pick", Ty::Unit),
                instance("take", Ty::Unit),
                instance("pick", Ty::Bool),
            ]
        );
    }
}
