//! Demand reads at the runner's fixed arguments (decision 3, #2698). An
//! opened module's generic impl or function whose parameters the runner's
//! fixed arguments settle runs from source at those types once a program
//! reaches it, as iced's `Container` does at `crate::Message`, iced's
//! `Theme` and its renderer. The runner must already hold each native call
//! such a body makes, or a save that first builds a container rebuilds
//! it. So each such body is read at those types for its native uses alone:
//! the impls of a crate trait a settled use fits (`exact.rs::seed_demand`),
//! an inherent impl at its type's declared defaults, and each template one
//! of those reads calls at settled types, in turn. A parameter the fixed
//! arguments leave open, as the content `W` of `Container`, stays the
//! body's own, read through its bound, and a statement that can't be
//! settled is dropped (`statement.rs::tolerant`). Each defined item at one
//! set of types is read once (`Done`). Nothing a demand read makes is a
//! program item, instance or check: its settled native uses join the
//! runner's (`Instances::ahead`), and its exact native instances are bound
//! as the program's check binds them.

use super::imported::{
    instance_bounds, into_conversions, named_type, substitute_parameters, take_impl_uses,
    take_instance_calls,
};
use super::instances::Instances;
use super::kept;
use super::models::Models;
use super::ty::{Spelling, Ty};
use super::{body_source, source_span, ImportedContext, ImportedUse, Parser};
use rawr_resolve::method;
use rawr_resolve::{item, Program};
use rawr_runtime::resolved;
use rawr_runtime::{Engine, ImmutableString, Span};
use sha2::{Digest as _, Sha256};
use std::collections::{BTreeMap, BTreeSet};

/// A script impl of a crate trait that a settled use of the trait fits,
/// by its methods' keys, never its place in the program, so a reading
/// kept while a module opened before the impl's keeps naming it (D1167.4),
/// with the impl's parameters the use fixes.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize)]
pub(super) struct Seed {
    pub(super) methods: Box<[rawr_runtime::item::Key]>,
    pub(super) fixed: Vec<(ImmutableString, Ty)>,
}

/// A binding a demand read asks for (`Parser::demand_bound`), each type
/// written by what it is (`Spelling::Identity`), so two modules'
/// `Message`s are two bindings and one type reached by two paths is one.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize)]
pub(super) enum Asked {
    /// Every native impl of the crate trait `identity` at the trait
    /// arguments `arguments` (`exact.rs::bind_trait_cell`).
    Trait {
        identity: [u8; 32],
        arguments: Box<[ImmutableString]>,
    },
    /// The trait's member `member` called through a bound at `arguments`,
    /// with the call's other types by their parameters' names
    /// (`exact.rs::bind_through_bound`), which each binding reads.
    Through {
        identity: [u8; 32],
        member: ImmutableString,
        arguments: Box<[ImmutableString]>,
        types: Box<[(ImmutableString, ImmutableString)]>,
    },
    /// The inherent members of the crate type `definition` at the type
    /// `ty` (`exact.rs::bind_inherent_members`).
    Inherent {
        definition: [u8; 32],
        ty: ImmutableString,
    },
}

/// The bindings one demand read asked for: each is bound once in the read.
pub(super) type Bound = BTreeSet<Asked>;

/// The instances one read looked up, each by its template and its types'
/// names (`Parser::bound_instances`): a kept demand read is valid while
/// each is as it was, found or not, whatever instances its templates gain
/// at other types (D1166.3).
pub(super) type BoundInstances = BTreeSet<(rawr_runtime::item::Key, Box<[ImmutableString]>)>;

/// The templates read for demand, each once.
pub(super) type Done = super::instances::Demanded;

/// The native uses the demand reads `seeds` and the opened inherent impls
/// at their types' defaults reach, each template read once at one set of
/// types, whatever `done` already holds left out.
pub(super) fn read(
    engine: &Engine,
    (program, instances, models): (&Program, &Instances, &Models),
    allocation: &mut dyn rawr_runtime::host::ImportAllocation,
    mut readings: Option<&mut kept::Readings<'_>>,
    seeds: &[Seed],
    done: &mut Done,
) -> Vec<ImportedUse> {
    let mut pending = Vec::new();
    for seed in seeds.iter().chain(defaulted(program).iter()) {
        pending.extend(
            seed.methods
                .iter()
                .filter(|method| instances.templates.contains_key(*method))
                .map(|method| (method.clone(), seed.fixed.clone())),
        );
    }
    let templates = defaulted_templates(program, instances);
    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
        eprintln!(
            "rawr: {} crate templates are read for demand at their defaulted positions",
            templates.len()
        );
    }
    pending.extend(templates);
    // Only an opened module's impls are seeds; the templates their bodies
    // call are read whoever declares them.
    pending.retain(|(template, _)| opened(template));
    let mut demanded = Uses::default();
    // The trait instances' cells the pass replayed, each once (D1166.1).
    let mut given = BTreeSet::new();
    let marks = marks(models);
    let templates = Templates::new(program, instances);
    while let Some((key, fixed)) = pending.pop() {
        let names = fixed
            .iter()
            .map(|(name, ty)| (name.clone(), ty.spelled(models, Spelling::Identity)))
            .collect::<Box<[_]>>();
        if !done.insert((key.clone(), names.clone())) {
            continue;
        }
        let Some(template) = templates.get(&key) else {
            continue;
        };
        let node = Node::new((instances, models), &key, &fixed, &names, marks);
        let read = |allocation: &mut dyn rawr_runtime::host::ImportAllocation,
                    reads: &mut Vec<kept::Read>| {
            read_one(
                engine,
                (program, instances, models),
                (allocation, reads),
                (&templates, &key),
                &fixed,
            )
        };
        let reading = kept::Reading {
            program,
            source: template.source(),
            key: &key,
            body: Some(template.body()),
            purpose: kept::Purpose::Demand(&node),
        };
        let found = match readings.as_deref_mut() {
            Some(readings) => readings.read(reading, models, allocation, read),
            None => read(allocation, &mut Vec::new()),
        };
        // A read the allocation stopped gives nothing, as one that fails to
        // parse does: the program's own check reports what ran out.
        let Some(read) = found.ok().and_then(|found| found.demand) else {
            continue;
        };
        demanded.extend(read.uses);
        for cell in &read.cells {
            if given.insert(cell.key().clone()) {
                let mut uses = Vec::new();
                cell.replay(&mut uses, template.source());
                demanded.extend(uses.into_iter().filter(super::collect::demanded));
            }
        }
        pending.extend(read.next);
    }
    demanded.uses
}

/// A template a demand read reads: a method, or a function item.
#[derive(Clone, Copy)]
enum Template<'p> {
    Method(&'p method::Definition),
    Function(&'p item::Shell, &'p item::Function),
}

impl<'p> Template<'p> {
    fn source(self) -> rawr_runtime::program::source::Id {
        match self {
            Self::Method(definition) => definition.source(),
            Self::Function(shell, _) => shell.source,
        }
    }

    /// Its body, which a demand read of a function of a crate-source
    /// module is keyed by (`kept::Pass::stamp`).
    const fn body(self) -> super::entry::Body<'p> {
        match self {
            Self::Method(definition) => super::entry::Body::Method(definition),
            Self::Function(shell, definition) => super::entry::Body::Function(shell, definition),
        }
    }

    fn generics(&self) -> &[item::Generic] {
        match self {
            Self::Method(definition) => definition.generics(),
            Self::Function(_, definition) => &definition.generics,
        }
    }
}

/// The program's templates by their keys, found in one walk of it per
/// pass (D1166.4): a read looks up each template it calls, rather than
/// walking the program for it.
pub(super) struct Templates<'p>(BTreeMap<&'p rawr_runtime::item::Key, Template<'p>>);

impl<'p> Templates<'p> {
    pub(super) fn new(program: &'p Program, instances: &Instances) -> Self {
        let templates = &instances.templates;
        let mut by = BTreeMap::new();
        // A method's key is its own before a function's of the same key.
        for definition in program
            .methods()
            .iter()
            .chain(program.builtin_methods().iter())
        {
            if templates.contains_key(definition.key()) {
                by.entry(definition.key())
                    .or_insert(Template::Method(definition));
            }
        }
        for shell in program.items().iter() {
            if let (item::Kind::Function(definition), Some(key)) = (&shell.kind, &shell.key)
                && templates.contains_key(key)
            {
                by.entry(key)
                    .or_insert(Template::Function(shell, definition));
            }
        }
        Self(by)
    }

    /// The template `key`.
    fn get(&self, key: &rawr_runtime::item::Key) -> Option<Template<'p>> {
        self.0.get(key).copied()
    }

    /// The names of the generic parameters of the template `key`, in order.
    fn generics(&self, key: &rawr_runtime::item::Key) -> Option<Vec<ImmutableString>> {
        let names = self
            .get(key)?
            .generics()
            .iter()
            .map(|generic| generic.name.text.clone())
            .collect();
        Some(names)
    }
}

/// A demand read's node: a template at fixed types, kept across saves
/// (D1166.3). Its key is the template's and its fixed types' identities;
/// what else it reads makes it valid.
pub(super) struct Node {
    /// Each fixed parameter's name and its type's identity.
    types: [u8; 32],
    /// The program's marks, which the trait cells the read binds read.
    marks: [u8; 32],
    /// The template's selections, which the read reads.
    selections: [u8; 32],
    /// The names of the program's types among the fixed types, whose
    /// declarations and impls the read reads though the template's text
    /// never names them (D1166.3).
    declaring: Box<[ImmutableString]>,
}

impl Node {
    pub(super) fn new(
        (instances, models): (&Instances, &Models),
        key: &rawr_runtime::item::Key,
        fixed: &[(ImmutableString, Ty)],
        names: &[(ImmutableString, ImmutableString)],
        marks: [u8; 32],
    ) -> Self {
        let mut types = Sha256::new();
        types.update(format!("{names:?}"));
        let mut selections = Sha256::new();
        selections.update(format!("{:?}", instances.selections.get(key)));
        let found = std::cell::RefCell::new(BTreeSet::new());
        for (_, ty) in fixed {
            super::ty::contains(ty, &|ty| {
                if let Ty::Script(id, _) = ty
                    && let Some(nominal) = models.by_definition.get(id)
                {
                    found
                        .borrow_mut()
                        .insert(ImmutableString::from(nominal.name()));
                }
                false
            });
        }
        Self {
            types: types.finalize().into(),
            marks,
            selections: selections.finalize().into(),
            declaring: found.into_inner().into_iter().collect(),
        }
    }

    pub(super) fn types(&self) -> [u8; 32] {
        self.types
    }

    /// What the read reads besides its template's text and its fixed
    /// types' declarations, each by what it is (D1167.1).
    pub(super) fn reads(&self) -> super::parts::Parts {
        super::parts::Parts::new()
            .with(super::parts::Input::Marks, self.marks)
            .with(super::parts::Input::Selections, self.selections)
    }

    pub(super) fn declaring(&self) -> &[ImmutableString] {
        &self.declaring
    }
}

/// The digest of the crate types the program marks, which it holds as its
/// mirrors: a trait instance's cell is bound against them.
fn marks(models: &Models) -> [u8; 32] {
    let mut digest = Sha256::new();
    digest.update(format!("{:?}", models.mirrors));
    digest.finalize().into()
}

/// The native uses a pass of demand reads found, each once whichever
/// reads found it: the first read's, at its place.
#[derive(Default)]
struct Uses {
    uses: Vec<ImportedUse>,
    /// Each of `uses` with no place.
    seen: BTreeSet<ImportedUse>,
}

impl Uses {
    fn extend(&mut self, uses: impl IntoIterator<Item = ImportedUse>) {
        for using in uses {
            let mut bare = using.clone();
            bare.source = rawr_runtime::program::source::Id::ROOT;
            bare.span = Span::NONE;
            if self.seen.insert(bare) {
                self.uses.push(using);
            }
        }
    }
}

/// What one demand read found, read from an empty set of bindings
/// (D1166.1): its settled native uses, the trait instances' cells it
/// binds, each where it first asks for it, and each template it reaches
/// at the types it settles, by the template's key.
#[derive(Clone, serde::Deserialize, serde::Serialize)]
pub(super) struct Read {
    uses: Vec<ImportedUse>,
    cells: Vec<super::exact::Given>,
    next: Vec<(rawr_runtime::item::Key, Vec<(ImmutableString, Ty)>)>,
}

impl Read {
    /// Its settled native uses, whose sources a kept read's reuse rewrites
    /// (`rebase::Rebased`).
    pub(super) fn uses_mut(&mut self) -> &mut Vec<ImportedUse> {
        &mut self.uses
    }

    /// Its settled native uses.
    pub(super) fn uses(&self) -> &[ImportedUse] {
        &self.uses
    }

    /// The types it settles the templates it reaches at.
    pub(super) fn types(&self) -> impl Iterator<Item = &Ty> {
        self.next
            .iter()
            .flat_map(|(_, fixed)| fixed.iter().map(|(_, ty)| ty))
    }
}

/// Each template `calls` and the script impls `impl_uses` reach, at the
/// types they settle: a script impl by its functions' keys, never its
/// place in the program.
fn next(
    (program, instances, models): (&Program, &Instances, &Models),
    templates: &Templates<'_>,
    calls: Vec<(rawr_runtime::item::Key, Vec<Ty>, Span)>,
    impl_uses: Vec<super::imported::ImplUse>,
) -> Vec<(rawr_runtime::item::Key, Vec<(ImmutableString, Ty)>)> {
    let mut next = Vec::new();
    for (called, types, _) in calls {
        let Some(generics) = templates.generics(&called) else {
            continue;
        };
        let fixed = generics
            .iter()
            .zip(&types)
            .filter(|(_, ty)| settled(ty, models))
            .map(|(name, ty)| (name.clone(), ty.clone()))
            .collect::<Vec<_>>();
        if !fixed.is_empty() {
            next.push((called, fixed));
        }
    }
    for (index, types, _) in impl_uses {
        let fixed = types
            .into_iter()
            .filter(|(_, ty)| settled(ty, models))
            .collect::<Vec<_>>();
        if !fixed.is_empty() {
            impl_templates((program, instances), index, &fixed, &mut next);
        }
    }
    next
}

/// Each template among the functions of the impl item `index`, at `fixed`.
fn impl_templates(
    (program, instances): (&Program, &Instances),
    index: usize,
    fixed: &[(ImmutableString, Ty)],
    pending: &mut Vec<(rawr_runtime::item::Key, Vec<(ImmutableString, Ty)>)>,
) {
    let Some(item::Kind::Impl(implementation)) =
        program.items().get(index).map(|shell| &shell.kind)
    else {
        return;
    };
    for function in implementation.functions.iter() {
        if let item::Lowering::NominalMethod(id) = function.body.lowering
            && let Some(definition) = program.methods().get(id.index())
            && instances.templates.contains_key(definition.key())
        {
            pending.push((definition.key().clone(), fixed.to_vec()));
        }
    }
}

/// The keys of the methods of `implementation`, one of `program`'s
/// impls (`Seed::methods`).
pub(super) fn impl_methods(
    program: &Program,
    implementation: &item::Impl,
) -> Box<[rawr_runtime::item::Key]> {
    implementation
        .functions
        .iter()
        .filter_map(|function| match function.body.lowering {
            item::Lowering::NominalMethod(id) => program.methods().get(id.index()),
            _ => None,
        })
        .map(|definition| definition.key().clone())
        .collect()
}

/// Each inherent impl of an opened module's generic type whose header
/// writes a parameter where the type declares a default, with that
/// parameter at the default, as `Theme` of iced's `impl<'a, W, Theme>
/// Container<'a, W, Theme>` is `crate::Theme`: the runner's fixed argument
/// there.
fn defaulted(program: &Program) -> Vec<Seed> {
    let declared = struct_generics(program);
    let mut seeds = Vec::new();
    for shell in program.items().iter() {
        let item::Kind::Impl(implementation) = &shell.kind else {
            continue;
        };
        // A generic type's own impl, or the trait an opened module holds a
        // concrete type's generic inherent methods in.
        let inherent = match &implementation.trait_ {
            None => true,
            Some(item::TraitImpl::User { name, .. }) => {
                rawr_runtime::naming::is_inherent(&name.text)
            }
            Some(item::TraitImpl::Native { .. }) => false,
        };
        if !inherent {
            continue;
        }
        let resolved::Type::Path(resolved::Path {
            target: resolved::Target::Script { definition, .. },
            arguments,
            ..
        }) = &implementation.owner
        else {
            continue;
        };
        let Some(declared) = declared.get(definition) else {
            continue;
        };
        let written = arguments.iter().filter_map(|argument| match argument {
            resolved::Argument::Type(ty) => Some(ty),
            resolved::Argument::Lifetime(_) => None,
        });
        let fixed = declared
            .iter()
            .zip(written)
            .filter_map(|(generic, written)| {
                let default = generic.default.as_ref()?;
                let resolved::Type::Path(resolved::Path {
                    name,
                    target: resolved::Target::Parameter,
                    arguments,
                    ..
                }) = written
                else {
                    return None;
                };
                (arguments.is_empty() && !super::mentions_parameter(default))
                    .then(|| (name.clone(), Ty::from_resolved(default)))
            })
            .collect::<Vec<_>>();
        if !fixed.is_empty() {
            seeds.push(Seed {
                methods: impl_methods(program, implementation),
                fixed,
            });
        }
    }
    seeds
}

/// Each template of an opened module whose signature writes a parameter
/// at a defaulted position, at its fixed arguments (D1121.8 (a′)): a
/// parameter takes the default of each position it fills, read through the
/// alias that declares it there (`item::Generic::position_defaults`) or
/// from the struct that does, once the parameters that default names are
/// fixed. Positions that disagree leave it open, and so does none: an open
/// parameter is read through its bounds, as the runner's stand-in for it
/// is. Each template is one instance, which its read keeps
/// failure-tolerant (`statement.rs::tolerant`).
/// The generics each of `program`'s structs declares, by its definition:
/// one walk of the program, where each impl or signature looks its struct
/// up. The first struct of a definition is its own.
fn struct_generics(program: &Program) -> BTreeMap<rawr_runtime::type_def::Id, &[item::Generic]> {
    let mut declared = BTreeMap::new();
    for shell in program.items().iter() {
        if let item::Kind::Struct(struct_) = &shell.kind {
            declared
                .entry(struct_.definition)
                .or_insert(&struct_.generics[..]);
        }
    }
    declared
}

fn defaulted_templates(
    program: &Program,
    instances: &Instances,
) -> Vec<(rawr_runtime::item::Key, Vec<(ImmutableString, Ty)>)> {
    let declared = struct_generics(program);
    let functions = program
        .items()
        .iter()
        .filter_map(|shell| match &shell.kind {
            item::Kind::Function(definition) => Some((
                shell.key.as_ref()?,
                &definition.generics[..],
                definition
                    .parameters
                    .iter()
                    .map(|parameter| &parameter.ty)
                    .chain(definition.output.as_ref())
                    .collect::<Vec<_>>(),
            )),
            _ => None,
        });
    let methods = program.methods().iter().map(|definition| {
        (
            definition.key(),
            definition.generics(),
            definition
                .parameters()
                .iter()
                .map(|parameter| &parameter.ty)
                .chain(std::iter::once(definition.output()))
                .collect::<Vec<_>>(),
        )
    });
    let mut templates = Vec::new();
    for (key, generics, signature) in functions.chain(methods) {
        if generics.is_empty() || !opened(key) || !instances.templates.contains_key(key) {
            continue;
        }
        let mut candidates = generics
            .iter()
            .map(|generic| {
                (
                    generic.name.text.clone(),
                    generic.position_defaults.to_vec(),
                )
            })
            .collect::<BTreeMap<_, _>>();
        for ty in signature {
            struct_position_defaults(ty, &declared, &mut candidates);
        }
        let fixed = fixed_defaults(&candidates);
        if !fixed.is_empty() {
            templates.push((key.clone(), fixed));
        }
    }
    templates
}

/// Each parameter `ty` writes bare at a position whose struct declares a
/// default there, with that default added to its `candidates`, as `Theme`
/// of `-> Button<'a, Message, Theme>` takes `Button`'s `Theme =
/// crate::Theme`.
fn struct_position_defaults(
    ty: &resolved::Type,
    declared: &BTreeMap<rawr_runtime::type_def::Id, &[item::Generic]>,
    candidates: &mut BTreeMap<ImmutableString, Vec<resolved::Type>>,
) {
    let path = match ty {
        resolved::Type::Unit(_) => return,
        resolved::Type::Tuple { members, .. } => {
            for member in members.iter() {
                struct_position_defaults(member, declared, candidates);
            }
            return;
        }
        resolved::Type::Reference { target, .. } => {
            return struct_position_defaults(target, declared, candidates);
        }
        resolved::Type::Path(path) => path,
    };
    let written = path
        .arguments
        .iter()
        .filter_map(|argument| match argument {
            resolved::Argument::Type(ty) => Some(ty),
            resolved::Argument::Lifetime(_) => None,
        })
        .collect::<Vec<_>>();
    for argument in &written {
        struct_position_defaults(argument, declared, candidates);
    }
    let resolved::Target::Script { definition, .. } = &path.target else {
        return;
    };
    let Some(generics) = declared.get(definition) else {
        return;
    };
    let named = generics
        .iter()
        .zip(&written)
        .map(|(generic, ty)| (generic.name.text.clone(), (*ty).clone()))
        .collect::<Vec<_>>();
    for (generic, argument) in generics.iter().zip(&written) {
        let (Some(default), resolved::Type::Path(argument)) = (&generic.default, argument) else {
            continue;
        };
        if argument.target != resolved::Target::Parameter || !argument.arguments.is_empty() {
            continue;
        }
        if let Some(found) = candidates.get_mut(&argument.name) {
            found.push(substitute_parameters(default, &named));
        }
    }
}

/// The parameters `candidates` fix: each whose candidate defaults agree
/// once the parameters they name are fixed, in turn, as long as one more
/// is.
fn fixed_defaults(
    candidates: &BTreeMap<ImmutableString, Vec<resolved::Type>>,
) -> Vec<(ImmutableString, Ty)> {
    let mut fixed = Vec::<(ImmutableString, resolved::Type)>::new();
    loop {
        let mut grew = false;
        for (name, defaults) in candidates {
            if defaults.is_empty() || fixed.iter().any(|(done, _)| done == name) {
                continue;
            }
            let at = defaults
                .iter()
                .map(|default| substitute_parameters(default, &fixed))
                .collect::<Vec<_>>();
            if at.iter().any(super::mentions_parameter) {
                continue;
            }
            let first = Ty::from_resolved(&at[0]);
            if at[1..]
                .iter()
                .all(|other| Ty::from_resolved(other) == first)
            {
                fixed.push((name.clone(), at[0].clone()));
                grew = true;
            }
        }
        if !grew {
            break;
        }
    }
    fixed
        .into_iter()
        .map(|(name, ty)| (name, Ty::from_resolved(&ty)))
        .collect()
}

/// Whether `key` is an item of an opened module's program module.
fn opened(key: &rawr_runtime::item::Key) -> bool {
    key.modules()
        .first()
        .is_some_and(|module| rawr_runtime::naming::is_name(module))
}

/// Whether `ty` is settled and a signature can name it.
fn settled(ty: &Ty, models: &Models) -> bool {
    !super::ty::contains_inference(ty)
        && !super::ty::reaches_param(ty)
        && named_type(ty, models, Span::NONE).is_some()
}

/// A demand read's param-env: the crate-trait bounds `generics` declare,
/// each fixed parameter's at its type and each other's on the parameter
/// itself, both at the types `substituted` gives, as `W: Widget<Message,
/// Theme, Renderer>` of `Container`'s impl fixes the trait's arguments of
/// a call on its content to the runner's.
fn param_env(
    generics: &[item::Generic],
    substituted: &[(ImmutableString, resolved::Type)],
) -> Box<[(resolved::Type, resolved::Type)]> {
    let fixed = instance_bounds(generics, substituted);
    let kept = kept_generics(generics, substituted);
    let open = kept.iter().flat_map(|generic| {
        let parameter = resolved::Type::Path(resolved::Path {
            name: generic.name.text.clone(),
            target: resolved::Target::Parameter,
            arguments: Box::default(),
            span: Span::NONE,
        });
        generic
            .crate_bounds
            .iter()
            .map(move |bound| (parameter.clone(), bound.clone()))
    });
    fixed.iter().cloned().chain(open).collect()
}

/// `generics` past those `substituted` fixes, their bounds at its types.
fn kept_generics(
    generics: &[item::Generic],
    substituted: &[(ImmutableString, resolved::Type)],
) -> Box<[item::Generic]> {
    let at = |ty: &resolved::Type| substitute_parameters(ty, substituted);
    generics
        .iter()
        .filter(|generic| {
            !substituted
                .iter()
                .any(|(name, _)| *name == generic.name.text)
        })
        .map(|generic| {
            let mut kept = generic.clone();
            kept.crate_bounds = kept.crate_bounds.iter().map(at).collect();
            kept.projections = kept
                .projections
                .iter()
                .map(|(bound, name, ty)| (bound.clone(), name.clone(), at(ty)))
                .collect();
            for (_, arguments) in kept.trait_arguments.iter_mut() {
                *arguments = arguments.iter().map(at).collect();
            }
            kept.default = kept.default.as_ref().map(at);
            kept.fixed = kept.fixed.as_ref().map(at);
            kept
        })
        .collect()
}

/// The demand read of the template `key` among `templates`, with
/// the parameters `fixed` gives at their types: an empty read when it
/// can't be read, and the allocation's failure when that stopped it.
fn read_one(
    engine: &Engine,
    (program, instances, models): (&Program, &Instances, &Models),
    (allocation, reads): (
        &mut dyn rawr_runtime::host::ImportAllocation,
        &mut Vec<kept::Read>,
    ),
    (templates, key): (&Templates<'_>, &rawr_runtime::item::Key),
    fixed: &[(ImmutableString, Ty)],
) -> Result<kept::Found, rawr_import_vocabulary::Error> {
    let Some(template) = templates.get(key) else {
        return Ok(kept::Found::default());
    };
    let Some(substituted) = fixed
        .iter()
        .map(|(name, ty)| Some((name.clone(), named_type(ty, models, Span::NONE)?)))
        .collect::<Option<Box<[_]>>>()
    else {
        return Ok(kept::Found::default());
    };
    let renamed = key.renamed(format!("{}#demand", key.name()).into());
    let mut uses = Vec::new();
    let mut dependencies = BTreeSet::new();
    let mut failure = None;
    // This round's generic reads, which the round's models predate.
    let selections = instances.selections.get(key).cloned();
    let setup =
        |parser: &mut Parser<'_>, generics: &[item::Generic], parameters: &[item::Parameter]| {
            parser.symbolic_only = true;
            parser.collecting_instances = true;
            parser.selecting = true;
            parser.demand = Some(param_env(generics, &substituted));
            for (name, ty) in fixed {
                parser.trait_parameters.insert(name.clone(), ty.clone());
            }
            if let Some(selections) = &selections {
                parser.spliced_traits.extend(selections.iter().cloned());
            }
            parser.instance_conversions = into_conversions(parameters, generics, &substituted)
                .iter()
                .filter_map(|(name, target)| {
                    let parameter = parameters
                        .iter()
                        .find(|parameter| parameter.name.text == *name)?;
                    Some((parameter.name.span, Ty::from_resolved(target)))
                })
                .collect::<BTreeMap<_, _>>();
        };
    let finish = |parser: &mut Parser<'_>| {
        let calls = take_instance_calls(parser);
        let impl_uses = take_impl_uses(parser);
        kept::Found {
            bound: std::mem::take(&mut parser.bound_instances),
            demand: Some(Read {
                uses: parser.demanded_uses(),
                cells: std::mem::take(&mut parser.demand_cells),
                next: next((program, instances, models), templates, calls, impl_uses),
            }),
            ..kept::Found::default()
        }
    };
    let context = ImportedContext {
        native: None,
        allocation,
        failure: &mut failure,
        source: template.source(),
        uses: &mut uses,
        dependencies: &mut dependencies,
        reads,
    };
    let found = match template {
        Template::Method(definition) => {
            let instance = definition.demand_instance(
                renamed,
                format!("{}#demand", definition.name()).into(),
                |ty| substitute_parameters(ty, &substituted),
                kept_generics(definition.generics(), &substituted),
            );
            let text = source_span(
                definition
                    .body_text()
                    .unwrap_or_else(|| program.source().text_at(definition.source())),
                definition.body(),
            );
            match Parser::for_method(
                engine,
                &text,
                models.for_source(definition.source()),
                &instance,
                0,
                0,
                Some(context),
            ) {
                Ok(mut parser) => {
                    setup(&mut parser, definition.generics(), definition.parameters());
                    let _ = parser
                        .expect_output(Some(instance.output()))
                        .and_then(|()| parser.parse_method_body(&instance));
                    finish(&mut parser)
                }
                Err(_) => kept::Found::default(),
            }
        }
        Template::Function(shell, definition) => {
            let mut instance = definition.clone();
            instance.generics = kept_generics(&definition.generics, &substituted);
            if instance.lifetimes.written_parameters.is_none() {
                instance.lifetimes.written_parameters = Some(
                    definition
                        .parameters
                        .iter()
                        .map(|parameter| parameter.ty.clone())
                        .collect(),
                );
            }
            for parameter in instance.parameters.iter_mut() {
                parameter.ty = substitute_parameters(&parameter.ty, &substituted);
            }
            instance.output = instance
                .output
                .as_ref()
                .map(|output| substitute_parameters(output, &substituted));
            if instance.lifetimes.written_output.is_none() {
                instance.lifetimes.written_output = definition.output.clone().map(Box::new);
            }
            let text = body_source(
                definition
                    .body
                    .text
                    .as_deref()
                    .unwrap_or_else(|| program.source().text_at(shell.source)),
                &definition.body,
            );
            let mut parser = Parser::for_function(
                engine,
                &text,
                models.for_source(shell.source),
                &instance,
                renamed,
                0,
                0,
                Some(context),
            );
            setup(&mut parser, &definition.generics, &definition.parameters);
            let _ = parser
                .expect_output(instance.output.as_ref())
                .and_then(|()| parser.parse_function_body(&instance));
            finish(&mut parser)
        }
    };
    failure.map_or(Ok(found), Err)
}

#[cfg(test)]
mod tests {
    use super::{fixed_defaults, Ty};
    use rawr_runtime::resolved::{Argument, Path, Target, Type};
    use rawr_runtime::{ImmutableString, Span};
    use std::collections::BTreeMap;

    fn path(name: &str, target: Target, arguments: Vec<Type>) -> Type {
        Type::Path(Path {
            name: name.into(),
            target,
            arguments: arguments.into_iter().map(Argument::Type).collect(),
            span: Span::NONE,
        })
    }

    /// A parameter whose defaults agree is fixed at them, one whose default
    /// names another is fixed once that one is, one whose defaults disagree
    /// stays open, and so does one with none (D1121.8).
    #[test]
    fn defaults_fix_a_parameter_only_where_they_agree() {
        let int = || path("i64", Target::Builtin, Vec::new());
        let float = || path("f64", Target::Builtin, Vec::new());
        let parameter = |name: &str| path(name, Target::Parameter, Vec::new());
        let candidates = [
            ("A", vec![int(), int()]),
            (
                "B",
                vec![path("Vec", Target::Builtin, vec![parameter("A")])],
            ),
            ("C", vec![int(), float()]),
            ("D", vec![parameter("C")]),
            ("E", Vec::new()),
        ]
        .into_iter()
        .map(|(name, defaults)| (ImmutableString::from(name), defaults))
        .collect::<BTreeMap<_, _>>();
        let fixed = fixed_defaults(&candidates)
            .into_iter()
            .collect::<BTreeMap<_, _>>();
        assert_eq!(fixed.len(), 2, "{fixed:?}");
        assert_eq!(fixed["A"], Ty::from_resolved(&int()));
        assert_eq!(
            fixed["B"],
            Ty::from_resolved(&path("Vec", Target::Builtin, vec![int()]))
        );
    }
    /// Reads that each start from no bindings find the same use, and the
    /// pass keeps it once, at the first read's place (D1166.1); a use at
    /// other types is another.
    #[test]
    fn the_pass_keeps_each_use_its_reads_find_once_at_the_first_place() {
        use rawr_identity::{Definition, Selector};
        use rawr_import_vocabulary::classify::representability::convert::{Builtin, Type};
        let used = |types: &[Type], at: usize| rawr_resolve::imported_use::ImportedUse {
            source: rawr_runtime::program::source::Id::from_index(at),
            path: "iced::widget::text".into(),
            definition: None,
            selector: Selector::Function {
                item: Definition::authenticated([1; 32]),
            },
            types: types.into(),
            open: false,
            beyond_class: false,
            unlent: false,
            constants: Box::default(),
            functions: Box::default(),
            mappers: Box::default(),
            callable: false,
            slots: Box::default(),
            fillers: Box::default(),
            application: None,
            stand_in_row: false,
            span: Span::NONE,
        };
        let float = [Type::Builtin(Builtin::F32)];
        let int = [Type::Builtin(Builtin::I64)];
        let mut uses = super::Uses::default();
        uses.extend([used(&float, 3)]);
        uses.extend([used(&float, 5), used(&int, 5)]);
        let places = uses
            .uses
            .iter()
            .map(|using| (using.types.clone(), using.source.index()))
            .collect::<Vec<_>>();
        assert_eq!(places, [(float.into(), 3), (int.into(), 5)]);
    }

    /// A pass finds each template and its generics in its one walk of the
    /// program, and a generic item that isn't a template isn't one
    /// (D1166.4).
    #[test]
    fn a_pass_finds_its_templates_in_one_walk_of_the_program() {
        let engine = rawr_runtime::Engine::new();
        let program = rawr_resolve::resolve(
            engine
                .parse_unit(
                    "fn pair<A, B>(a: A, b: B) -> (A, B) { (a, b) }\n\
                     fn other<T>(t: T) -> T { t }\n\
                     fn main() {}\n",
                )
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
        let (pair, other) = (key("pair"), key("other"));
        let mut instances = super::Instances::default();
        instances.templates.insert(pair.clone(), Vec::new());
        let templates = super::Templates::new(&program, &instances);
        let names = templates.generics(&pair).unwrap();
        assert_eq!(names, [ImmutableString::from("A"), "B".into()]);
        assert!(templates.get(&other).is_none(), "`other` is no template");
    }

    /// An inherent impl of a struct with a defaulted parameter is a seed
    /// at the default, its struct's generics found in one walk of the
    /// program rather than one per impl.
    #[test]
    fn an_inherent_impl_seeds_its_structs_default_from_one_walk_of_the_program() {
        let engine = rawr_runtime::Engine::new();
        let program = rawr_resolve::resolve(
            engine
                .parse_unit(
                    "struct Wrap<T = i64> { value: T }\n\
                     impl<T> Wrap<T> { fn get(&self) -> &T { &self.value } }\n\
                     struct Plain;\n\
                     fn main() {}\n",
                )
                .unwrap(),
            engine.host_registry(),
        )
        .unwrap();
        let declared = super::struct_generics(&program);
        assert_eq!(declared.len(), 2, "each struct, by its definition");
        let seeds = super::defaulted(&program);
        assert_eq!(seeds.len(), 1, "{seeds:?}");
        let names = seeds[0]
            .fixed
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(names, ["T"]);
    }
}
