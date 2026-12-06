//! The opaque `impl Trait` types an API graph's functions give, by their
//! identities (`rawr_import_vocabulary::surface::opaque` names and declares them).

use std::collections::BTreeSet;

use super::Graph;
use rawr_import_vocabulary::api::model;

/// The identities of the opaque types the functions in `graph` give,
/// directly or as the associated type an implementation's method returns,
/// as `impl Fn(B) -> O` is of iced's `Function::with` for every `Fn`.
pub fn identities(graph: &Graph) -> BTreeSet<[u8; 32]> {
    let mut found = BTreeSet::new();
    for definition in graph.definitions() {
        match definition.kind() {
            model::Kind::Function { signature, .. } => collect(signature.output(), &mut found),
            model::Kind::AssociatedType {
                default: model::Default::Present(ty),
                ..
            } => collect(ty, &mut found),
            _ => {}
        }
    }
    found
}

fn collect(ty: &model::Type, found: &mut BTreeSet<[u8; 32]>) {
    match ty {
        model::Type::ImplTrait { id, .. } => {
            found.insert(*rawr_import_vocabulary::surface::identity::of(id).as_bytes());
        }
        model::Type::Definition { arguments, .. } => {
            for argument in arguments.iter() {
                if let model::Argument::Type(ty) = argument {
                    collect(ty, found);
                }
            }
        }
        model::Type::Reference { ty, .. } | model::Type::Slice(ty) => collect(ty, found),
        model::Type::Array { element, .. } => collect(element, found),
        model::Type::Tuple(members) => {
            for member in members.iter() {
                collect(member, found);
            }
        }
        _ => {}
    }
}
