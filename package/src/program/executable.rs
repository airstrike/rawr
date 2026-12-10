//! Immutable compiler proof bundle pairing stable metadata with lowering.

use rawr_runtime::{capability, host, item, signature, type_def};
use rawr_runtime::{Engine, ImmutableString, Scope, AST};
use std::collections::BTreeMap;
use std::fmt;

/// One compiler-validated program paired with its exact AST and support.
///
/// Construction is private and consumes one resolved program. There is no API
/// that accepts caller-supplied metadata or an [`AST`], so lowering from one
/// compilation cannot be paired with proofs from another.
///
/// ```compile_fail
/// use rawr_package::program::Executable;
/// use rawr_runtime::AST;
/// let _ = Executable::new(AST::empty());
/// ```
///
/// ```compile_fail
/// use rawr_package::Compiler;
/// use rawr_runtime::Engine;
/// let executable = Compiler::new(&Engine::new()).compile_executable("40 + 2").unwrap();
/// let _ = executable.ast;
/// ```
pub struct Executable {
    origin: rawr_runtime::program::origin::Origin,
    package: ImmutableString,
    source: rawr_runtime::program::source::Id,
    sources: rawr_runtime::program::source::Table,
    generation: rawr_runtime::program::GenerationId,
    model: rawr_runtime::program::model::Model,
    schemas: rawr_runtime::program::schema::Manifest,
    callables: BTreeMap<item::Key, Callable>,
    host_dependencies: Box<[host::facade::Dependency]>,
    runtime_requirements: Box<[host::runtime::Requirement]>,
    projection_requirements: Box<[host::projection::Site]>,
    /// Source evidence of compiled functions that are not callables (the
    /// functions of trait impls for builtin types), by source: an
    /// error inside one, reached from a callable, still names user source.
    helper_locations: BTreeMap<rawr_runtime::program::source::Key, Box<[Location]>>,
    ast: AST,
    /// The same contribution also follows closure-captured compiler support.
    #[cfg(feature = "rust-import")]
    kept: Option<rawr_runtime::keep::Keep>,
}

pub(crate) struct Callable {
    source: rawr_runtime::program::source::Id,
    value: item::Value,
    arity: usize,
    /// A free function's `&mut` parameter its body takes as `this`
    /// (`fn update(state: &mut State, ..)`), bound as a method's receiver.
    this: Option<usize>,
    dispatch: Dispatch,
    /// A free function's signature as written, for typed handles.
    signature: Option<super::signatures::Signature>,
    locations: Option<Locations>,
    /// A trait impl's function for a builtin or a crate's type, which other
    /// functions call as a helper too: its source evidence is theirs.
    helper: bool,
    /// An `async fn` or method: its body runs as an async block, one of
    /// its closures, as Rust desugars it.
    // Only a reload's refusal reads it, in a rust-import build.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    asynchronous: bool,
}

struct Locations {
    source: rawr_runtime::program::source::Key,
    entries: Box<[Location]>,
}

#[derive(Clone, Copy)]
struct Location {
    generated: rawr_runtime::Span,
    original: rawr_runtime::Span,
    nesting: usize,
    /// The compiler wrote the code itself, around the program's statements:
    /// an error in it is located at `original`, but no debugger stops there.
    written: bool,
}

/// The compiler's evidence for one program's source, kept apart from its
/// [`AST`]: it maps a runtime error's position in the lowered program back
/// to the source the program was compiled from.
#[doc(hidden)]
pub struct Positions {
    callables: Box<[Location]>,
    helpers: Box<[Location]>,
    /// The program's other sources, each with its own evidence: where
    /// [`Self::locate`] looks when the entry source holds no position.
    others: Box<[(rawr_runtime::diagnostic::Source, Positions)]>,
}

impl Positions {
    /// The source span of `error`'s deepest position. It is `None` when the
    /// compiler kept no evidence for that position.
    #[must_use]
    pub fn translate(&self, error: &rawr_runtime::EvalAltResult) -> Option<rawr_runtime::Span> {
        let position = deepest_position(error);
        if position.is_none() {
            return None;
        }
        self.original(position)
    }

    /// The source and span of `error`'s deepest position: in the entry
    /// source, `entry`, or in another source of the program, such as a
    /// module's file. It is `None` when the compiler kept no evidence for
    /// that position.
    #[must_use]
    pub fn locate<'a>(
        &'a self,
        entry: &'a rawr_runtime::diagnostic::Source,
        error: &rawr_runtime::EvalAltResult,
    ) -> Option<(&'a rawr_runtime::diagnostic::Source, rawr_runtime::Span)> {
        self.locate_position(entry, deepest_position(error))
    }

    /// The source and span that `position` in the lowered program comes
    /// from: in the entry source, `entry`, or in another source of the
    /// program. It is `None` in code the compiler wrote around the
    /// sources'.
    #[must_use]
    pub fn locate_position<'a>(
        &'a self,
        entry: &'a rawr_runtime::diagnostic::Source,
        position: rawr_runtime::Position,
    ) -> Option<(&'a rawr_runtime::diagnostic::Source, rawr_runtime::Span)> {
        if position.is_none() {
            return None;
        }
        self.original(position)
            .map(|span| (entry, span))
            .or_else(|| {
                self.others.iter().find_map(|(source, positions)| {
                    positions.original(position).map(|span| (source, span))
                })
            })
    }

    /// The source and span of the program's statement that starts at
    /// `position`: as [`Self::locate_position`] places it, but `None` in
    /// code the compiler wrote among the program's statements too, such as
    /// the check of a parameter's value where its function's body starts.
    #[must_use]
    pub fn locate_statement<'a>(
        &'a self,
        entry: &'a rawr_runtime::diagnostic::Source,
        position: rawr_runtime::Position,
    ) -> Option<(&'a rawr_runtime::diagnostic::Source, rawr_runtime::Span)> {
        if position.is_none() {
            return None;
        }
        let (source, location) = self
            .innermost(position)
            .map(|location| (entry, location))
            .or_else(|| {
                self.others.iter().find_map(|(source, positions)| {
                    positions
                        .innermost(position)
                        .map(|location| (source, location))
                })
            })?;
        (!location.written).then_some((source, location.original))
    }

    /// `position` in the lowered program as a position in the source's own
    /// text, or none when the evidence does not cover it: code the compiler
    /// wrote around the source's.
    pub(crate) fn located(&self, position: rawr_runtime::Position) -> rawr_runtime::Position {
        if position.is_none() {
            return position;
        }
        self.original(position)
            .map_or(rawr_runtime::Position::NONE, |span| span.start())
    }

    fn original(&self, position: rawr_runtime::Position) -> Option<rawr_runtime::Span> {
        self.innermost(position).map(|location| location.original)
    }

    fn innermost(&self, position: rawr_runtime::Position) -> Option<&Location> {
        innermost(&self.callables, position).or_else(|| innermost(&self.helpers, position))
    }
}

/// The innermost location whose generated span holds `position`.
fn innermost(entries: &[Location], position: rawr_runtime::Position) -> Option<&Location> {
    entries
        .iter()
        .filter(|location| {
            position >= location.generated.start() && position <= location.generated.end()
        })
        .min_by_key(|location| {
            (
                location.nesting,
                span_width(location.generated),
                location.generated.start(),
                location.original.start(),
                location.original.end(),
            )
        })
}

pub(crate) enum Dispatch {
    Function(ImmutableString),
    Method(ImmutableString),
    Variant {
        identity: type_def::Identity,
        schema: rawr_runtime::program::schema::Fingerprint,
        variant: rawr_runtime::types::nominal::variant::Id,
    },
}

impl fmt::Debug for Executable {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Executable")
            .field("types", &self.schemas.len())
            .field("items", &self.callables.len())
            .field("lowering", &"<private>")
            .finish()
    }
}

impl Executable {
    pub(crate) fn from_package_resolved(
        engine: &Engine,
        program: rawr_resolve::Program,
        scope: Option<&Scope>,
        optimization_level: rawr_runtime::OptimizationLevel,
    ) -> Result<Self, rawr_resolve::LoweringFailure> {
        Self::from_resolved_at(engine, program, scope, optimization_level)
    }

    fn from_resolved_at(
        engine: &Engine,
        program: rawr_resolve::Program,
        scope: Option<&Scope>,
        optimization_level: rawr_runtime::OptimizationLevel,
    ) -> Result<Self, rawr_resolve::LoweringFailure> {
        let generation = rawr_runtime::program::GenerationId::issue();
        let model = rawr_resolve::model::new(generation, &program);
        // A type that names a marked type's mirror names the marked type,
        // as the lowering's types do (#1484).
        #[cfg(feature = "rust-import")]
        let model =
            rawr_resolve::model::mirroring(model, &program, &engine.host_registry().share());
        Self::from_lowering(engine, &program, model, |program, model| {
            rawr_lower::lower(engine, program, model, scope, optimization_level)
                .map(|output| (output, ()))
        })
        .map(|(executable, ())| executable)
    }

    /// Consume one resolved program into executable support and its
    /// native-use evidence. A compile lent `kept`, a runner's lowerings,
    /// reuses what they hold and keeps what it lowers in them, lent to a
    /// compile against `carrier`, its native carrier's identity. Each
    /// crate generic use a body makes at type arguments is decided by
    /// `sourcing`, the verdict against the build the compile is for
    /// (D1186.2).
    #[cfg(feature = "rust-import")]
    pub(crate) fn from_package_with_uses<A: host::ImportAllocation>(
        engine: &Engine,
        (kept, carrier, sourcing): (
            Option<&mut rawr_lower::Lowerings>,
            Option<[u8; 32]>,
            Option<&dyn rawr_lower::Sourcing>,
        ),
        program: rawr_resolve::Program,
        allocation: &mut A,
        scope: Option<&Scope>,
        optimization_level: rawr_runtime::OptimizationLevel,
    ) -> Result<(Self, rawr_lower::ImportedOutput), rawr_resolve::ImportedFailure> {
        let mut kept = kept.map(|kept| kept.lend(carrier));
        rawr_resolve::steps::next("lower › reveal");
        // The executable lowers and collects its own uses, so its reveal
        // reads nothing ahead for the native build's plan (#2698).
        let revealed = rawr_lower::Revealed::executable(
            engine,
            program,
            &engine.host_registry().share(),
            allocation,
            kept.as_deref_mut(),
            sourcing,
        )?;
        rawr_resolve::steps::next("lower › taking the reveal");
        let owner = allocation.support_owner();
        let program = revealed.program();
        // The model the reveal built for the compile's own generation
        // (D553), which its lowering read (#2698).
        let model = revealed.model().clone();
        let (mut executable, imported) = Self::from_lowering(engine, program, model, |_, _| {
            rawr_lower::with_uses(
                engine,
                kept,
                &revealed,
                allocation,
                scope,
                optimization_level,
            )
            .map_err(|failure| failure.placed(program.source()))
        })?;
        executable.kept = owner;
        Ok((executable, imported))
    }

    /// The executable `lower` lowers `program` into, of `model`, the
    /// runtime's model of `program` for the generation it is issued for.
    fn from_lowering<T, E>(
        engine: &Engine,
        program: &rawr_resolve::Program,
        model: rawr_runtime::program::model::Model,
        lower: impl FnOnce(
            &rawr_resolve::Program,
            &rawr_runtime::program::model::Model,
        ) -> Result<(rawr_lower::Output, T), E>,
    ) -> Result<(Self, T), E> {
        let origin = engine.origin();
        let package = program.package().into();
        let source = program.source().entry();
        let sources = program.source().table().clone();
        let generation = model.generation();
        rawr_resolve::steps::next("lower › schemas");
        let schemas = rawr_resolve::model::manifest(program);
        let mut callables = collect_callables(program);
        let (lowering, evidence) = lower(program, &model)?;
        rawr_resolve::steps::next("lower › callables");
        for closure in lowering.closures {
            insert_callable(
                &mut callables,
                closure.value.key().clone(),
                Callable {
                    source: closure.source,
                    value: closure.value,
                    arity: closure.arity,
                    this: None,
                    dispatch: Dispatch::Function(closure.dispatch),
                    signature: None,
                    locations: None,
                    helper: false,
                    asynchronous: false,
                },
            );
        }
        let helper_locations = retain_locations(&mut callables, &sources, lowering.locations);

        Ok((
            Self {
                origin,
                package,
                source,
                sources,
                generation,
                model,
                schemas,
                callables,
                host_dependencies: lowering.dependencies,
                runtime_requirements: lowering.runtime_requirements,
                projection_requirements: lowering.projection_requirements,
                helper_locations,
                ast: lowering.ast,
                #[cfg(feature = "rust-import")]
                kept: None,
            },
            evidence,
        ))
    }

    /// Return this executable's opaque generation identifier.
    #[must_use]
    pub const fn generation(&self) -> rawr_runtime::program::GenerationId {
        self.generation
    }

    pub(crate) const fn origin(&self) -> rawr_runtime::program::origin::Origin {
        self.origin
    }

    pub(crate) fn package(&self) -> &str {
        &self.package
    }

    pub(crate) const fn model(&self) -> &rawr_runtime::program::model::Model {
        &self.model
    }

    /// Return stable symbolic values for every callable declared by the program.
    pub fn items(&self) -> impl ExactSizeIterator<Item = &item::Value> {
        self.callables.values().map(|callable| &callable.value)
    }

    /// Return the number of stable nominal type definitions in this program.
    #[must_use]
    pub const fn type_count(&self) -> usize {
        self.schemas.len()
    }

    /// Return the stable nominal schema manifest sealed into this executable.
    #[must_use]
    pub const fn schemas(&self) -> &rawr_runtime::program::schema::Manifest {
        &self.schemas
    }

    /// Return the number of stable symbolic callable definitions.
    #[must_use]
    pub fn item_count(&self) -> usize {
        self.callables.len()
    }

    pub(crate) fn callable(&self, key: &item::Key) -> Option<&Callable> {
        self.callables.get(key)
    }

    pub(crate) const fn host_dependencies(&self) -> &[host::facade::Dependency] {
        &self.host_dependencies
    }

    pub(crate) const fn runtime_requirements(&self) -> &[host::runtime::Requirement] {
        &self.runtime_requirements
    }

    // A candidate is made only by a rust-import build.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) const fn projection_requirements(&self) -> &[host::projection::Site] {
        &self.projection_requirements
    }

    /// The body hash of the async function `key` names, lowered into a
    /// state machine: `None` for a function that never awaits, or one this
    /// program doesn't have.
    #[cfg(feature = "rust-import")]
    pub(crate) fn machine_body(&self, key: &item::Key) -> Option<u64> {
        let callable = self.callables.get(key)?;
        let Dispatch::Function(name) = &callable.dispatch else {
            return None;
        };
        self.ast.machine_body(name, callable.arity)
    }

    /// Whether the closure `step` names is written by an `async fn` or
    /// method of this program: its body, or an async block inside it.
    #[cfg(feature = "rust-import")]
    pub(crate) fn in_async_fn(&self, step: &item::Key) -> bool {
        self.callables
            .iter()
            .any(|(key, callable)| callable.asynchronous && key.writes(step))
    }

    /// Each of this program's functions lowered into a state machine, by
    /// its key, with the machine's body hash.
    #[cfg(feature = "rust-import")]
    pub(crate) fn machines(&self) -> impl Iterator<Item = (&item::Key, u64)> {
        self.callables
            .keys()
            .filter_map(|key| Some((key, self.machine_body(key)?)))
    }

    /// The keys of this program's `async fn`s and methods.
    #[cfg(feature = "rust-import")]
    pub(crate) fn asynchronous(&self) -> impl Iterator<Item = &item::Key> {
        self.callables
            .iter()
            .filter(|(_, callable)| callable.asynchronous)
            .map(|(key, _)| key)
    }

    pub(crate) fn related_callable(&self, key: &item::Key) -> Option<&Callable> {
        let mut candidates = self
            .callables
            .iter()
            .filter(|(candidate, _)| candidate.same_unowned_path(key));
        let first = candidates.next()?.1;
        candidates.next().is_none().then_some(first)
    }

    pub(crate) const fn ast(&self) -> &AST {
        &self.ast
    }

    /// The keys of the statics this program keeps a value of, as its reads
    /// name them (#2519): a generation that names a key goes on with the
    /// value an earlier one kept.
    #[cfg(feature = "rust-import")]
    pub(crate) fn kept_statics(&self) -> std::collections::BTreeSet<ImmutableString> {
        self.ast.kept_statics()
    }

    /// This program's [`AST`], which keeps the facade items it calls so
    /// its first evaluation binds them (D494 item 15).
    pub(crate) fn into_hosted_ast(self) -> AST {
        let mut ast = self.ast;
        if !self.host_dependencies.is_empty() {
            ast.set_host(rawr_runtime::program::hosted::Hosted::new(
                self.origin,
                self.host_dependencies,
                self.runtime_requirements,
                self.projection_requirements,
            ));
        }
        ast
    }

    /// This program's hosted [`AST`] and the typed signatures of its entry
    /// source's free functions, which typed handles check against (D514).
    pub(crate) fn into_hosted_parts(mut self) -> (AST, super::signatures::Signatures) {
        let mut signatures = super::signatures::Signatures::default();
        let entry = self.source;
        for callable in std::mem::take(&mut self.callables).into_values() {
            if callable.source == entry
                && let Dispatch::Function(_) = callable.dispatch
                && let Some(signature) = callable.signature
            {
                signatures.insert(signature);
            }
        }
        (self.into_hosted_ast(), signatures)
    }

    /// This program's [`AST`] and the [`Positions`] of its entry source.
    pub fn into_ast_with_positions(self) -> (AST, Positions) {
        let positions = self.positions();
        (self.into_hosted_ast(), positions)
    }

    /// This program, compiled from one file whose inline modules are its
    /// other sources, as the single-file compiler gives it: each source's
    /// evidence is the entry's, since an inline module keeps the file's
    /// positions, and each of the root's free functions is callable by its
    /// own name.
    pub(crate) fn into_one_file(mut self) -> Self {
        let entry = self.sources.key(self.source.index());
        for locations in self
            .callables
            .values_mut()
            .filter_map(|callable| callable.locations.as_mut())
        {
            locations.source = entry;
        }
        let helpers = std::mem::take(&mut self.helper_locations)
            .into_values()
            .flat_map(Vec::from)
            .collect::<Box<[_]>>();
        if !helpers.is_empty() {
            self.helper_locations.insert(entry, helpers);
        }
        for (key, callable) in &self.callables {
            if callable.source == self.source
                && key.modules().is_empty()
                && let Dispatch::Function(name) = &callable.dispatch
                && callable.signature.is_some()
            {
                self.ast.alias_script_function(name, key.name());
            }
        }
        self
    }

    /// This program's entry source and the [`Positions`] of every source,
    /// for a debugger to place the program's steps.
    #[cfg(all(feature = "debugging", feature = "rust-import"))]
    pub fn located(&self) -> Option<crate::inspect::Located> {
        let entry = self.sources.key(self.source.index());
        let entry = self.sources.resolve(entry).ok()?.clone();
        Some(crate::inspect::Located::new(entry, self.positions()))
    }

    /// The [`Positions`] of this program's entry source, with each other
    /// source's own.
    pub(crate) fn positions(&self) -> Positions {
        let entry = self.sources.key(self.source.index());
        let mut keys: Vec<_> = self
            .callables
            .values()
            .filter_map(|callable| callable.locations.as_ref())
            .map(|locations| locations.source)
            .chain(self.helper_locations.keys().copied())
            .filter(|key| *key != entry)
            .collect();
        keys.sort_unstable();
        keys.dedup();
        let others = keys
            .into_iter()
            .filter_map(|key| {
                let source = self.sources.resolve(key).ok()?.clone();
                Some((source, self.source_positions(key, Box::default())))
            })
            .collect();
        self.source_positions(entry, others)
    }

    /// The [`Positions`] of the source `key`.
    fn source_positions(
        &self,
        key: rawr_runtime::program::source::Key,
        others: Box<[(rawr_runtime::diagnostic::Source, Positions)]>,
    ) -> Positions {
        let callables = self
            .callables
            .values()
            .filter_map(|callable| callable.locations.as_ref())
            .filter(|locations| locations.source == key)
            .flat_map(|locations| locations.entries.iter().copied())
            .collect();
        let helpers = self.helper_locations.get(&key).cloned().unwrap_or_default();
        Positions {
            callables,
            helpers,
            others,
        }
    }

    /// What keeps the imported support it was lowered with alive, which
    /// that support's completion must name.
    #[cfg(feature = "rust-import")]
    pub(crate) fn kept(&self) -> Option<&rawr_runtime::keep::Keep> {
        self.kept.as_ref()
    }
}

impl Callable {
    pub(crate) const fn value(&self) -> &item::Value {
        &self.value
    }

    pub(crate) const fn arity(&self) -> usize {
        self.arity
    }

    pub(crate) const fn this(&self) -> Option<usize> {
        self.this
    }

    pub(crate) const fn dispatch(&self) -> &Dispatch {
        &self.dispatch
    }
}

fn collect_callables(program: &rawr_resolve::Program) -> BTreeMap<item::Key, Callable> {
    let definitions: BTreeMap<_, _> = program
        .types()
        .iter()
        .map(|definition| (definition.id(), definition))
        .collect();
    let mut callables = BTreeMap::new();

    for shell in program.items() {
        match &shell.kind {
            rawr_resolve::item::Kind::Function(function) => {
                let key = shell
                    .key
                    .clone()
                    .expect("resolved top-level functions retain their stable item key");
                let value = item::Value::new(
                    key.clone(),
                    item::Kind::Function,
                    None,
                    None,
                    signature::Fingerprint::function(
                        false,
                        None,
                        function.parameters.iter().map(|parameter| &parameter.ty),
                        function.output.as_ref(),
                    ),
                    capability::Fingerprint::default(),
                );
                insert_callable(
                    &mut callables,
                    key.clone(),
                    Callable {
                        source: shell.source,
                        value,
                        arity: function.parameters.len(),
                        this: rawr_lower::this_parameter(function),
                        dispatch: Dispatch::Function(if program.source().is_aggregate() {
                            rawr_runtime::naming::private_function_name(&key)
                        } else {
                            function.name.text.clone()
                        }),
                        signature: Some(super::signatures::Signature::from_resolved(function)),
                        locations: None,
                        helper: false,
                        asynchronous: function.body.asynchronous,
                    },
                );
            }
            rawr_resolve::item::Kind::Enum(item) => {
                let definition = definitions[&item.definition];
                let owner = type_def::Identity::Script(definition.key().clone());
                let capabilities = definition.capabilities().fingerprint();

                for variant in &item.variants {
                    let key = item::Key::associated(
                        definition.key(),
                        variant.name.text.clone(),
                        item::Kind::VariantConstructor,
                    );
                    let value = item::Value::new(
                        key.clone(),
                        item::Kind::VariantConstructor,
                        Some(owner.clone()),
                        None,
                        signature::Fingerprint::variant(&variant.payload, owner.clone()),
                        capabilities.clone(),
                    );
                    insert_callable(
                        &mut callables,
                        key,
                        Callable {
                            source: shell.source,
                            value,
                            arity: variant.payload.len(),
                            this: None,
                            dispatch: Dispatch::Variant {
                                identity: owner.clone(),
                                schema: definition.schema().clone(),
                                variant: rawr_runtime::types::nominal::variant::Id::from_name(
                                    &variant.name,
                                ),
                            },
                            signature: None,
                            locations: None,
                            helper: false,
                            asynchronous: false,
                        },
                    );
                }
            }
            rawr_resolve::item::Kind::Use(_)
            | rawr_resolve::item::Kind::Struct(_)
            | rawr_resolve::item::Kind::Impl(_)
            | rawr_resolve::item::Kind::Trait(_) => {}
        }
    }

    for definition in program.methods() {
        let owner = definition.owner_identity().clone();
        let kind = if definition.receiver().is_some() {
            item::Kind::Method
        } else {
            item::Kind::AssociatedFunction
        };
        let capabilities = definitions[&definition.owner()]
            .capabilities()
            .fingerprint();
        let value = item::Value::new(
            definition.key().clone(),
            kind,
            Some(owner),
            definition.receiver(),
            definition.fingerprint().clone(),
            capabilities,
        );
        insert_callable(
            &mut callables,
            definition.key().clone(),
            Callable {
                source: definition.source(),
                value,
                arity: definition.parameters().len() + usize::from(definition.receiver().is_some()),
                this: None,
                dispatch: Dispatch::Method(definition.symbol()),
                signature: None,
                locations: None,
                helper: false,
                asynchronous: definition.asynchronous(),
            },
        );
    }

    // A trait impl's function for a crate's type, as `from` of `impl
    // From<Shade> for iced::Color`: native code calls it through a runner's
    // impl, as it calls a script type's (D594).
    for definition in program.builtin_methods() {
        if definition.trait_name().is_none() || definitions.contains_key(&definition.owner()) {
            continue;
        }
        let kind = if definition.receiver().is_some() {
            item::Kind::Method
        } else {
            item::Kind::AssociatedFunction
        };
        let value = item::Value::new(
            definition.key().clone(),
            kind,
            Some(definition.owner_identity().clone()),
            definition.receiver(),
            definition.fingerprint().clone(),
            rawr_runtime::capability::Set::new().fingerprint(),
        );
        insert_callable(
            &mut callables,
            definition.key().clone(),
            Callable {
                source: definition.source(),
                value,
                arity: definition.parameters().len() + usize::from(definition.receiver().is_some()),
                this: None,
                dispatch: Dispatch::Method(definition.symbol()),
                signature: None,
                locations: None,
                helper: true,
                asynchronous: definition.asynchronous(),
            },
        );
    }

    callables
}

/// Attach each callable's source evidence to it; return the evidence of
/// compiled functions that are not callables, by source.
fn retain_locations(
    callables: &mut BTreeMap<item::Key, Callable>,
    sources: &rawr_runtime::program::source::Table,
    locations: Box<[rawr_lower::Location]>,
) -> BTreeMap<rawr_runtime::program::source::Key, Box<[Location]>> {
    let mut grouped: BTreeMap<item::Key, (rawr_runtime::program::source::Id, Vec<Location>)> =
        BTreeMap::new();
    let mut helpers: BTreeMap<rawr_runtime::program::source::Key, Vec<Location>> = BTreeMap::new();
    for location in locations {
        let Some((key, callable)) = location
            .callable
            .as_ref()
            .and_then(|key| Some((key.clone(), callables.get(key)?)))
        else {
            helpers
                .entry(sources.key(location.source.index()))
                .or_default()
                .push(Location {
                    generated: location.generated,
                    original: location.original,
                    nesting: location.nesting,
                    written: location.written,
                });
            continue;
        };
        if callable.source != location.source {
            continue;
        }
        if callable.helper {
            helpers
                .entry(sources.key(location.source.index()))
                .or_default()
                .push(Location {
                    generated: location.generated,
                    original: location.original,
                    nesting: location.nesting,
                    written: location.written,
                });
        }
        grouped
            .entry(key)
            .or_insert_with(|| (location.source, Vec::new()))
            .1
            .push(Location {
                generated: location.generated,
                original: location.original,
                nesting: location.nesting,
                written: location.written,
            });
    }
    for (key, (source, entries)) in grouped {
        if let Some(callable) = callables.get_mut(&key) {
            callable.locations = Some(Locations {
                source: sources.key(source.index()),
                entries: entries.into_boxed_slice(),
            });
        }
    }
    helpers
        .into_iter()
        .map(|(source, entries)| (source, entries.into_boxed_slice()))
        .collect()
}

fn span_width(span: rawr_runtime::Span) -> (usize, usize) {
    (
        span.end()
            .line()
            .unwrap_or(usize::MAX)
            .saturating_sub(span.start().line().unwrap_or(0)),
        span.end()
            .position()
            .unwrap_or(usize::MAX)
            .saturating_sub(span.start().position().unwrap_or(0)),
    )
}

fn deepest_position(error: &rawr_runtime::EvalAltResult) -> rawr_runtime::Position {
    match error {
        rawr_runtime::EvalAltResult::ErrorInFunctionCall(.., inner, outer)
        | rawr_runtime::EvalAltResult::ErrorInModule(.., inner, outer) => {
            deepest_position(inner).or_else(*outer)
        }
        leaf => leaf.position(),
    }
}

fn insert_callable(
    callables: &mut BTreeMap<item::Key, Callable>,
    key: item::Key,
    callable: Callable,
) {
    assert!(
        callables.insert(key, callable).is_none(),
        "resolved stable callable keys are unique"
    );
}
