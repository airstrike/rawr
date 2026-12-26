//! The instances a runner holds at a trait's stand-in before any program
//! value needs them (D1156.3). A from-source value that fills `T: Trait` of
//! a resident generic crosses as the runner's one stand-in for the trait
//! (`rawr_identity::object::Pointer::StandIn`, D1156.2), so a save that hands one to
//! `column!`'s `Widget::boxed` needs `boxed` at the stand-in. The floor
//! holds it from the start: each generic instance the program uses
//! natively is held again with each parameter a stand-in could fill at the
//! stand-in, its other arguments as the program's use has them.
//!
//! A program's own type that fills a resident generic crosses as the
//! runner's class, so the floor also holds each trait impl member of each
//! nameable generic type at the class ([`configured`]): `.into()` of a
//! widget into an `Element` at the program's `Message` is iced's
//! `From<Text> for Element<Message>` there. That set reads the crates'
//! signatures alone, so it is a function of the configuration (D1158.2).

use std::collections::BTreeMap;

use rawr_import_vocabulary::classify::representability::{
    self, callable, convert, object, signature,
};

/// Whether `ty` is a trait's stand-in (D1156.2).
pub(crate) fn is_stand_in(ty: &convert::Type) -> bool {
    matches!(ty, convert::Type::Object(object)
        if object.pointer() == rawr_identity::object::Pointer::StandIn)
}

/// Where a stand-in fills a type argument of an instance
/// ([`Traits::positions`]).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Filled {
    /// The value the item takes by value at the parameter.
    Value,
    /// The output of the callable the item takes at its `input`, which a
    /// program's function or closure fills (D1200.1).
    Output { input: u32 },
}

/// The traits of a contract a stand-in implements: each one whose methods
/// all cross (`Outputs::object`), with the supertraits its stand-in
/// implements beside it, by identity.
pub(crate) struct Traits(BTreeMap<[u8; 32], Box<[[u8; 32]]>>);

impl Traits {
    /// Each trait of `contract` with a stand-in.
    pub(crate) fn of(contract: &crate::contract::Contract<crate::contract::Classified>) -> Self {
        let mut traits = BTreeMap::new();
        for outcome in contract.outcomes() {
            let Some(outputs) = outcome
                .outputs()
                .filter(|outputs| outputs.object().is_some())
            else {
                continue;
            };
            let Some(definition) = outcome.identity().definition() else {
                continue;
            };
            let supertraits = outputs
                .supertraits()
                .iter()
                .map(|supertrait| *supertrait.identity())
                .collect();
            traits.insert(*definition.as_bytes(), supertraits);
        }
        Self(traits)
    }

    /// Each type argument of `types`, an instance of `item`, that a
    /// stand-in could fill, by its position among the type arguments, with
    /// the stand-in it would be and where it fills it: a parameter whose
    /// bounds are one trait with a stand-in and that trait's supertraits,
    /// which the item takes by value in one input and names nowhere else,
    /// as `Element::new(widget: impl Widget<M, T, R>)` and `Widget::boxed`'s
    /// `Self` are, or which is the output of one of its callables and named
    /// nowhere else, as the `W` iced's `application(.., view: impl
    /// ViewFn<..>)` reads its view's `Fn(&State) -> W` as (D1200.1). A type
    /// argument that is already an object is none.
    pub(crate) fn positions(
        &self,
        item: &callable::Item,
        types: &[convert::Type],
    ) -> Vec<(usize, convert::Type, Filled)> {
        let signature = item.signature();
        let calls = item
            .call()
            .into_iter()
            .chain(item.crossings())
            .collect::<Vec<_>>();
        let given = |index: u32| {
            let position = type_position(signature, index)?;
            types.get(position).cloned()
        };
        let mut found = Vec::new();
        for (position, parameter) in signature
            .parameters()
            .iter()
            .filter(|parameter| parameter.kind() == signature::Kind::Type)
            .enumerate()
        {
            if !parameter.bounds().is_empty()
                || types
                    .get(position)
                    .is_none_or(|ty| matches!(ty, convert::Type::Object(_)))
            {
                continue;
            }
            let filled = if taken_once(signature, parameter.index()) {
                Filled::Value
            } else if let Some(input) = output_once(signature, &calls, parameter.index()) {
                Filled::Output { input }
            } else {
                continue;
            };
            let Some(relation) = self.bound(signature, parameter.index()) else {
                continue;
            };
            let Some(trait_identity) = relation.trait_identity() else {
                continue;
            };
            let Some(arguments) = relation
                .arguments()
                .iter()
                .map(|argument| argument.with_parameters(&given))
                .collect::<Option<Box<[_]>>>()
            else {
                continue;
            };
            let made = object::Object::new(
                rawr_identity::object::Pointer::StandIn,
                rawr_identity::Definition::authenticated(trait_identity),
                arguments,
                Vec::new(),
            );
            found.push((position, convert::Type::Object(Box::new(made)), filled));
        }
        found
    }

    /// The one bound on the parameter `index` whose trait has a stand-in,
    /// where every other bound on it is that trait's supertrait, which the
    /// stand-in implements too.
    fn bound<'s>(
        &self,
        signature: &'s signature::Signature,
        index: u32,
    ) -> Option<&'s signature::Relation> {
        let bounds = signature
            .relations()
            .iter()
            .filter(|relation| relation.parameter() == index)
            .collect::<Vec<_>>();
        let identities = bounds
            .iter()
            .map(|relation| relation.trait_identity())
            .collect::<Option<Vec<_>>>()?;
        bounds.iter().copied().find(|relation| {
            let Some(supertraits) = relation
                .trait_identity()
                .and_then(|identity| self.0.get(&identity))
            else {
                return false;
            };
            identities.iter().all(|identity| {
                relation.trait_identity() == Some(*identity) || supertraits.contains(identity)
            })
        })
    }
}

/// Each trait impl member of each generic type the contract names, with
/// the type arguments it takes where each of the type's own parameters
/// that has a default takes it and each that has none takes the class, as
/// a program's value of its own type fills it (D1156.3): iced's
/// `From<Text<'a, Theme, Renderer>> for Element<'a, Message, Theme,
/// Renderer>` at the class's `Message` and the defaulted `Theme` and
/// `Renderer`. A member whose every type parameter isn't one of its type's
/// arguments, or that takes a callable or a constant, has none, and so
/// does one the class fills nothing of.
pub(crate) fn configured<'contract>(
    contract: &'contract crate::contract::Contract<crate::contract::Classified>,
) -> Vec<(crate::classify::Outcome<'contract>, Box<[convert::Type]>)> {
    let mut found = Vec::new();
    for outcome in contract.outcomes() {
        let parameters = match outcome.representability() {
            representability::Representability::Struct(plan) => plan.parameters(),
            representability::Representability::Enum(plan) => plan.parameters(),
            _ => continue,
        };
        let Some(definition) = outcome.identity().definition() else {
            continue;
        };
        // Each type parameter's default, when it names no parameter.
        let defaults = parameters
            .iter()
            .filter(|parameter| parameter.kind() == signature::Kind::Type)
            .map(|parameter| {
                parameter
                    .default()
                    .filter(|default| default.with_parameters(&|_| None).is_some())
                    .cloned()
            })
            .collect::<Vec<_>>();
        if defaults.is_empty() {
            continue;
        }
        for implementation in outcome.implementations() {
            for member in implementation.associated() {
                if member.trait_of().is_none() {
                    continue;
                }
                // An invocation's instance at the class is one the
                // generator can't write: it names the class by no path.
                let representability::Representability::FunctionItem(item) =
                    member.representability()
                else {
                    continue;
                };
                let signature = item.form(None, false, false).signature();
                if let Some(types) = classed(signature, definition, &defaults) {
                    found.push((member, types));
                }
            }
        }
    }
    found
}

/// The runner's class: a script type of no path, which coverage keys
/// every program type the runner holds as its proxy by.
fn class() -> convert::Type {
    convert::Type::Script {
        path: Box::default(),
        arguments: Box::default(),
        holder: convert::Holder::Proxy,
    }
}

/// The type arguments of `signature` where each of its type parameters is
/// an argument of the type `definition`, at that argument's default or
/// the class ([`configured`]). `None` when one is none of the type's
/// arguments, two places give one apart, or none takes the class.
fn classed(
    signature: &signature::Signature,
    definition: rawr_identity::Definition,
    defaults: &[Option<convert::Type>],
) -> Option<Box<[convert::Type]>> {
    if signature
        .parameters()
        .iter()
        .any(|parameter| parameter.kind() != signature::Kind::Type)
    {
        return None;
    }
    let mut lists = Vec::new();
    for ty in signature.inputs().iter().chain([signature.output()]) {
        arguments_of(ty, definition, &mut lists);
    }
    let mut taken = BTreeMap::<u32, convert::Type>::new();
    for arguments in lists {
        if arguments.len() != defaults.len() {
            return None;
        }
        for (argument, default) in arguments.iter().zip(defaults) {
            let convert::Type::Parameter(index) = argument else {
                continue;
            };
            let given = default.clone().unwrap_or_else(class);
            if taken
                .insert(*index, given.clone())
                .is_some_and(|known| known != given)
            {
                return None;
            }
        }
    }
    let types = signature
        .parameters()
        .iter()
        .map(|parameter| taken.get(&parameter.index()).cloned())
        .collect::<Option<Box<[_]>>>()?;
    types.contains(&class()).then_some(types)
}

/// Into `found`, the arguments of each use of the type `definition` in
/// `ty`, at any depth but inside a trait object, whose arguments are its
/// own.
fn arguments_of<'t>(
    ty: &'t convert::Type,
    definition: rawr_identity::Definition,
    found: &mut Vec<&'t [convert::Type]>,
) {
    use convert::Type;
    match ty {
        Type::Nominal {
            definition: named,
            arguments,
        } => {
            if *named == definition {
                found.push(arguments);
            }
            for ty in arguments {
                arguments_of(ty, definition, found);
            }
        }
        Type::Script { arguments, .. } | Type::Tuple(arguments) => {
            for ty in arguments {
                arguments_of(ty, definition, found);
            }
        }
        Type::Option(inner)
        | Type::Sequence { element: inner, .. }
        | Type::ConstArray { element: inner, .. }
        | Type::Borrowed { ty: inner, .. }
        | Type::Range(inner)
        | Type::ProfileMessage { payload: inner, .. }
        | Type::Projection { base: inner, .. } => arguments_of(inner, definition, found),
        Type::Result(first, second)
        | Type::FunctionItem {
            input: first,
            output: second,
        } => {
            arguments_of(first, definition, found);
            arguments_of(second, definition, found);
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

/// The position among `signature`'s type parameters of the one at `index`.
pub(super) fn type_position(signature: &signature::Signature, index: u32) -> Option<usize> {
    signature
        .parameters()
        .iter()
        .filter(|parameter| parameter.kind() == signature::Kind::Type)
        .position(|parameter| parameter.index() == index)
}

/// Whether `signature` takes the parameter `index` by value in one input
/// and names it nowhere else, so a stand-in filling it changes no other
/// type the call names.
fn taken_once(signature: &signature::Signature, index: u32) -> bool {
    let by_value = signature
        .inputs()
        .iter()
        .filter(|input| matches!(input, convert::Type::Parameter(named) if *named == index))
        .count();
    by_value == 1 && named(signature.inputs().iter().chain([signature.output()]), index) == 1
}

/// The input of `signature` that takes the callable of `calls` whose
/// output is the parameter `index`, when the item names that parameter
/// nowhere else: not in an input, its output or another callable's inputs
/// or output, so a stand-in filling it changes no other type the call
/// names but an opaque output's capture, and the program's function or
/// closure gives the stand-in (D1200.1). The callable is taken by value or borrowed, as a trait's
/// `&self` over a callable `Self` is.
fn output_once(
    signature: &signature::Signature,
    calls: &[&callable::Call],
    index: u32,
) -> Option<u32> {
    let mut outputs = calls
        .iter()
        .filter(|call| matches!(call.output(), convert::Type::Parameter(named) if *named == index));
    let call = outputs.next()?;
    let types = signature.inputs().iter().chain([signature.output()]).chain(
        calls
            .iter()
            .flat_map(|call| call.inputs().iter().chain([call.output()])),
    );
    // An opaque output captures every parameter, as `application(..)`'s
    // `Application<impl Program<..>>` does, and the program knows it by
    // its bounds alone, so a stand-in there changes no type it names.
    let mut captured = Vec::new();
    for opaque in signature.opaques() {
        let definition = rawr_identity::Definition::authenticated(*opaque.definition());
        arguments_of(signature.output(), definition, &mut captured);
    }
    let captured = named(captured.into_iter().flatten(), index);
    if outputs.next().is_some() || named(types, index) != captured + 1 {
        return None;
    }
    let input = signature.inputs().iter().position(|input| {
        let input = match input {
            convert::Type::Borrowed { ty, .. } => ty,
            input => input,
        };
        matches!(input, convert::Type::Parameter(named) if *named == call.parameter())
    })?;
    u32::try_from(input).ok()
}

/// How many times `types` name the parameter `index`, at any depth.
fn named<'t>(types: impl Iterator<Item = &'t convert::Type>, index: u32) -> usize {
    let named = std::cell::Cell::new(0_usize);
    let counted = |found: u32| {
        if found == index {
            named.set(named.get() + 1);
        }
        Some(convert::Type::Parameter(found))
    };
    for ty in types {
        let _ = ty.with_parameters(&counted);
    }
    named.get()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Widget<M, T, R>`'s identity, a trait with a stand-in.
    const WIDGET: [u8; 32] = [7; 32];

    fn nominal(byte: u8) -> convert::Type {
        convert::Type::Nominal {
            definition: rawr_identity::Definition::authenticated([byte; 32]),
            arguments: Box::default(),
        }
    }

    /// `fn boxed<M, T, R, S: Widget<M, T, R>>(widget: S) -> output`.
    fn boxed(output: convert::Type) -> signature::Signature {
        let parameters = ["M", "T", "R", "S"]
            .into_iter()
            .zip(0..)
            .map(|(name, index)| {
                signature::Parameter::new(index, name.into(), signature::Kind::Type)
            })
            .collect();
        let bound = signature::Relation::new(
            3,
            Box::new([
                convert::Type::Parameter(0),
                convert::Type::Parameter(1),
                convert::Type::Parameter(2),
            ]),
            std::sync::Arc::default(),
        )
        .of_trait(WIDGET);
        signature::Signature::new(parameters, Box::new([convert::Type::Parameter(3)]), output)
            .with_relations(Box::new([bound]))
    }

    /// `fn from(text: Text<T, R>) -> Element<M, T, R>`, iced's `From`
    /// impl of a widget into an element.
    fn from() -> signature::Signature {
        let parameters = ["M", "T", "R"]
            .into_iter()
            .zip(0..)
            .map(|(name, index)| {
                signature::Parameter::new(index, name.into(), signature::Kind::Type)
            })
            .collect();
        let text = convert::Type::Nominal {
            definition: rawr_identity::Definition::authenticated([8; 32]),
            arguments: Box::new([convert::Type::Parameter(1), convert::Type::Parameter(2)]),
        };
        let element = convert::Type::Nominal {
            definition: rawr_identity::Definition::authenticated([9; 32]),
            arguments: Box::new([
                convert::Type::Parameter(0),
                convert::Type::Parameter(1),
                convert::Type::Parameter(2),
            ]),
        };
        signature::Signature::new(parameters, Box::new([text]), element)
    }

    /// A trait impl member of a generic type is held at the class where
    /// the type's parameter has no default, and at the default where it
    /// has one; one the class fills nothing of is not held again.
    #[test]
    fn a_trait_impl_member_is_held_at_the_class_and_its_types_defaults() {
        let element = rawr_identity::Definition::authenticated([9; 32]);
        let defaults = [None, Some(nominal(1)), Some(nominal(2))];
        assert_eq!(
            classed(&from(), element, &defaults).as_deref(),
            Some(&[class(), nominal(1), nominal(2)][..])
        );
        let defaulted = [Some(nominal(3)), Some(nominal(1)), Some(nominal(2))];
        assert_eq!(classed(&from(), element, &defaulted), None);
        // A parameter that is none of the type's arguments has no instance.
        let other = rawr_identity::Definition::authenticated([8; 32]);
        assert_eq!(classed(&from(), other, &[None, None]), None);
    }

    #[test]
    fn a_widget_taken_by_value_is_anticipated_at_the_traits_stand_in() {
        let traits = Traits(BTreeMap::from([(WIDGET, Box::default())]));
        let types = [nominal(1), nominal(2), nominal(3), nominal(4)];
        let element = nominal(5);
        let found = traits.positions(&item(boxed(element)), &types);
        assert_eq!(found, [(3, widget(), Filled::Value)]);
        // An output that names the widget's type would change with it.
        let named = boxed(convert::Type::Parameter(3));
        assert!(traits.positions(&item(named), &types).is_empty());
    }

    /// An item of the signature, with no callable.
    fn item(signature: signature::Signature) -> callable::Item {
        callable::Item::new(signature, None, None, Box::default(), Box::default())
    }

    /// `Widget<M, T, R>`'s stand-in at the arguments `nominal(1..=3)`.
    fn widget() -> convert::Type {
        let made = object::Object::new(
            rawr_identity::object::Pointer::StandIn,
            rawr_identity::Definition::authenticated(WIDGET),
            Box::new([nominal(1), nominal(2), nominal(3)]),
            Vec::new(),
        );
        convert::Type::Object(Box::new(made))
    }

    /// `fn run<M, T, R, S, V: Fn(&S) -> W, W: Widget<M, T, R>>(view: V)
    /// -> output`, as iced's `application` reads its `view: impl
    /// ViewFn<..>` by the trait's blanket impl over callables.
    fn viewed(output: convert::Type, opaques: Box<[signature::Opaque]>) -> callable::Item {
        let parameters = ["M", "T", "R", "S", "V", "W"]
            .into_iter()
            .zip(0..)
            .map(|(name, index)| {
                signature::Parameter::new(index, name.into(), signature::Kind::Type)
            })
            .collect();
        let bound = signature::Relation::new(
            5,
            Box::new([
                convert::Type::Parameter(0),
                convert::Type::Parameter(1),
                convert::Type::Parameter(2),
            ]),
            std::sync::Arc::default(),
        )
        .of_trait(WIDGET);
        let signature =
            signature::Signature::new(parameters, Box::new([convert::Type::Parameter(4)]), output)
                .with_relations(Box::new([bound]))
                .with_opaques(opaques);
        let state = convert::Type::Borrowed {
            mutable: false,
            ty: Box::new(convert::Type::Parameter(3)),
        };
        let call = callable::Call::new(4, Box::new([state]), convert::Type::Parameter(5));
        item(signature).with_call(Some(call))
    }

    /// The output of a callable the program's view fills is held at its
    /// trait's stand-in (D1200.1), and is none where the item names it
    /// again but in an opaque output's capture.
    #[test]
    fn a_views_output_is_anticipated_at_the_traits_stand_in() {
        let traits = Traits(BTreeMap::from([(WIDGET, Box::default())]));
        let types = [1, 2, 3, 4, 5, 6].map(nominal);
        let found = traits.positions(&viewed(convert::Type::Unit, Box::default()), &types);
        assert_eq!(found, [(5, widget(), Filled::Output { input: 0 })]);
        let named = viewed(convert::Type::Parameter(5), Box::default());
        assert!(traits.positions(&named, &types).is_empty());
        // An opaque output captures it, which the program knows by its
        // bounds alone.
        let opaque = convert::Type::Nominal {
            definition: rawr_identity::Definition::authenticated([10; 32]),
            arguments: (0..6).map(convert::Type::Parameter).collect(),
        };
        let captured = Box::new([signature::Opaque::new(
            [10; 32],
            Box::default(),
            Box::default(),
            None,
        )]);
        let found = traits.positions(&viewed(opaque, captured), &types);
        assert_eq!(found, [(5, widget(), Filled::Output { input: 0 })]);
    }
}
