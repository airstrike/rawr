//! A program's value where a crate's generic item takes a type parameter
//! bounded by an object-safe crate trait, as iced's `Element::new(widget:
//! impl Widget<..>)` takes a program's widget (#2698). Rustc instantiates
//! the item at the value's type. The runner can't hold an instance per
//! program type with no rebuild, so the parameter is the runner's one
//! stand-in for the trait (`rawr_identity::object::Pointer::StandIn`), which owns the
//! value and calls the member of its impl each method names, as the
//! trait's object does (`crossing::Object`). A parameter only a shared
//! borrow takes, as `&dyn Trait` read as `&impl Trait` is, is the trait's
//! object itself, lent for the call, and so is a trait's `Self` in a
//! method over it. A `&mut dyn Trait` input's is the object lent mutably,
//! as iced's `Operation::scrollable` takes a scrollable's own state, and
//! what the call changes is the program's value. A declared `&S` with
//! `S: Trait` is `Sized`, so the object can't fill it, and it keeps its
//! program type.
//!
//! Which impl members the value calls is known only once the body's types
//! are: each argument passes through an op that [`Parser::finish_stand_ins`]
//! fills, and the call's parameter and operand are rewritten there.

use super::op::{IntrinsicOperation, Op};
use super::ty::{Auto, Ty};
use super::{invariant, ParsedExpr, Parser};
use rawr_import_vocabulary::classify::representability::signature;
use rawr_resolve::Error;
use rawr_runtime::func::FnCallArgs;
use rawr_runtime::host::type_ref::Shape;
use rawr_runtime::{Dynamic, ImmutableString, RawrResult, Span};
use std::collections::BTreeMap;

/// An argument of a crate call that may fill its parameter as the
/// trait's stand-in, decided once the body's types are known.
pub(super) struct Pending {
    /// The op the argument passes through.
    op: usize,
    /// The crate call's op.
    call: usize,
    /// The argument's index among the call's operands.
    operand: usize,
    /// The parameter it fills, and the type the call infers for it.
    parameter: (ImmutableString, Ty),
    /// The trait the parameter is bounded by, at its arguments.
    bound: (ImmutableString, Box<[Ty]>),
    /// How the call takes the value.
    taken: Taken,
    span: Span,
}

/// How a crate call takes a value that may fill its parameter as the
/// trait's stand-in.
#[derive(Clone, Copy)]
enum Taken {
    /// By value, as `Element::new(widget: impl Widget<..>)` takes it.
    Owned,
    /// By a shared borrow, as a `&dyn Trait` input read as `&impl Trait`.
    Shared,
    /// By a `&mut` borrow, as iced's `Operation::scrollable` takes its
    /// `state: &mut dyn Scrollable`: the object is lent mutably for the
    /// call, and what the call changes is the program's value (D1113).
    Mutable,
}

/// A value of the program's type coerced to a native trait's object whose
/// arguments were still to be inferred where it was coerced, as iced's
/// `overlay::Element::new(Box::new(AutoScrollIcon { .. }))`, whose
/// `Message`, `Theme` and `Renderer` the `Vec` it is collected into
/// gives: its op is filled once the body's types are known
/// ([`Parser::finish_object_coercions`]).
pub(super) struct PendingObject {
    /// The op the value passes through.
    op: usize,
    /// The value's type.
    concrete: Ty,
    /// The object it is coerced to.
    object: Ty,
    span: Span,
}

/// The output of a program callable the program passes where a crate's
/// generic run from source takes a callable whose output a resident
/// generic takes at its bound's stand-in (D1200.1): the callable is
/// wrapped where it is passed, its output through an op that
/// [`Parser::finish_output_stand_ins`] fills once the body's types are
/// known, so the conversion is lowered with the callable (D1200.3).
pub(super) struct PendingOutput {
    /// The op the output passes through.
    op: usize,
    /// The callable's own output.
    concrete: Ty,
    /// The trait's object the stand-in is for.
    object: Ty,
    /// The callable's key, which names its conversion (`Coercion::output`).
    callable: ImmutableString,
    span: Span,
}

/// What the op of a [`Pending`] argument does: passes the value on as it
/// is, or as the trait's object, calling each method's member of its impl
/// by the method's name.
#[derive(Clone, Debug, Default, Hash, serde::Deserialize, serde::Serialize)]
pub(super) struct Coercion {
    members: Option<Box<[(ImmutableString, ImmutableString)]>>,
    /// The tag of a native value's type, which the stand-in holds by its
    /// row (`object::tag`, D1200.2).
    #[serde(default)]
    tag: Option<ImmutableString>,
    /// The key of the program callable whose output it converts, which
    /// names it in place of its members or tag: a wrapper a native holder
    /// keeps from an earlier generation calls it by that name, and finds
    /// the conversion of the type the callable gives now (D553.5, D1200.3).
    #[serde(default)]
    output: Option<ImmutableString>,
}

impl Coercion {
    /// The private function's name, one per set of members, or per
    /// program callable whose output it converts.
    pub(super) fn name(&self) -> String {
        match &self.output {
            Some(callable) => format!(
                "\0rawr.object.stand-in.output.{:016x}",
                rawr_runtime::program::schema::symbol_id(callable)
            ),
            None => format!(
                "\0rawr.object.stand-in.{:016x}",
                rawr_runtime::program::schema::symbol_id(self)
            ),
        }
    }

    /// The value `arguments[0]`, as the trait's object when the members
    /// are known.
    pub(super) fn invoke(&self, arguments: &mut FnCallArgs) -> RawrResult {
        let value = arguments
            .first_mut()
            .ok_or_else(|| invariant("a stand-in's argument lost its operand"))?
            .take();
        if let Some(tag) = &self.tag {
            let value = rawr_runtime::std_value::counted::value(&value).unwrap_or(value);
            return Ok(Dynamic::from(rawr_runtime::object::Coerced::new(
                value,
                tag.clone(),
            )));
        }
        let Some(members) = &self.members else {
            return Ok(value);
        };
        let value = rawr_runtime::std_value::counted::value(&value).unwrap_or(value);
        Ok(Dynamic::from(rawr_runtime::object::Program::coerced(
            value,
            members.iter().cloned().collect(),
        )))
    }
}

impl Parser<'_> {
    /// Each of `arguments` the call of `item` may pass as its trait's
    /// stand-in, passed through an op of its own: one whose parameter only
    /// it fills, by value, by shared borrow or as a `&mut dyn Trait`
    /// input's object, which no output names, and
    /// whose one bound is a crate trait the runner has a stand-in for. A
    /// value whose type is already known not to be the program's is left
    /// as it is. Each is that argument's index and its [`Pending`], whose
    /// call is still to be pushed.
    pub(super) fn stand_in_arguments(
        &mut self,
        item: &rawr_runtime::host::item::Definition,
        requirements: &[(ImmutableString, Ty, rawr_runtime::capability::Set)],
        arguments: &mut [ParsedExpr],
        call: Span,
    ) -> Result<Vec<(usize, Pending)>, Error> {
        let signature = item.signature();
        let relations = signature.relations();
        if item.imported_identity().is_none()
            || relations
                .iter()
                .all(|relation| relation.trait_identity().is_none())
        {
            return Ok(Vec::new());
        }
        let item_path = item.path();
        let owner = item_path
            .rsplit_once("::")
            .and_then(|(path, _)| self.models.host.type_owner(path))
            .or_else(|| self.models.host.item_owner(&item_path))
            .cloned();
        let mut parameters = requirements
            .iter()
            .map(|(name, ty, _)| (name.clone(), ty.clone()))
            .collect::<BTreeMap<_, _>>();
        let self_member = rawr_import_vocabulary::surface::member::declared(&item_path);
        let may_be_unsized = |name: &str| {
            signature::is_object_input(name)
                || self_member && *name == *signature::argument_impl_name(0)
        };
        let mut pending = Vec::new();
        for (position, declared) in signature.parameters().iter().enumerate() {
            let (name, taken) = match declared.shape() {
                Shape::Parameter(name) => (name.to_string(), Taken::Owned),
                // Only a parameter that may be unsized may be the object:
                // a borrowed object input's own, or a trait's `Self` in a
                // method over it. A declared `&S` is `Sized`.
                Shape::Reference {
                    mutable: false,
                    target,
                } => match target.shape() {
                    Shape::Parameter(name) if may_be_unsized(&name.to_string()) => {
                        (name.to_string(), Taken::Shared)
                    }
                    _ => continue,
                },
                // A `&mut dyn Trait` input's own, as iced's
                // `Operation::scrollable` takes `&mut dyn Scrollable`.
                Shape::Reference {
                    mutable: true,
                    target,
                } => match target.shape() {
                    Shape::Parameter(name) if signature::is_object_input(&name.to_string()) => {
                        (name.to_string(), Taken::Mutable)
                    }
                    _ => continue,
                },
                _ => continue,
            };
            let Some((relation, trait_name)) = self.stand_in_bound(relations, &name) else {
                skipped(|| {
                    (
                        item_path.to_string(),
                        name.clone(),
                        "no one bound on it is a trait with an object",
                    )
                });
                continue;
            };
            let mentions = signature
                .parameters()
                .iter()
                .chain([signature.output()])
                .filter(|ty| mentions(ty, &name))
                .count();
            if mentions != 1 || !self.models.native_trait(&trait_name) {
                skipped(|| {
                    (
                        item_path.to_string(),
                        name.clone(),
                        "its parameter is named more than once, or its trait isn't native",
                    )
                });
                continue;
            }
            let Some(argument) = arguments.get_mut(position) else {
                continue;
            };
            let filled = self.inference.resolve(&argument.ty);
            // A value lent `&mut` goes back to the program after the call
            // only where its type was the program's when the call was
            // read (`op::moved_input`), so a value still to be inferred
            // stays as it is.
            let known = match taken {
                Taken::Mutable => matches!(super::without_references(&filled), Ty::Script(..)),
                Taken::Owned | Taken::Shared => matches!(
                    super::without_references(&filled),
                    Ty::Script(..) | Ty::Infer(_)
                ),
            };
            if !known {
                skipped(|| {
                    (
                        item_path.to_string(),
                        name.clone(),
                        "its value is a native type",
                    )
                });
                continue;
            }
            let Some(ty) = parameters.get(name.as_str()).cloned() else {
                continue;
            };
            let mut trait_arguments = Vec::with_capacity(relation.arguments().len());
            for written in relation.arguments() {
                trait_arguments.push(self.pattern_type(
                    written,
                    &mut BTreeMap::new(),
                    &mut parameters,
                    (&item_path, call),
                    owner.as_ref(),
                )?);
            }
            let op = self.ops.len();
            let helper = self.push_op(Op::StandIn(Coercion::default()));
            if self.normalize_private_calls {
                let operand = self.materialize_in_place(argument, &format!("{helper}_arg_0"));
                argument.source = self.op_call(&helper, [operand]);
            } else {
                let source = std::mem::take(&mut argument.source);
                argument.source = self.op_call(&helper, [source]);
            }
            argument.source.cover(argument.span);
            pending.push((
                position,
                Pending {
                    op,
                    call: 0,
                    operand: 0,
                    parameter: (name.into(), ty),
                    bound: (trait_name, trait_arguments.into_boxed_slice()),
                    taken,
                    span: argument.span,
                },
            ));
        }
        Ok(pending)
    }

    /// The one bound of `relations` on the parameter `name` whose trait
    /// has an object, with the trait's path, where each other bound on it
    /// is that trait's or a supertrait's, which the trait's stand-in
    /// implements too: a provided method over a trait's `Self`
    /// (`surface::member`) bounds it by the trait and by each supertrait
    /// the trait's predicates name.
    fn stand_in_bound<'r>(
        &self,
        relations: &'r [rawr_runtime::host::signature::Relation],
        name: &str,
    ) -> Option<(&'r rawr_runtime::host::signature::Relation, ImmutableString)> {
        let bounds = relations
            .iter()
            .filter(|relation| relation.parameter() == name)
            .map(|relation| {
                let identity = relation.trait_identity()?;
                Some((relation, identity, self.models.host.trait_name(&identity)?))
            })
            .collect::<Option<Vec<_>>>()?;
        // A trait is its identity, whichever path spells it: the program's
        // `events::framed::Meta` or a hidden dependency's.
        bounds.iter().find_map(|(relation, identity, trait_name)| {
            let supertraits = rawr_runtime::host::path::Path::parse(trait_name)
                .ok()
                .and_then(|path| self.models.host.trait_header(&path))?
                .object()?;
            bounds
                .iter()
                .all(|(_, other, _)| {
                    other == identity
                        || supertraits
                            .iter()
                            .any(|(_, supertrait)| supertrait == other)
                })
                .then(|| (*relation, trait_name.clone()))
        })
    }

    /// Keep each of `pending`, the arguments [`Parser::stand_in_arguments`]
    /// passed through their ops, of the call pushed as the op `call`,
    /// whose operands start at `first` with the argument at index `0`.
    pub(super) fn keep_stand_ins(
        &mut self,
        pending: Vec<(usize, Pending)>,
        call: usize,
        first: usize,
    ) {
        for (position, mut kept) in pending {
            kept.call = call;
            kept.operand = first + position;
            self.pending_stand_ins.push(kept);
        }
    }

    /// Pass `value`, of the program's type `concrete`, through an op that
    /// makes it the native trait's object `object` once the body's types
    /// are known ([`PendingObject`]).
    pub(super) fn defer_object_coercion(
        &mut self,
        value: &mut ParsedExpr,
        concrete: Ty,
        object: Ty,
    ) {
        let op = self.ops.len();
        let helper = self.push_op(Op::StandIn(Coercion::default()));
        if self.normalize_private_calls {
            let operand = self.materialize_in_place(value, &format!("{helper}_arg_0"));
            value.source = self.op_call(&helper, [operand]);
        } else {
            let source = std::mem::take(&mut value.source);
            value.source = self.op_call(&helper, [source]);
        }
        value.source.cover(value.span);
        value.lvalue = None;
        self.pending_object_coercions.push(PendingObject {
            op,
            concrete,
            object,
            span: value.span,
        });
    }

    /// Fill each [`PendingObject`]'s op with the member of the value's impl
    /// each of the trait's methods calls, now that the object's arguments
    /// are known. rustc's unsizing holds only where the program writes an
    /// impl of the trait for the value's type, so one it doesn't is
    /// refused as a coercion rawr doesn't make yet.
    pub(super) fn finish_object_coercions(&mut self) -> Result<(), Error> {
        for pending in std::mem::take(&mut self.pending_object_coercions) {
            let PendingObject {
                op,
                concrete,
                object,
                span,
            } = pending;
            let Ty::Dyn(trait_name, bindings, _) = self.inference.resolve(&object) else {
                return Err(Error::LoweringUnavailable {
                    item: "<a trait object's coercion>".into(),
                    body: span,
                });
            };
            let arguments = super::generics::dyn_arguments(&bindings);
            let Some(members) =
                self.native_object_members(&concrete, (&trait_name, &arguments), span)?
            else {
                return Err(Error::UnsupportedNominalSyntax {
                    construct: rawr_resolve::Unsupported::said(format!(
                        "coercing `{}` to the native trait object `{}` is not supported yet",
                        self.inference.resolve(&concrete).name(&self.models),
                        self.inference.resolve(&object).name(&self.models)
                    )),
                    source: span,
                });
            };
            self.ops[op] = Op::StandIn(Coercion {
                members: Some(members.into_boxed_slice()),
                tag: None,
                output: None,
            });
        }
        Ok(())
    }

    /// Fill each pending argument's op, now that the body's types are
    /// known: a value of the program's own type with an impl of the trait
    /// becomes the trait's object, and its call's parameter the trait's
    /// stand-in, or the object itself where a shared borrow takes it. Any
    /// other value passes as it is.
    pub(super) fn finish_stand_ins(&mut self) -> Result<(), Error> {
        for pending in std::mem::take(&mut self.pending_stand_ins) {
            let Pending {
                op,
                call,
                operand,
                parameter: (parameter, ty),
                bound: (trait_name, arguments),
                taken,
                span,
            } = pending;
            let ty = self.inference.resolve(&ty);
            // A marked type of a native root's is the stand-in rawr's copy
            // of its crate declares for it (#1264); any other type of the
            // program's is the trait's one stand-in, so a new one builds no
            // runner.
            if !matches!(ty, Ty::Script(..))
                || self.models.native_root && self.native_object_owner(&ty, &trait_name).is_some()
            {
                continue;
            }
            // The body's own bound on the value's type fixes what the call
            // leaves open, as `item: impl Diffed<Note>` gives `M` of
            // `visited<M>(item: impl Diffed<M>)`.
            if let Some(header) = rawr_runtime::host::path::Path::parse(&trait_name)
                .ok()
                .and_then(|path| self.models.host.trait_header(&path).cloned())
            {
                self.fix_by_param_env(&ty, header.identity(), &arguments);
            }
            let arguments = arguments
                .iter()
                .map(|argument| self.inference.resolve(argument))
                .collect::<Vec<_>>();
            let Some(members) = self.native_object_members(&ty, (&trait_name, &arguments), span)?
            else {
                skipped(|| {
                    (
                        trait_name.to_string(),
                        parameter.to_string(),
                        "the program has no impl of the trait for the value's type",
                    )
                });
                continue;
            };
            let object = Ty::Dyn(
                trait_name,
                arguments
                    .into_iter()
                    .enumerate()
                    .map(|(index, argument)| (index.to_string().into(), argument))
                    .collect(),
                Auto::Unknown,
            );
            let Some(Op::Intrinsic { operation }) = self.ops.get_mut(call) else {
                return Err(Error::LoweringUnavailable {
                    item: "<a stand-in's call>".into(),
                    body: span,
                });
            };
            let IntrinsicOperation {
                requirements,
                operands,
                stand_ins,
                coerced,
                lent,
                ..
            } = &mut **operation;
            if let Some((_, required, _)) = requirements
                .iter_mut()
                .find(|(name, ..)| *name == parameter)
            {
                *required = object.clone();
            }
            if let Some((given, ..)) = operands.get_mut(operand) {
                *given = match taken {
                    Taken::Owned => Ty::Boxed(Box::new(object)),
                    Taken::Shared | Taken::Mutable => Ty::Reference {
                        mutable: matches!(taken, Taken::Mutable),
                        target: Box::new(object),
                    },
                };
            }
            let mut named = std::mem::take(coerced).into_vec();
            named.push(parameter.clone());
            *coerced = named.into_boxed_slice();
            if matches!(taken, Taken::Mutable) {
                *lent = lent.saturating_add(1);
            }
            if matches!(taken, Taken::Owned) {
                let mut named = std::mem::take(stand_ins).into_vec();
                named.push(parameter);
                *stand_ins = named.into_boxed_slice();
            }
            self.ops[op] = Op::StandIn(Coercion {
                members: Some(members.into_boxed_slice()),
                tag: None,
                output: None,
            });
        }
        Ok(())
    }
}

impl Parser<'_> {
    /// The trait object a program callable's output crosses as where the
    /// program passes the callable for `generic`, a parameter of a crate
    /// function run from source bounded by a crate trait the crate
    /// implements for every callable of one signature, as `view: impl
    /// ViewFn<..>` is by `impl<T: Fn(&S) -> W, W: Widget<..>> ViewFn<..>
    /// for T` (D1200.1): the object of the impl's one bound on `W`, a
    /// native trait with a stand-in, at the arguments `substitution` gives
    /// the call, where the impl's trait's arguments don't name `W`.
    /// `None` elsewhere.
    pub(super) fn output_stand_in(
        &mut self,
        generic: &rawr_resolve::item::Generic,
        substitution: &BTreeMap<ImmutableString, Ty>,
        call: Span,
    ) -> Result<Option<Ty>, Error> {
        for bound in generic.crate_bounds.iter() {
            let Some(trait_path) = bound.opaque_trait() else {
                continue;
            };
            let Some(header) = rawr_runtime::host::path::Path::parse(trait_path)
                .ok()
                .and_then(|path| self.models.host.trait_header(&path).cloned())
            else {
                continue;
            };
            let given = bound
                .opaque_arguments()
                .into_iter()
                .map(|argument| {
                    super::generics::instantiate(&Ty::from_resolved(argument), substitution)
                })
                .collect::<Vec<_>>();
            let host = self.models.host.clone();
            let owner = host.type_owner(trait_path).cloned();
            for implementation in host.impl_headers(header.identity()) {
                if let Some(object) =
                    self.callable_output_object(implementation, &given, owner.as_ref(), call)?
                {
                    return Ok(Some(object));
                }
            }
            skipped(|| {
                (
                    trait_path.to_owned(),
                    generic.name.text.to_string(),
                    "no impl of its trait for every callable gives an output a stand-in takes",
                )
            });
        }
        Ok(None)
    }

    /// The object of the stand-in the output of the callable
    /// `implementation` is for crosses as, where its trait is at `given`:
    /// the impl is for its parameter `T`, and the one bound on another of
    /// its parameters, which its trait's arguments don't name, is a native
    /// trait with a stand-in.
    fn callable_output_object(
        &mut self,
        implementation: &rawr_runtime::host::facade::ImplHeader,
        given: &[Ty],
        owner: Option<&rawr_runtime::host::facade::Dependency>,
        call: Span,
    ) -> Result<Option<Ty>, Error> {
        let Shape::Parameter(callable) = implementation.self_type().shape() else {
            return Ok(None);
        };
        let callable = callable.to_string();
        let bounded = |bound: &rawr_runtime::host::facade::ImplBound| match bound.ty().shape() {
            Shape::Parameter(name) => Some(name.to_string()),
            _ => None,
        };
        if implementation.arguments().len() != given.len()
            || !implementation
                .bounds()
                .iter()
                .any(|bound| bounded(bound).is_some_and(|name| name == callable))
        {
            return Ok(None);
        }
        // The output's parameter: bounded, and named by neither the
        // callable nor the trait's arguments.
        let output = |bound: &&rawr_runtime::host::facade::ImplBound| {
            bounded(bound).is_some_and(|name| {
                name != callable
                    && !implementation
                        .arguments()
                        .iter()
                        .any(|argument| mentions(argument, &name))
            })
        };
        let mut outputs = implementation.bounds().iter().filter(output);
        let (Some(bound), None) = (outputs.next(), outputs.next()) else {
            // Rule C at this position (D1200.4): the stand-in answers its
            // one trait alone, so a second bound on the output, as `Any`
            // observes its identity, `Default` makes it from no value and
            // `Clone` copies it, keeps the revealed type.
            return Ok(None);
        };
        let Some(trait_name) = self.models.host.trait_name(&bound.trait_identity()) else {
            return Ok(None);
        };
        let objected = rawr_runtime::host::path::Path::parse(&trait_name)
            .ok()
            .and_then(|path| self.models.host.trait_header(&path))
            .is_some_and(|header| header.object().is_some());
        if !objected || !self.models.native_trait(&trait_name) {
            return Ok(None);
        }
        // The impl's parameters at this call: its trait's arguments are
        // the call's bound's.
        let mut parameters = implementation
            .parameters()
            .iter()
            .map(|name| (name.clone(), self.inference.fresh()))
            .collect::<BTreeMap<_, _>>();
        let checkpoint = self.inference.checkpoint();
        for (written, given) in implementation.arguments().iter().zip(given) {
            let written =
                self.instantiate_host_type(written, &mut parameters, "impl", call, owner, None)?;
            if !self.unify_type(&written, given) {
                self.inference.rollback(checkpoint);
                return Ok(None);
            }
        }
        self.inference.commit(checkpoint);
        let mut bindings = Vec::with_capacity(bound.arguments().len());
        for (index, argument) in bound.arguments().iter().enumerate() {
            let argument =
                self.instantiate_host_type(argument, &mut parameters, "impl", call, owner, None)?;
            bindings.push((ImmutableString::from(index.to_string()), argument));
        }
        Ok(Some(Ty::Dyn(
            trait_name,
            bindings.into_boxed_slice(),
            Auto::StandIn,
        )))
    }

    /// `callable`, a program function or closure whose output crosses as
    /// the stand-in of `object` (D1200.1), as the closure `|a, ..|
    /// callable(a, ..)` whose output passes through the conversion, lowered
    /// with the closure, so the frame that takes it lowers the same
    /// whatever type the callable gives (D1200.3).
    pub(super) fn through_stand_in(
        &mut self,
        callable: ParsedExpr,
        inputs: &[Ty],
        object: Ty,
    ) -> Result<ParsedExpr, Error> {
        if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
            eprintln!(
                "rawr: a callable's output crosses as the stand-in of `{}` (D1200.1)",
                object.name(&self.models)
            );
        }
        // The callable, by its item where it names one, else as the
        // program writes it, and the trait: the key its conversion is named
        // by, the same in each generation, so a wrapper an earlier
        // generation made converts what the callable gives now (D553.5,
        // D1200.3). A function's lowered text changes with its output, as
        // a view's call opens a region only while its output borrows.
        let callable_key = match self.inference.resolve(&callable.ty) {
            Ty::FnItem { key, .. } => format!("{key:?}"),
            _ => callable.source.as_str().to_owned(),
        };
        let key = match &object {
            Ty::Dyn(trait_name, ..) => format!("{callable_key} as {trait_name}"),
            _ => callable_key,
        };
        // The trait's arguments are the callable's written bound's, the
        // trait's defaults filled in, as rustc knows its output by that
        // bound alone: a view written `-> impl Widget<Message>` gives the
        // default renderer whatever type it gives, though a button's impl
        // is a widget of every renderer (D907).
        if let (Ty::Dyn(trait_name, bindings, _), Ty::FnItem { key, .. }) =
            (&object, self.inference.resolve(&callable.ty))
            && let Some(written) = self.written_callable_output(&key)
            && let Some(header) = rawr_runtime::host::path::Path::parse(trait_name)
                .ok()
                .and_then(|path| self.models.host.trait_header(&path).cloned())
        {
            let arguments = super::generics::dyn_arguments(bindings);
            self.take_written_arguments(written, &BTreeMap::new(), header.identity(), &arguments);
        }
        self.stand_in_output = Some((object, key.into()));
        let wrapped = self.fn_pointer_closure(callable, inputs);
        self.stand_in_output = None;
        wrapped
    }

    /// Pass `body`, the output of a closure [`Parser::through_stand_in`]
    /// makes of the callable `callable` keys, through an op that makes it
    /// the stand-in of `object` once the body's types are known
    /// ([`PendingOutput`]).
    pub(super) fn output_through_stand_in(
        &mut self,
        body: &mut ParsedExpr,
        object: Ty,
        callable: ImmutableString,
    ) {
        // The callable's own output fixes what the object's arguments
        // leave open, as rustc proves `W: Widget<Message, Theme,
        // Renderer>` of the impl at the output's type: a `Column`'s impl
        // gives its theme and renderer.
        if let Ty::Dyn(trait_name, bindings, _) = self.inference.resolve(&object)
            && let Some(header) = rawr_runtime::host::path::Path::parse(&trait_name)
                .ok()
                .and_then(|path| self.models.host.trait_header(&path).cloned())
        {
            let arguments = super::generics::dyn_arguments(&bindings);
            let concrete = self.inference.resolve(&body.ty);
            let owner = self.models.host.type_owner(&trait_name).cloned();
            let checkpoint = self.inference.checkpoint();
            match self.select_impl(&concrete, header.identity(), &arguments, owner.as_ref(), 0) {
                Ok(()) => self.inference.commit(checkpoint),
                Err(_) => {
                    self.inference.rollback(checkpoint);
                    self.fix_by_param_env(&concrete, header.identity(), &arguments);
                }
            }
        }
        let op = self.ops.len();
        let helper = self.push_op(Op::StandIn(Coercion::default()));
        if self.normalize_private_calls {
            let operand = self.materialize_in_place(body, &format!("{helper}_arg_0"));
            body.source = self.op_call(&helper, [operand]);
        } else {
            let source = std::mem::take(&mut body.source);
            body.source = self.op_call(&helper, [source]);
        }
        body.source.cover(body.span);
        body.lvalue = None;
        self.pending_outputs.push(PendingOutput {
            op,
            concrete: std::mem::replace(&mut body.ty, Ty::Boxed(Box::new(object.clone()))),
            object,
            callable,
            span: body.span,
        });
    }

    /// Fill each [`PendingOutput`]'s op, now that the body's types are
    /// known: a value of the program's type, or of a crate's type run from
    /// source, becomes the trait's object, which calls its impl's members;
    /// a native value is tagged with its type, whose row the runner's
    /// stand-in holds it by, and the row is the body's use (D1200.2).
    pub(super) fn finish_output_stand_ins(&mut self) -> Result<(), Error> {
        for pending in std::mem::take(&mut self.pending_outputs) {
            let PendingOutput {
                op,
                concrete,
                object,
                callable,
                span,
            } = pending;
            let concrete = self.inference.resolve(&concrete);
            let object = self.inference.resolve(&object);
            let Ty::Dyn(trait_name, bindings, _) = &object else {
                return Err(Error::LoweringUnavailable {
                    item: "<a callable's stand-in>".into(),
                    body: span,
                });
            };
            let arguments = super::generics::dyn_arguments(bindings)
                .iter()
                .map(|argument| self.inference.resolve(argument))
                .collect::<Vec<_>>();
            let refused = |this: &Self, why: &str| Error::UnsupportedNominalSyntax {
                construct: rawr_resolve::Unsupported::said(format!(
                    "a callable's output `{}` crossing as the stand-in of `{}`: {why}",
                    concrete.name(&this.models),
                    object.name(&this.models)
                )),
                source: span,
            };
            let coercion = if matches!(concrete, Ty::Script(..)) {
                let Some(members) =
                    self.native_object_members(&concrete, (trait_name, &arguments), span)?
                else {
                    return Err(refused(self, "the program has no impl of the trait for it"));
                };
                Coercion {
                    members: Some(members.into_boxed_slice()),
                    tag: None,
                    output: Some(callable),
                }
            } else {
                let stand_in = super::surface::instance_surface_type(
                    &self.inference,
                    &self.models,
                    &Ty::Boxed(Box::new(object.clone())),
                );
                let hidden =
                    super::surface::instance_surface_type(&self.inference, &self.models, &concrete);
                let (Some(stand_in), Some(hidden)) = (stand_in, hidden) else {
                    return Err(refused(self, "a crate's signature can't name it"));
                };
                let Some(tag) =
                    rawr_import_vocabulary::classify::representability::object::tag(&hidden)
                else {
                    return Err(refused(self, "the runner tags no value of it"));
                };
                if self.imported.is_some() {
                    self.stand_in_row(&trait_name.clone(), stand_in, hidden, span)?;
                }
                Coercion {
                    members: None,
                    tag: Some(tag.into()),
                    output: Some(callable),
                }
            };
            self.ops[op] = Op::StandIn(coercion);
        }
        Ok(())
    }
}

/// Whether `function`'s body only hands its parameter `name` on, as an
/// argument of the calls it makes, as iced's `run` hands `view` to
/// `application(..)`, and never calls it or a method of it, as a body
/// that runs `view.view(&state)` does (D1200.1). Any other use, a binding
/// or a borrow of it, says no.
pub(super) fn hands_on(function: &rawr_resolve::item::Function, name: &str) -> bool {
    use rawr_runtime::item::BodyTokenKind as Token;
    let tokens = function.body.syntax.tokens();
    let mut handed = false;
    for (index, token) in tokens.iter().enumerate() {
        if !matches!(token.kind(), Token::Identifier(identifier) if identifier == name) {
            continue;
        }
        let before = index
            .checked_sub(1)
            .and_then(|before| tokens.get(before))
            .map(rawr_runtime::item::BodyToken::kind);
        // A field or a path's segment of that name is another item.
        if matches!(before, Some(Token::Dot | Token::DoubleColon)) {
            continue;
        }
        let after = tokens
            .get(index + 1)
            .map(rawr_runtime::item::BodyToken::kind);
        match (before, after) {
            (Some(Token::LeftParen | Token::Comma), Some(Token::Comma | Token::RightParen)) => {
                handed = true;
            }
            _ => return false,
        }
    }
    handed
}

/// Says, under `RAWR_VERBOSE=1`, why an argument passes as it is rather
/// than as its trait's stand-in: `said` gives the item, its parameter and
/// why, made only when the log is verbose (D1156.1).
fn skipped(said: impl FnOnce() -> (String, String, &'static str)) {
    if std::env::var_os("RAWR_VERBOSE").is_some_and(|verbose| verbose == "1") {
        let (item, parameter, why) = said();
        eprintln!("rawr: {item}'s `{parameter}` is no stand-in: {why}");
    }
}

/// `surface`, the crate type a call's parameter `name` is, as the trait's
/// stand-in where `stand_ins` names the parameter.
pub(super) fn standing_in(
    surface: rawr_import_vocabulary::classify::representability::convert::Type,
    name: &str,
    stand_ins: &[ImmutableString],
) -> rawr_import_vocabulary::classify::representability::convert::Type {
    use rawr_import_vocabulary::classify::representability::convert;
    match surface {
        convert::Type::Object(made) if stand_ins.iter().any(|stand_in| stand_in == name) => {
            convert::Type::Object(Box::new(
                made.behind(rawr_identity::object::Pointer::StandIn),
            ))
        }
        surface => surface,
    }
}

/// Whether `ty` names the type parameter `name`, at any depth.
fn mentions(ty: &rawr_runtime::host::type_ref::Type, name: &str) -> bool {
    let any =
        |types: &[rawr_runtime::host::type_ref::Type]| types.iter().any(|ty| mentions(ty, name));
    match ty.shape() {
        Shape::Parameter(parameter) => parameter.to_string() == name,
        Shape::Unit | Shape::Builtin(_) => false,
        #[cfg(feature = "rust-import")]
        Shape::Constant(_) => false,
        Shape::Tuple(members) | Shape::Keyed(_, members) => any(members),
        Shape::Registered { arguments, .. } | Shape::External { arguments, .. } => any(arguments),
        #[cfg(feature = "rust-import")]
        Shape::Imported { arguments, .. } => any(arguments),
        #[cfg(feature = "rust-import")]
        Shape::Object(object) => any(object.arguments()),
        #[cfg(feature = "rust-import")]
        Shape::Projection(projection) => mentions(projection.base(), name),
        Shape::Array { element, .. }
        | Shape::Option(element)
        | Shape::Iter(element)
        | Shape::Range(element)
        | Shape::Boxed(element)
        | Shape::Counted(_, element)
        | Shape::Weak(_, element)
        | Shape::JoinHandle(element)
        | Shape::Cell(_, element)
        | Shape::RangeInclusive(element)
        | Shape::Reference {
            target: element, ..
        } => mentions(element, name),
        Shape::Result(ok, err) => mentions(ok, name) || mentions(err, name),
        Shape::Callable { input, output } => mentions(input, name) || mentions(output, name),
        #[cfg(feature = "rust-import")]
        Shape::ImportedFunctionItem { input, output } => {
            mentions(input, name) || mentions(output, name)
        }
    }
}
