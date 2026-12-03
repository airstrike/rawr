//! The instances a runner holds at a trait's stand-in before any program
//! value needs them (D1156.3). A from-source value that fills `T: Trait` of
//! a resident generic crosses as the runner's one stand-in for the trait
//! (`object::Pointer::StandIn`, D1156.2), so a save that hands one to
//! `column!`'s `Widget::boxed` needs `boxed` at the stand-in. The floor
//! holds it from the start: each generic instance the program uses
//! natively is held again with each parameter a stand-in could fill at the
//! stand-in, its other arguments as the program's use has them.

use std::collections::BTreeMap;

use crate::classify::representability::{convert, object, signature};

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

    /// Each type argument of `types`, an instance of the item `signature`
    /// describes, that a stand-in could fill, by its position among the
    /// type arguments, with the stand-in it would be: a parameter the item
    /// takes by value in one input and names nowhere else, whose bounds
    /// are one trait with a stand-in and that trait's supertraits, as
    /// `Element::new(widget: impl Widget<M, T, R>)` and `Widget::boxed`'s
    /// `Self` are. A type argument that is already an object is none.
    pub(crate) fn positions(
        &self,
        signature: &signature::Signature,
        types: &[convert::Type],
    ) -> Vec<(usize, convert::Type)> {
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
                || !taken_once(signature, parameter.index())
            {
                continue;
            }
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
                object::Pointer::StandIn,
                crate::surface::identity::Definition::authenticated(trait_identity),
                arguments,
                Vec::new(),
            );
            found.push((position, convert::Type::Object(Box::new(made))));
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

/// The position among `signature`'s type parameters of the one at `index`.
fn type_position(signature: &signature::Signature, index: u32) -> Option<usize> {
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
    let named = std::cell::Cell::new(0_usize);
    let counted = |found: u32| {
        if found == index {
            named.set(named.get() + 1);
        }
        Some(convert::Type::Parameter(found))
    };
    for ty in signature.inputs().iter().chain([signature.output()]) {
        let _ = ty.with_parameters(&counted);
    }
    by_value == 1 && named.get() == 1
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Widget<M, T, R>`'s identity, a trait with a stand-in.
    const WIDGET: [u8; 32] = [7; 32];

    fn nominal(byte: u8) -> convert::Type {
        convert::Type::Nominal {
            definition: crate::surface::identity::Definition::authenticated([byte; 32]),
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
            Box::default(),
        )
        .of_trait(WIDGET);
        signature::Signature::new(parameters, Box::new([convert::Type::Parameter(3)]), output)
            .with_relations(Box::new([bound]))
    }

    #[test]
    fn a_widget_taken_by_value_is_anticipated_at_the_traits_stand_in() {
        let traits = Traits(BTreeMap::from([(WIDGET, Box::default())]));
        let types = [nominal(1), nominal(2), nominal(3), nominal(4)];
        let element = nominal(5);
        let found = traits.positions(&boxed(element), &types);
        let made = object::Object::new(
            object::Pointer::StandIn,
            crate::surface::identity::Definition::authenticated(WIDGET),
            Box::new([nominal(1), nominal(2), nominal(3)]),
            Vec::new(),
        );
        assert_eq!(found, [(3, convert::Type::Object(Box::new(made)))]);
        // An output that names the widget's type would change with it.
        let named = boxed(convert::Type::Parameter(3));
        assert!(traits.positions(&named, &types).is_empty());
    }
}
