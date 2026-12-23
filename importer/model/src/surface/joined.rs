//! The trait impl members a program's own adapters hold at the instances
//! of its types the start already holds (D1159).
//!
//! What the shared floor holds at the runner's class
//! (`stand_in::configured`), the program's adapters hold at each instance
//! of the program's types its start build already holds: a mirror in rawr's
//! copy of a native root's crate, or the class where the program's types
//! cross as it. A trait impl member joins once each type in its impl's
//! header is one the start holds at that instance (D1123.1): a start that
//! holds `boxed` at `(Message, Theme, Text<Theme>)` holds
//! `Element<Message, Theme>` and `Text<Theme>`, so the crate's
//! `From<Text<T>> for Element<M, T>` joins at `(Message, Theme)`.
//!
//! A member joins only once each bound of its impl is proven at its
//! instance ([`Impls::holds`]): by a crate's impl, by the std traits the
//! class implements, or by an impl of the program's the build carries for
//! a mirror. A bound no proof reaches leaves the member out, never to
//! rustc.

use std::collections::{BTreeMap, BTreeSet};

use crate::api;
use rawr_import_vocabulary::api::model;
use rawr_import_vocabulary::classify::representability::{self, convert, signature};
use rawr_import_vocabulary::surface::identity;

/// How many impls deep a proof follows the bounds of the impls it uses.
const DEPTH: u8 = 6;

/// The crates a std trait is declared in.
const STD: [&str; 3] = ["core", "alloc", "std"];

/// `ty: Trait<arguments>`, its arguments those other than `Self`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct Goal {
    ty: convert::Type,
    trait_identity: rawr_identity::Definition,
    arguments: Box<[convert::Type]>,
}

impl Goal {
    pub(crate) const fn new(
        ty: convert::Type,
        trait_identity: rawr_identity::Definition,
        arguments: Box<[convert::Type]>,
    ) -> Self {
        Self {
            ty,
            trait_identity,
            arguments,
        }
    }

    /// This goal with each of its impl's parameters as `bindings` gives
    /// it. `None` when one is unbound.
    fn at(&self, bindings: &Bindings) -> Option<Self> {
        let given = |index| bindings.get(&index).cloned();
        Some(Self {
            ty: self.ty.with_parameters(&given)?,
            trait_identity: self.trait_identity,
            arguments: self
                .arguments
                .iter()
                .map(|ty| ty.with_parameters(&given))
                .collect::<Option<_>>()?,
        })
    }
}

/// One side of an associated type's equality in an impl's bounds, as
/// `B: text::Renderer<Font = A::Font>` of iced's fallback renderer: a type,
/// or the associated type `name` of `goal`'s trait for its type.
#[derive(Clone, Debug)]
enum Side {
    Type(convert::Type),
    Projected { goal: Goal, name: Box<str> },
}

/// One trait impl's header, its own parameters each a
/// [`convert::Type::Parameter`]: what it implements for which type, the
/// bounds it is implemented under, and the equalities of associated types
/// those bounds fix.
#[derive(Clone, Debug)]
pub(crate) struct Header {
    implemented: Goal,
    bounds: Box<[Goal]>,
    equalities: Box<[(Side, Side)]>,
}

/// What a generic item's parameters are declared under: its bounds and the
/// equalities of associated types they fix.
struct Written {
    bounds: Box<[Goal]>,
    equalities: Box<[(Side, Side)]>,
}

/// The type parameters `generics` declares, in order.
fn type_parameters_of(generics: &model::Generics) -> impl Iterator<Item = &model::Parameter> {
    generics
        .parameters()
        .filter(|parameter| matches!(parameter.kind(), model::ParameterKind::Type { .. }))
}

impl Header {
    /// A header with no equalities of associated types.
    #[cfg(test)]
    fn new(implemented: Goal, bounds: Box<[Goal]>) -> Self {
        Self {
            implemented,
            bounds,
            equalities: Box::default(),
        }
    }

    /// The types the header names: its self type, then the trait's
    /// arguments.
    fn types(&self) -> impl Iterator<Item = &convert::Type> {
        std::iter::once(&self.implemented.ty).chain(self.implemented.arguments.iter())
    }

    /// Whether `ty`, at what `bindings` gives so far, takes this header's
    /// implemented goal's place, binding more of `bindings` as it does.
    fn implements(&self, goal: &Goal, bindings: &mut Bindings) -> bool {
        self.implemented.trait_identity == goal.trait_identity
            && self.implemented.arguments.len() == goal.arguments.len()
            && unify(&self.implemented.ty, &goal.ty, bindings)
            && self
                .implemented
                .arguments
                .iter()
                .zip(&goal.arguments)
                .all(|(pattern, ty)| unify(pattern, ty, bindings))
    }
}

/// An impl's parameters, by index, at the types an instance gives them.
type Bindings = BTreeMap<u32, convert::Type>;

/// Whether `ty` fits `pattern`, each parameter of `pattern` bound in
/// `bindings` or bound there now.
fn unify(pattern: &convert::Type, ty: &convert::Type, bindings: &mut Bindings) -> bool {
    use convert::Type;
    match (pattern, ty) {
        (Type::Parameter(index), _) => match bindings.get(index) {
            Some(bound) => bound == ty,
            None => {
                bindings.insert(*index, ty.clone());
                true
            }
        },
        (
            Type::Nominal {
                definition,
                arguments,
            },
            Type::Nominal {
                definition: named,
                arguments: given,
            },
        ) => {
            definition == named
                && arguments.len() == given.len()
                && arguments
                    .iter()
                    .zip(given)
                    .all(|(pattern, ty)| unify(pattern, ty, bindings))
        }
        (
            Type::Borrowed { mutable, ty: inner },
            Type::Borrowed {
                mutable: given,
                ty: lent,
            },
        ) => mutable == given && unify(inner, lent, bindings),
        (Type::Tuple(members), Type::Tuple(given)) => {
            members.len() == given.len()
                && members
                    .iter()
                    .zip(given)
                    .all(|(pattern, ty)| unify(pattern, ty, bindings))
        }
        (Type::Option(inner), Type::Option(given)) => unify(inner, given, bindings),
        _ => pattern == ty,
    }
}

/// Whether `ty` names a program type at any depth.
fn names_program(ty: &convert::Type) -> bool {
    let mut found = false;
    visit(ty, &mut |ty| {
        found |= matches!(ty, convert::Type::Script { .. })
    });
    found
}

/// Whether `ty` names a program type the runner holds as its class.
fn names_class(ty: &convert::Type) -> bool {
    let mut found = false;
    visit(ty, &mut |ty| {
        if let convert::Type::Script { holder, .. } = ty {
            found |= holder.is_proxy();
        }
    });
    found
}

/// Call `each` with `ty` and each type it names, at any depth.
fn visit(ty: &convert::Type, each: &mut impl FnMut(&convert::Type)) {
    use convert::Type;
    each(ty);
    match ty {
        Type::Nominal { arguments, .. }
        | Type::Script { arguments, .. }
        | Type::Tuple(arguments) => {
            for ty in arguments {
                visit(ty, each);
            }
        }
        Type::Option(inner)
        | Type::Sequence { element: inner, .. }
        | Type::ConstArray { element: inner, .. }
        | Type::Borrowed { ty: inner, .. }
        | Type::Range(inner)
        | Type::ProfileMessage { payload: inner, .. }
        | Type::Projection { base: inner, .. } => visit(inner, each),
        Type::Result(first, second)
        | Type::FunctionItem {
            input: first,
            output: second,
        } => {
            visit(first, each);
            visit(second, each);
        }
        Type::Object(_)
        | Type::Unit
        | Type::Never
        | Type::Builtin(_)
        | Type::Parameter(_)
        | Type::Constant(_)
        | Type::Inferred => {}
    }
}

/// The crates' trait impls by their trait and by their identity, and each
/// std trait's name: a function of the crate configuration, read once per
/// loaded contract ([`crate::contract::Contract::trait_impls`]) and only
/// indexed into by each seal after, a save's too.
pub(crate) struct Index {
    by_trait: BTreeMap<rawr_identity::Definition, Vec<usize>>,
    by_identity: BTreeMap<identity::Implementation, usize>,
    /// Each generic struct and enum, by its place in the graph.
    generic_types: BTreeMap<rawr_identity::Definition, usize>,
    /// std's `String`, where the graph names it.
    string: Option<rawr_identity::Definition>,
    std: BTreeMap<rawr_identity::Definition, Box<str>>,
}

#[cfg(test)]
std::thread_local! {
    /// How many times this thread read a graph's trait impls whole.
    static SCANS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Index {
    /// Read `graph`'s trait impls once.
    pub(crate) fn of(graph: &api::Graph) -> Self {
        #[cfg(test)]
        SCANS.with(|scans| scans.set(scans.get() + 1));
        let mut by_trait = BTreeMap::<_, Vec<_>>::new();
        let mut by_identity = BTreeMap::new();
        let mut generic = 0;
        for (index, implementation) in graph.implementations().enumerate() {
            let model::Trait::Trait { id, .. } = implementation.trait_ref() else {
                continue;
            };
            if implementation.polarity() != model::Polarity::Positive {
                continue;
            }
            if implementation
                .generics()
                .parameters()
                .any(|parameter| matches!(parameter.kind(), model::ParameterKind::Type { .. }))
            {
                generic += implementation.associated().len();
            }
            by_trait
                .entry(graph.surface_definition(id))
                .or_default()
                .push(index);
            by_identity.insert(identity::Implementation::of(implementation), index);
        }
        let std = graph
            .definitions()
            .filter(|definition| matches!(definition.kind(), model::Kind::Trait { .. }))
            .filter_map(|definition| {
                let mut path = definition.display_path();
                let first = path.next()?;
                let name = path.last()?;
                STD.contains(&first)
                    .then(|| (graph.surface_definition(definition.id()), name.into()))
            })
            .collect();
        let generic_types = graph
            .definitions()
            .enumerate()
            .filter(|(_, definition)| {
                matches!(
                    definition.kind(),
                    model::Kind::Struct { generics, .. } | model::Kind::Enum { generics, .. }
                        if type_parameters_of(generics).next().is_some()
                )
            })
            .map(|(index, definition)| (graph.surface_definition(definition.id()), index))
            .collect();
        let string = graph
            .definitions()
            .find(|definition| definition.display_path().eq(["alloc", "string", "String"]))
            .map(|definition| graph.surface_definition(definition.id()));
        crate::progress::hook::generic_members(generic);
        Self {
            by_trait,
            by_identity,
            generic_types,
            string,
            std,
        }
    }
}

/// What proves a bound at an instance: the crates' trait impls, the std
/// traits the runner's class implements, and the program's impls the
/// build carries for its mirrors.
pub(crate) struct Impls<'g> {
    graph: &'g api::Graph,
    index: &'g Index,
    /// Each impl of the program's the build carries for a type that no
    /// proxy names: rawr's copy of a native root's crate holds it as
    /// Rust (`impl ui::Catalog for Theme` of a marked `Theme`).
    carried: BTreeSet<Goal>,
}

/// The crate impl a proof selected for a goal, with its parameters at the
/// goal's types.
struct Selected<'g> {
    implementation: &'g model::Implementation,
    bindings: Bindings,
}

impl<'g> Impls<'g> {
    pub(crate) fn new(
        contract: &'g crate::contract::Contract<crate::contract::Classified>,
    ) -> Self {
        Self {
            graph: contract.raw_graph(),
            index: contract.trait_impls(),
            carried: BTreeSet::new(),
        }
    }

    /// Take `goal` as an impl of the program's the build carries. One
    /// whose types name a program type held as the class is left out:
    /// the class implements no crate trait (D1156.2), and the runner
    /// writes such an impl only where it crosses with a use.
    pub(crate) fn carry(&mut self, goal: Goal) {
        if names_class(&goal.ty) || goal.arguments.iter().any(names_class) {
            return;
        }
        self.carried.insert(goal);
    }

    /// The header of the trait impl `implementation`, when it is one each
    /// of whose bounds a proof can take.
    pub(crate) fn header(&self, implementation: identity::Implementation) -> Option<Header> {
        let index = *self.index.by_identity.get(&implementation)?;
        self.header_of(self.graph.implementation_at(index)?)
    }

    /// Whether the std trait `trait_identity` is `name`.
    fn is_std(&self, trait_identity: rawr_identity::Definition, name: &str) -> bool {
        self.index
            .std
            .get(&trait_identity)
            .is_some_and(|known| **known == *name)
    }

    /// Whether `goal` holds: `Sized` of any type a value has, a std trait
    /// the class implements of a type the runner holds as its class, an
    /// impl the build carries, or a crate's impl whose own bounds hold.
    fn holds(&self, goal: &Goal) -> bool {
        self.holds_within(goal, 0)
    }

    /// Whether `goal` holds of its own type, an instance the start holds.
    /// The instance meets each bound its type's declaration writes, as
    /// rustc compiles no other, so an impl that asks no more holds though
    /// the contract reads none of its arguments' impls: iced_core's
    /// `impl<R: Renderer> Focusable for Input<R>`, whose `Input<R:
    /// Renderer>` the start holds at the program's renderer (D1159.1).
    pub(crate) fn holds_of_held(&self, goal: &Goal) -> bool {
        let mut given = Self {
            graph: self.graph,
            index: self.index,
            carried: self.carried.clone(),
        };
        for bound in self.declared(&goal.ty) {
            given.carry(bound);
        }
        // An impl's header names std's `String` by its definition.
        if goal.ty == convert::Type::Builtin(convert::Builtin::String)
            && let Some(definition) = self.index.string
        {
            return given.holds(&Goal {
                ty: convert::Type::Nominal {
                    definition,
                    arguments: Box::default(),
                },
                ..goal.clone()
            });
        }
        given.holds(goal)
    }

    /// Whether rustc rejects the generic struct or enum `definition` at the
    /// first of `types`, as many as it has type parameters: a bound its
    /// declaration writes that no crate impl can give at those types,
    /// whatever the impl's own bounds, as `Draft<R: Renderer>` at a
    /// renderer whose type no impl of `Renderer` is for. An impl for any
    /// type, or one whose header no proof reads, may give it, so only a
    /// bound on a crate type every impl of whose trait is for another type
    /// refutes the instance.
    pub(crate) fn refutes(
        &self,
        definition: rawr_identity::Definition,
        types: &[convert::Type],
    ) -> bool {
        let Some(model::Kind::Struct { generics, .. } | model::Kind::Enum { generics, .. }) = self
            .index
            .generic_types
            .get(&definition)
            .and_then(|index| self.graph.definition_at(*index))
            .map(model::Definition::kind)
        else {
            return false;
        };
        let Some(arguments) = types.get(..type_parameters_of(generics).count()) else {
            return false;
        };
        let ty = convert::Type::Nominal {
            definition,
            arguments: arguments.into(),
        };
        self.declared(&ty).iter().any(|goal| self.refuted(goal))
    }

    /// Whether no crate impl can give `goal`: its type is a generic crate
    /// struct or enum, and every impl of its trait is for another crate
    /// type, or for the type at other arguments. A type a crate's alias
    /// alone names is no struct the graph declares, and no header names
    /// it, so it refutes nothing.
    fn refuted(&self, goal: &Goal) -> bool {
        let convert::Type::Nominal { definition, .. } = &goal.ty else {
            return false;
        };
        if !self.index.generic_types.contains_key(definition) || self.holds(goal) {
            return false;
        }
        let Some(candidates) = self.index.by_trait.get(&goal.trait_identity) else {
            return false;
        };
        candidates.iter().all(|index| {
            self.graph
                .implementation_at(*index)
                .and_then(|implementation| self.header_of(implementation))
                .is_some_and(|header| {
                    matches!(header.implemented.ty, convert::Type::Nominal { .. })
                        && !header.implements(goal, &mut Bindings::new())
                })
        })
    }

    /// The bounds the declaration of the generic struct or enum `ty` is an
    /// instance of writes, at its arguments. None where one is no bound a
    /// proof takes.
    fn declared(&self, ty: &convert::Type) -> Vec<Goal> {
        let convert::Type::Nominal {
            definition,
            arguments,
        } = ty
        else {
            return Vec::new();
        };
        let Some(model::Kind::Struct { generics, .. } | model::Kind::Enum { generics, .. }) = self
            .index
            .generic_types
            .get(definition)
            .and_then(|index| self.graph.definition_at(*index))
            .map(model::Definition::kind)
        else {
            return Vec::new();
        };
        let parameters = type_parameters_of(generics).collect::<Vec<_>>();
        if parameters.len() != arguments.len() {
            return Vec::new();
        }
        let bindings = parameters
            .into_iter()
            .map(model::Parameter::index)
            .zip(arguments.iter().cloned())
            .collect::<Bindings>();
        self.written_bounds(generics)
            .map(|written| {
                written
                    .bounds
                    .iter()
                    .filter_map(|bound| bound.at(&bindings))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether `goal` holds, [`DEPTH`] impls deep at most below `depth`.
    fn holds_within(&self, goal: &Goal, depth: u8) -> bool {
        if depth > DEPTH {
            return false;
        }
        if self.is_std(goal.trait_identity, "Sized") {
            return true;
        }
        if let convert::Type::Script { holder, .. } = &goal.ty
            && holder.is_proxy()
            && rawr_import_vocabulary::class::CLASS_TRAITS
                .iter()
                .any(|name| self.is_std(goal.trait_identity, name))
            && goal.arguments.iter().all(|argument| *argument == goal.ty)
        {
            return true;
        }
        self.carried.contains(goal) || self.select(goal, depth).is_some()
    }

    /// The crate impl that implements `goal`, its own bounds holding.
    fn select(&self, goal: &Goal, depth: u8) -> Option<Selected<'g>> {
        let candidates = self.index.by_trait.get(&goal.trait_identity)?;
        candidates.iter().find_map(|index| {
            let implementation = self.graph.implementation_at(*index)?;
            // An impl for another nominal type is passed over unread.
            if let (model::Type::Definition { id, .. }, convert::Type::Nominal { definition, .. }) =
                (implementation.self_type(), &goal.ty)
                && self.graph.surface_definition(id) != *definition
            {
                return None;
            }
            let header = self.header_of(implementation)?;
            let mut bindings = Bindings::new();
            (header.implements(goal, &mut bindings)
                && self.bounds_hold(&header, &bindings, depth + 1))
            .then_some(Selected {
                implementation,
                bindings,
            })
        })
    }

    /// Whether each bound of `header` holds, and each equality of its
    /// associated types, where its parameters take `bindings`.
    fn bounds_hold(&self, header: &Header, bindings: &Bindings, depth: u8) -> bool {
        header.bounds.iter().all(|bound| {
            bound
                .at(bindings)
                .is_some_and(|bound| self.holds_within(&bound, depth))
        }) && header.equalities.iter().all(|(left, right)| {
            let left = self.normalized(left, bindings, depth);
            left.is_some() && left == self.normalized(right, bindings, depth)
        })
    }

    /// The type `side` is where its impl's parameters take `bindings`: an
    /// associated type is the one the crate impl a proof selects gives.
    fn normalized(&self, side: &Side, bindings: &Bindings, depth: u8) -> Option<convert::Type> {
        let given = |index| bindings.get(&index).cloned();
        match side {
            Side::Type(ty) => ty.with_parameters(&given),
            Side::Projected { goal, name } => {
                if depth > DEPTH {
                    return None;
                }
                let selected = self.select(&goal.at(bindings)?, depth + 1)?;
                let value = selected
                    .implementation
                    .associated()
                    .find_map(|associated| {
                        let definition = self
                            .graph
                            .definition_at(self.graph.definition_index(associated)?)?;
                        let model::Kind::AssociatedType {
                            default: model::Default::Present(value),
                            ..
                        } = definition.kind()
                        else {
                            return None;
                        };
                        (definition.display_path().last()? == &**name).then_some(value)
                    })?;
                self.converted(value)?
                    .with_parameters(&|index| selected.bindings.get(&index).cloned())
            }
        }
    }

    /// `implementation`'s header, its types converted. `None` for an impl
    /// with a bound no proof takes: a negative or higher-ranked one, or a
    /// const expression.
    fn header_of(&self, implementation: &model::Implementation) -> Option<Header> {
        let model::Trait::Trait { id, arguments } = implementation.trait_ref() else {
            return None;
        };
        let ty = self.converted(implementation.self_type())?;
        let arguments = self.trait_arguments(id, arguments, Some(implementation.self_type()))?;
        let Written { bounds, equalities } = self.written_bounds(implementation.generics())?;
        Some(Header {
            implemented: Goal::new(ty, self.graph.surface_definition(id), arguments),
            bounds,
            equalities,
        })
    }

    /// The bounds `generics` writes, in its list and its `where` clause.
    /// `None` for one with a bound no proof takes.
    fn written_bounds(&self, generics: &model::Generics) -> Option<Written> {
        let mut bounds = Vec::new();
        let mut equalities = Vec::new();
        let mut bound = |model_self: &model::Type, bound: &model::Bound| -> Option<()> {
            match bound {
                model::Bound::MaybeSized => Some(()),
                model::Bound::Trait {
                    trait_id,
                    arguments,
                    polarity: model::Polarity::Positive,
                    binders,
                } if binders.is_empty() => {
                    bounds.push(Goal::new(
                        self.converted(model_self)?,
                        self.graph.surface_definition(trait_id),
                        self.trait_arguments(trait_id, arguments, Some(model_self))?,
                    ));
                    Some(())
                }
                model::Bound::Trait { .. } => None,
            }
        };
        for parameter in generics.parameters() {
            if let model::ParameterKind::Type {
                bounds: declared, ..
            } = parameter.kind()
            {
                let parameter = model::Type::Parameter {
                    owner: parameter.owner().clone(),
                    index: parameter.index(),
                };
                for declared in declared {
                    bound(&parameter, declared)?;
                }
            }
        }
        for predicate in generics.predicates() {
            match predicate {
                model::Predicate::Bound { ty, bound: of } => bound(ty, of)?,
                model::Predicate::LifetimeOutlives { .. }
                | model::Predicate::TypeOutlives { .. } => {}
                model::Predicate::ProjectionEquality { projection, ty } => {
                    equalities.push((self.side(projection)?, self.side(ty)?));
                }
                model::Predicate::ConstEvaluatable(_) => return None,
            }
        }
        bounds.sort_unstable();
        bounds.dedup();
        Some(Written {
            bounds: bounds.into_boxed_slice(),
            equalities: equalities.into_boxed_slice(),
        })
    }

    /// `ty` as a converted type, each parameter a
    /// [`convert::Type::Parameter`] at its index. `None` for one a header
    /// match can't take.
    fn converted(&self, ty: &model::Type) -> Option<convert::Type> {
        Some(match ty {
            model::Type::Tuple(members) if members.is_empty() => convert::Type::Unit,
            model::Type::Tuple(members) => convert::Type::Tuple(
                members
                    .iter()
                    .map(|member| self.converted(member))
                    .collect::<Option<_>>()?,
            ),
            model::Type::Primitive(name) => {
                convert::Type::Builtin(convert::Builtin::primitive(name)?)
            }
            model::Type::Parameter { index, .. } => convert::Type::Parameter(*index),
            model::Type::Reference {
                lifetime,
                mutability: model::Mutability::Shared,
                ty,
            } if matches!(&**ty, model::Type::Primitive(name) if &**name == "str") => {
                convert::Type::Builtin(if *lifetime == model::Lifetime::Static {
                    convert::Builtin::StaticStr
                } else {
                    convert::Builtin::Str
                })
            }
            model::Type::Reference { mutability, ty, .. } => convert::Type::Borrowed {
                mutable: *mutability == model::Mutability::Mutable,
                ty: Box::new(self.converted(ty)?),
            },
            model::Type::Definition { id, arguments } => convert::Type::Nominal {
                definition: self.graph.surface_definition(id),
                arguments: arguments
                    .iter()
                    .filter_map(|argument| match argument {
                        model::Argument::Type(ty) => Some(self.converted(ty)),
                        model::Argument::Const(_) => Some(None),
                        model::Argument::Lifetime(_) => None,
                    })
                    .collect::<Option<_>>()?,
            },
            _ => return None,
        })
    }

    /// `ty`, one side of an associated type's equality, converted: the
    /// associated type of a trait for a type, by its name, or a type.
    fn side(&self, ty: &model::Type) -> Option<Side> {
        let model::Type::Projection {
            trait_id,
            associated,
            arguments,
        } = ty
        else {
            return self.converted(ty).map(Side::Type);
        };
        // `Self` leads a projection's arguments.
        let (model::Argument::Type(projected), _) = arguments.split_first()? else {
            return None;
        };
        let name = self
            .graph
            .definition_at(self.graph.definition_index(associated)?)?
            .display_path()
            .last()?;
        Some(Side::Projected {
            goal: Goal::new(
                self.converted(projected)?,
                self.graph.surface_definition(trait_id),
                self.trait_arguments(trait_id, &arguments[1..], None)?,
            ),
            name: name.into(),
        })
    }

    /// The type arguments of the trait `trait_id` in `arguments` other than
    /// `Self`, whether or not `Self` leads them. `None` for a const one,
    /// or a trait the graph doesn't declare.
    fn trait_arguments(
        &self,
        trait_id: &rawr_import_vocabulary::api::identity::Definition,
        arguments: &[model::Argument],
        self_ty: Option<&model::Type>,
    ) -> Option<Box<[convert::Type]>> {
        let generics = self
            .graph
            .definition_index(trait_id)
            .and_then(|index| self.graph.definition_at(index))
            .and_then(|definition| match definition.kind() {
                model::Kind::Trait { generics, .. } => Some(generics),
                _ => None,
            });
        let Some(generics) = generics else {
            // A trait whose generics the graph doesn't give, as core's
            // `From`: an impl's trait reference leads with `Self`, which
            // `self_ty` is, and a bound's leaves it out.
            return past_self(arguments, self_ty)
                .into_iter()
                .map(|argument| match argument {
                    model::Argument::Type(ty) => self.converted(ty),
                    model::Argument::Lifetime(_) | model::Argument::Const(_) => None,
                })
                .collect();
        };
        let parameters = generics
            .parameters()
            .filter(|parameter| parameter.name() != "Self")
            .collect::<Vec<_>>();
        let offset = arguments.len().checked_sub(parameters.len())?;
        parameters
            .iter()
            .zip(&arguments[offset..])
            .filter(|(parameter, _)| {
                !matches!(parameter.kind(), model::ParameterKind::Lifetime { .. })
            })
            .map(|(_, argument)| match argument {
                model::Argument::Type(ty) => self.converted(ty),
                model::Argument::Lifetime(_) | model::Argument::Const(_) => None,
            })
            .collect()
    }
}

/// A trait reference's arguments other than its lifetimes and `Self`,
/// for a trait whose generics the graph doesn't give: an impl's trait reference leads
/// with `Self`, which `self_ty` is, and a bound's leaves it out.
fn past_self<'a>(
    arguments: &'a [model::Argument],
    self_ty: Option<&model::Type>,
) -> Vec<&'a model::Argument> {
    let types = arguments
        .iter()
        .filter(|argument| !matches!(argument, model::Argument::Lifetime(_)))
        .collect::<Vec<_>>();
    match (types.split_first(), self_ty) {
        (Some((model::Argument::Type(first), rest)), Some(self_ty)) if first == self_ty => {
            rest.to_vec()
        }
        _ => types,
    }
}

/// The types the start holds at instances of the program's types: each
/// type an entry at such an instance names, at any depth, and the impls
/// of the program's that cross with them.
pub(crate) struct Held {
    types: BTreeSet<convert::Type>,
    /// Each held nominal type, by its definition.
    by_head: BTreeMap<rawr_identity::Definition, Vec<convert::Type>>,
    /// The impls of the program's that cross with its types held as the
    /// class (D594), each once, in the order the entries give them.
    crossing: Vec<rawr_import_vocabulary::surface::instance::ScriptImpl>,
    /// Each trait impl a held entry is a member of, with the types that
    /// member's parameters take: the impl is held at those (D1159).
    members: BTreeMap<identity::Implementation, BTreeSet<Bindings>>,
    /// The trait impl members the entries hold, which join nowhere again.
    own: BTreeSet<rawr_identity::Definition>,
}

impl Held {
    /// What `entries`, a start's, hold at instances of the program's
    /// types.
    pub(crate) fn of(
        contract: &crate::contract::Contract<crate::contract::Classified>,
        entries: &[crate::surface::Entry],
    ) -> Self {
        let mut held = Self {
            types: BTreeSet::new(),
            by_head: BTreeMap::new(),
            crossing: Vec::new(),
            members: BTreeMap::new(),
            own: BTreeSet::new(),
        };
        for entry in entries {
            let identity = &entry.identity;
            let types = identity.types();
            if !types.iter().any(names_program) {
                continue;
            }
            for implementation in identity.impls() {
                if !held.crossing.contains(implementation) {
                    held.crossing.push(implementation.clone());
                }
            }
            types_of(contract, identity, &mut |ty| held.insert(ty));
            let outcome = contract.admitted(identity);
            let representability = outcome.representability();
            if let Some(item) = identity.form(representability) {
                let signature = item.signature();
                if outcome.trait_of().is_some()
                    && let Some(implementation) = identity.implementation()
                {
                    let bindings = signature
                        .parameters()
                        .iter()
                        .filter(|parameter| parameter.kind() == signature::Kind::Type)
                        .map(signature::Parameter::index)
                        .zip(types.iter().cloned())
                        .collect();
                    held.members
                        .entry(implementation)
                        .or_default()
                        .insert(bindings);
                    held.own.extend(identity.definition());
                }
            }
        }
        held
    }

    fn insert(&mut self, ty: &convert::Type) {
        visit(ty, &mut |ty| {
            if self.types.insert(ty.clone())
                && let convert::Type::Nominal { definition, .. } = ty
            {
                self.by_head
                    .entry(*definition)
                    .or_default()
                    .push(ty.clone());
            }
        });
    }

    /// Whether the start holds no type of the program's.
    pub(crate) fn is_empty(&self) -> bool {
        self.types.is_empty()
    }

    /// The impls of the program's that cross with the program types held
    /// as the class among `types`, as a use's would (D594).
    pub(crate) fn crossing(
        &self,
        types: &[convert::Type],
    ) -> Box<[rawr_import_vocabulary::surface::instance::ScriptImpl]> {
        let mut paths = Vec::new();
        for ty in types {
            visit(ty, &mut |ty| {
                if let convert::Type::Script { path, holder, .. } = ty
                    && holder.is_proxy()
                {
                    paths.push(path.clone());
                }
            });
        }
        self.crossing
            .iter()
            .filter(|implementation| {
                matches!(implementation.owner(), convert::Type::Script { path, .. } if paths.contains(path))
            })
            .cloned()
            .collect()
    }
}

/// Each instance of the trait impl member whose signature is `signature`,
/// of the impl `header`, at which every type in `header` is one `held`
/// holds and each bound of `header` holds by `impls`: its type arguments,
/// each naming a program type. A member whose own bounds are not among
/// its impl's, or that takes a constant, has none.
pub(crate) fn joined(
    header: &Header,
    signature: &signature::Signature,
    predicates: &[representability::predicate::Bound],
    held: &Held,
    impls: &Impls<'_>,
) -> Vec<Box<[convert::Type]>> {
    if signature
        .parameters()
        .iter()
        .any(|parameter| parameter.kind() != signature::Kind::Type)
        || !own_bounds_are_the_impl_s(header, predicates)
    {
        return Vec::new();
    }
    // Each header type that names a parameter, other than one that is a
    // parameter alone: those take a held type, which binds the parameters.
    let patterns = header
        .types()
        .filter(|ty| {
            !matches!(ty, convert::Type::Parameter(_)) && ty.with_parameters(&|_| None).is_none()
        })
        .collect::<Vec<_>>();
    let mut found = Vec::new();
    let mut search = vec![(0_usize, Bindings::new())];
    while let Some((next, bindings)) = search.pop() {
        let Some(pattern) = patterns.get(next) else {
            if let Some(types) = instance(header, signature, &bindings, held, impls) {
                found.push(types);
            }
            continue;
        };
        let convert::Type::Nominal { definition, .. } = pattern else {
            continue;
        };
        for ty in held.by_head.get(definition).into_iter().flatten() {
            let mut bound = bindings.clone();
            if unify(pattern, ty, &mut bound) {
                search.push((next + 1, bound));
            }
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// Whether each bound of a member's own, `predicates`, is one its impl
/// `header` states, which [`instance`] proves.
fn own_bounds_are_the_impl_s(
    header: &Header,
    predicates: &[representability::predicate::Bound],
) -> bool {
    predicates.iter().all(|predicate| {
        header.bounds.iter().any(|bound| {
            bound.ty == convert::Type::Parameter(predicate.parameter())
                && bound.trait_identity == predicate.trait_definition()
        })
    })
}

/// The type arguments of the member of `signature` where its impl
/// `header`'s parameters take `bindings`: `None` when one is unbound, a
/// type `header` names at a parameter is one `held` doesn't hold, none
/// names a program type, or a bound of `header` doesn't hold.
fn instance(
    header: &Header,
    signature: &signature::Signature,
    bindings: &Bindings,
    held: &Held,
    impls: &Impls<'_>,
) -> Option<Box<[convert::Type]>> {
    let given = |index| bindings.get(&index).cloned();
    for written in header.types() {
        // A type the header writes whole is the configuration's.
        if written.with_parameters(&|_| None).is_some() {
            continue;
        }
        if !held.types.contains(&written.with_parameters(&given)?) {
            return None;
        }
    }
    let types = signature
        .parameters()
        .iter()
        .map(|parameter| given(parameter.index()))
        .collect::<Option<Box<[_]>>>()?;
    if !types.iter().any(names_program) {
        return None;
    }
    impls.bounds_hold(header, bindings, 0).then_some(types)
}

/// Whether the member of `signature`, with its own bounds `predicates`,
/// of the impl `header`, holds each bound at its type arguments `types`
/// (`stand_in::configured`).
pub(crate) fn proven(
    header: &Header,
    signature: &signature::Signature,
    predicates: &[representability::predicate::Bound],
    types: &[convert::Type],
    impls: &Impls<'_>,
) -> bool {
    let bindings = signature
        .parameters()
        .iter()
        .filter(|parameter| parameter.kind() == signature::Kind::Type)
        .map(signature::Parameter::index)
        .zip(types.iter().cloned())
        .collect::<Bindings>();
    own_bounds_are_the_impl_s(header, predicates) && impls.bounds_hold(header, &bindings, 0)
}

/// How many type parameters the struct or enum of `representability`
/// takes.
fn type_parameters(representability: &representability::Representability) -> Option<usize> {
    let parameters = match representability {
        representability::Representability::Struct(plan) => plan.parameters(),
        representability::Representability::Enum(plan) => plan.parameters(),
        _ => return None,
    };
    Some(
        parameters
            .iter()
            .filter(|parameter| parameter.kind() == signature::Kind::Type)
            .count(),
    )
}

/// Each trait impl member of a type `held` holds, with each instance of
/// it [`joined`] gives: the entries the program's adapters hold beside
/// its own uses (D1159).
pub(crate) fn members<'contract>(
    contract: &'contract crate::contract::Contract<crate::contract::Classified>,
    held: &Held,
    impls: &Impls<'_>,
) -> Vec<(crate::classify::Outcome<'contract>, Box<[convert::Type]>)> {
    let mut found = Vec::new();
    for outcome in contract.outcomes() {
        if !matches!(
            outcome.representability(),
            representability::Representability::Struct(_)
                | representability::Representability::Enum(_)
        ) || !outcome
            .identity()
            .definition()
            .is_some_and(|definition| held.by_head.contains_key(&definition))
        {
            continue;
        }
        for implementation in outcome.implementations() {
            let siblings = held.members.get(&implementation.identity());
            for member in implementation.associated() {
                let Some((header, item)) = trait_member(member, impls) else {
                    continue;
                };
                let form = item.form(None, false, false);
                for types in joined(&header, form.signature(), form.predicates(), held, impls) {
                    found.push((member, types));
                }
                // At each instance a held member of the same impl takes,
                // whose types fix every parameter of the impl, as iced's
                // `Widget::overlay` of a `Text` the start draws and lays out.
                let own = member
                    .identity()
                    .definition()
                    .is_some_and(|definition| held.own.contains(&definition));
                for bindings in siblings.into_iter().flatten().filter(|_| !own) {
                    if let Some(types) = sibling(
                        &header,
                        form.signature(),
                        form.predicates(),
                        bindings,
                        impls,
                    ) {
                        found.push((member, types));
                    }
                }
            }
        }
    }
    found
}

/// The type arguments of the member of `signature`, with its own bounds
/// `predicates`, of the impl `header`, where the impl's parameters take
/// what a held member of it takes, `bindings`: `None` when the member has
/// a parameter of its own, or a bound of the impl doesn't hold there.
fn sibling(
    header: &Header,
    signature: &signature::Signature,
    predicates: &[representability::predicate::Bound],
    bindings: &Bindings,
    impls: &Impls<'_>,
) -> Option<Box<[convert::Type]>> {
    if signature
        .parameters()
        .iter()
        .any(|parameter| parameter.kind() != signature::Kind::Type)
        || !own_bounds_are_the_impl_s(header, predicates)
    {
        return None;
    }
    // The impl's own parameters alone: each one its header names.
    let mut named = BTreeSet::new();
    for ty in header.types() {
        visit(ty, &mut |ty| {
            if let convert::Type::Parameter(index) = ty {
                named.insert(*index);
            }
        });
    }
    let bindings = bindings
        .iter()
        .filter(|(index, _)| named.contains(*index))
        .map(|(index, ty)| (*index, ty.clone()))
        .collect::<Bindings>();
    let types = signature
        .parameters()
        .iter()
        .map(|parameter| bindings.get(&parameter.index()).cloned())
        .collect::<Option<Box<[_]>>>()?;
    (types.iter().any(names_program) && impls.bounds_hold(header, &bindings, 0)).then_some(types)
}

/// Call `each` with each type the use `identity` holds: its type arguments,
/// its inputs and output at them, and the type it is of.
fn types_of(
    contract: &crate::contract::Contract<crate::contract::Classified>,
    identity: &identity::Identity,
    each: &mut impl FnMut(&convert::Type),
) {
    let types = identity.types();
    for ty in types {
        each(ty);
    }
    let outcome = contract.admitted(identity);
    let representability = outcome.representability();
    if let Some(item) = identity.form(representability) {
        let signature = item.signature();
        let given = |index| {
            super::stand_in::type_position(signature, index)
                .and_then(|position| types.get(position).cloned())
        };
        for ty in signature.inputs().iter().chain([signature.output()]) {
            if let Some(ty) = ty.with_parameters(&given) {
                each(&ty);
            }
        }
        // A method's own type, which its plan names by none of its inputs:
        // `Text<Theme>` of `Text::<Theme>::boxed`.
        if let representability::Representability::Invocation(plan) = representability
            && let Some(owner) = contract.owner(identity)
            && let Some(definition) = owner.identity().definition()
            && let Some(parameters) = type_parameters(owner.representability())
            && parameters == plan.container_parameters()
            && let Some(arguments) = types.get(..parameters)
        {
            each(&convert::Type::Nominal {
                definition,
                arguments: arguments.into(),
            });
        }
    } else if let (
        representability::Representability::Struct(_) | representability::Representability::Enum(_),
        Some(definition),
    ) = (representability, identity.definition())
    {
        each(&convert::Type::Nominal {
            definition,
            arguments: types.into(),
        });
    }
}

/// Each instance `entries` hold of the types `owners`, by its definition.
pub(crate) fn instances<'e>(
    contract: &crate::contract::Contract<crate::contract::Classified>,
    entries: impl IntoIterator<Item = &'e crate::surface::Entry>,
    owners: &BTreeSet<rawr_identity::Definition>,
) -> BTreeMap<rawr_identity::Definition, BTreeSet<convert::Type>> {
    let mut found = BTreeMap::<_, BTreeSet<_>>::new();
    for entry in entries {
        types_of(contract, &entry.identity, &mut |ty| {
            visit(ty, &mut |ty| {
                if let convert::Type::Nominal { definition, .. } = ty
                    && owners.contains(definition)
                {
                    found.entry(*definition).or_default().insert(ty.clone());
                }
            });
        });
    }
    found
}

/// Whether the trait impl member `member` holds each bound of its impl at
/// `types`, its type arguments (`stand_in::configured`).
pub(crate) fn proven_member(
    member: crate::classify::Outcome<'_>,
    types: &[convert::Type],
    impls: &Impls<'_>,
) -> bool {
    let Some((header, item)) = trait_member(member, impls) else {
        return false;
    };
    let form = item.form(None, false, false);
    proven(&header, form.signature(), form.predicates(), types, impls)
}

/// The header of `member`'s impl and its plan, when it is a trait impl's
/// function whose impl's bounds a proof can take.
fn trait_member<'contract>(
    member: crate::classify::Outcome<'contract>,
    impls: &Impls<'_>,
) -> Option<(Header, &'contract representability::callable::Item)> {
    member.trait_of()?;
    let item = match member.representability() {
        representability::Representability::FunctionItem(item) => item,
        representability::Representability::Invocation(plan) => plan.item(),
        _ => return None,
    };
    Some((impls.header(member.identity().implementation()?)?, item))
}

#[cfg(test)]
mod tests;
