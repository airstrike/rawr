//! The runtime's models of a resolved program, read from it: what
//! `program`'s runtime types are made of, which the runtime can't read
//! from a `resolve::Program` itself.

use crate::program::schema;
use crate::resolve::{item, Program};
use crate::{resolved, type_def};
use std::collections::BTreeMap;

/// The schema manifest of `program`'s nominal types.
pub(crate) fn manifest(program: &Program) -> schema::Manifest {
    let members = program
        .items()
        .iter()
        .filter_map(|shell| match &shell.kind {
            item::Kind::Struct(item) => Some((
                item.definition,
                item.fields.iter().map(|field| &field.ty).collect(),
            )),
            item::Kind::Enum(item) => Some((
                item.definition,
                item.variants
                    .iter()
                    .flat_map(|variant| variant.payload.iter())
                    .collect(),
            )),
            item::Kind::Use(_)
            | item::Kind::Impl(_)
            | item::Kind::Trait(_)
            | item::Kind::Function(_) => None,
        })
        .collect::<BTreeMap<type_def::Id, Vec<&resolved::Type>>>();
    schema::Manifest::new(program.types(), &members)
}

/// The schema of the struct `item`.
pub(crate) fn struct_schema(item: &item::Struct) -> schema::Fingerprint {
    schema::for_struct(
        &item.key,
        &item.header,
        item.fields
            .iter()
            .map(|field| (field.name.text.as_str(), &field.ty)),
    )
}

/// The schema of the enum `item`.
pub(crate) fn enum_schema(item: &item::Enum) -> schema::Fingerprint {
    schema::for_enum(
        &item.key,
        &item.header,
        item.variants
            .iter()
            .map(|variant| (variant.name.text.as_str(), &*variant.payload)),
    )
}
