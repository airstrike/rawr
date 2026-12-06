//! The runtime's models of a resolved program, read from it: what
//! `program`'s runtime types are made of, which the runtime can't read
//! from a `resolve::Program` itself.

use crate::resolve::{item, Program};
use rawr_runtime::program::model::{
    associated_path, crossing_name, Crossed, Declared, Field, Layout, Model, Variant,
};
use rawr_runtime::program::{schema, GenerationId};
use rawr_runtime::types::nominal;
use rawr_runtime::{resolved, type_def, ImmutableString};
use std::collections::{BTreeMap, BTreeSet};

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

/// The model of `program`'s script types for `generation`.
pub(crate) fn new(generation: GenerationId, program: &Program) -> Model {
    let definitions: BTreeMap<_, _> = program
        .types()
        .iter()
        .map(|definition| (definition.id(), definition))
        .collect();
    let declared = program
        .items()
        .iter()
        .filter_map(|shell| declared(&shell.kind, &definitions))
        .collect::<Vec<_>>();
    let ids = declared
        .iter()
        .map(|declared| declared.definition().id())
        .collect::<BTreeSet<_>>();
    let model = Model::new(generation, declared, crossing(program, &ids));
    let associated = associated(program, &model);
    let model = model.with_associated(associated);
    let members = members(program, &model);
    model.with_members(members).with_inputs(inputs(program))
}

/// The struct or enum `kind` declares, with its definition among
/// `definitions`; `None` for another item.
fn declared<'program>(
    kind: &'program item::Kind,
    definitions: &BTreeMap<type_def::Id, &'program type_def::Definition>,
) -> Option<Declared<'program>> {
    let generics = |generics: &[item::Generic]| {
        generics
            .iter()
            .map(|generic| generic.name.text.clone())
            .collect()
    };
    Some(match kind {
        item::Kind::Struct(item) => Declared::new(
            definitions[&item.definition],
            item.name.text.clone(),
            generics(&item.generics),
            Layout::Struct {
                named: matches!(item.form, rawr_runtime::item::StructForm::Named),
                fields: item
                    .fields
                    .iter()
                    .map(|field| {
                        Field::new(
                            field.name.text.clone(),
                            field.ty.clone(),
                            field
                                .attributes
                                .iter()
                                .filter(|attribute| {
                                    attribute.path.global
                                        || !rawr_runtime::item::inert(
                                            attribute
                                                .path
                                                .segments
                                                .iter()
                                                .map(|segment| segment.name.text.as_str()),
                                        )
                                })
                                .map(|attribute| attribute.text.as_str())
                                .collect::<Vec<_>>()
                                .join("\n")
                                .into(),
                        )
                    })
                    .collect(),
            },
        ),
        item::Kind::Enum(item) => Declared::new(
            definitions[&item.definition],
            item.name.text.clone(),
            generics(&item.generics),
            Layout::Enum(
                item.variants
                    .iter()
                    .map(|variant| {
                        Variant::new(
                            nominal::variant::Id::from_name(&variant.name),
                            variant.fields.as_ref().map(|fields| {
                                fields.iter().map(|field| field.text.clone()).collect()
                            }),
                            variant.payload.clone(),
                            variant.default.is_some(),
                        )
                    })
                    .collect(),
            ),
        ),
        item::Kind::Use(_)
        | item::Kind::Impl(_)
        | item::Kind::Trait(_)
        | item::Kind::Function(_) => {
            return None;
        }
    })
}

/// Each script type of `program` among `declared`, in the order the
/// program defines them, as a universe runner (`rawr_import::universe`)
/// names it; none elsewhere.
fn crossing(program: &Program, declared: &BTreeSet<type_def::Id>) -> Box<[Crossed]> {
    // A project's runner names them as the program does.
    #[cfg(feature = "rust-import")]
    let universe = rawr_import::universe::enabled();
    #[cfg(not(feature = "rust-import"))]
    let universe = false;
    // A module with its own `main` is a program of its own, as ?play's
    // universe holds iced's examples (#1000): its types are counted
    // from zero, as they are when it is the crate.
    let programs = program
        .items()
        .iter()
        .filter(|_| universe)
        .filter(|shell| matches!(shell.kind, item::Kind::Function(_)))
        .filter_map(|shell| shell.key.as_ref())
        .filter(|key| key.owner().is_none() && key.name() == "main")
        .map(|key| key.modules().to_vec())
        .collect::<BTreeSet<_>>();
    let mut counted = BTreeMap::<&[ImmutableString], usize>::new();
    program
        .types()
        .iter()
        .filter(|_| universe)
        .filter(|definition| declared.contains(&definition.id()))
        .map(|definition| {
            let key = definition.key();
            let modules = key.modules();
            let space = (0..=modules.len())
                .rev()
                .map(|length| &modules[..length])
                .find(|space| space.is_empty() || programs.contains(*space))
                .unwrap_or_default();
            let index = counted.entry(space).or_default();
            let crossed = Crossed::new(
                modules
                    .iter()
                    .map(ImmutableString::as_str)
                    .chain([key.name()])
                    .collect::<Vec<_>>()
                    .join("::"),
                crossing_name(*index),
                space.is_empty(),
            );
            *index += 1;
            crossed
        })
        .collect::<Box<[_]>>()
}

/// Each associated type of a script's impl of a crate trait in `program`,
/// by the path `model`'s runner names it by ([`associated_path`]).
fn associated(program: &Program, model: &Model) -> BTreeMap<String, resolved::Type> {
    let mut associated = BTreeMap::new();
    for shell in program.items() {
        let crate::resolve::item::Kind::Impl(implementation) = &shell.kind else {
            continue;
        };
        if implementation.trait_.is_none() {
            continue;
        }
        let resolved::Type::Path(resolved::Path {
            target: resolved::Target::Script { identity, .. },
            ..
        }) = &implementation.owner
        else {
            continue;
        };
        let type_def::Identity::Script(owner) = identity else {
            continue;
        };
        let owner = owner
            .modules()
            .iter()
            .map(ImmutableString::as_str)
            .chain([owner.name()])
            .collect::<Vec<_>>()
            .join("::");
        for (name, ty) in implementation.associated.iter() {
            associated.insert(
                associated_path(&model.crossing_path(&owner), &name.text),
                ty.clone(),
            );
        }
    }
    associated
}

/// `model` with each marked type `host` has a mirror of named by that
/// mirror's identity (`resolve::Program::mirrored`), and its members'
/// types read again with them.
#[cfg(feature = "rust-import")]
pub(crate) fn mirroring(
    model: Model,
    program: &Program,
    host: &rawr_runtime::host::Registry,
) -> Model {
    let model = model.with_mirrored(
        program
            .mirrored(host)
            .map(|(identity, definition)| {
                (
                    identity,
                    type_def::Identity::Script(definition.key().clone()),
                )
            })
            .collect(),
    );
    let members = members(program, &model);
    model.with_members(members)
}

/// [`Model::members`] of `program`, each type as `model` reads it.
fn members(
    program: &Program,
    model: &Model,
) -> BTreeMap<String, Box<[Option<rawr_runtime::host::runtime::type_ref::Type>]>> {
    let mut members = BTreeMap::new();
    for method in program.methods().iter().chain(program.builtin_methods()) {
        if method.trait_name().is_none() {
            continue;
        }
        let Some(type_def::Identity::Script(owner)) = method.key().owner() else {
            continue;
        };
        let owner = owner
            .modules()
            .iter()
            .map(ImmutableString::as_str)
            .chain([owner.name()])
            .collect::<Vec<_>>()
            .join("::");
        let path = format!("{}::{}", model.crossing_path(&owner), method.key().name());
        let types = method
            .parameters()
            .iter()
            .map(|parameter| {
                // A borrow's value is its referent's.
                let ty = match &parameter.ty {
                    resolved::Type::Reference { target, .. } => target,
                    ty => ty,
                };
                rawr_runtime::host::runtime::type_ref::Type::from_resolved_in(ty, model, &[]).ok()
            })
            .collect();
        members.insert(path, types);
    }
    members
}

/// [`Model::inputs`] of `program`: only the public functions with a by-value
/// parameter that holds a native value, each such parameter's type.
fn inputs(program: &Program) -> BTreeMap<(bool, String), Box<[Option<resolved::Type>]>> {
    let native = |ty: &resolved::Type| holds_native(ty).then(|| ty.clone());
    let join = |modules: &[ImmutableString], name: &str| {
        modules
            .iter()
            .map(ImmutableString::as_str)
            .chain([name])
            .collect::<Vec<_>>()
            .join("::")
    };
    let mut inputs = BTreeMap::new();
    let mut keep = |key: (bool, String), types: Vec<Option<_>>| {
        if types.iter().any(Option::is_some) {
            inputs.insert(key, types.into_boxed_slice());
        }
    };
    for shell in program.items() {
        let (Some(key), crate::resolve::item::Kind::Function(function)) = (&shell.key, &shell.kind)
        else {
            continue;
        };
        if function.header.visibility.is_none() {
            continue;
        }
        let types = function
            .parameters
            .iter()
            .map(|parameter| native(&parameter.ty))
            .collect();
        keep((false, join(key.modules(), key.name())), types);
    }
    // Each method by the path native code's call names it by, a trait's
    // impl for a crate's type's too, as `::Element::From<Group>::from`.
    for method in program.methods().iter().chain(program.builtin_methods()) {
        let Some(key) = method.key().island_path() else {
            continue;
        };
        // A by-value receiver of a generic owner at the arguments its
        // instance gives, whose native parts are attested as those (D869).
        let receiver = method.receiver().map(|_| {
            (!method.owner_arguments().is_empty()).then(|| {
                resolved::Type::Path(resolved::Path {
                    name: method.owner_name().into(),
                    target: resolved::Target::Script {
                        definition: method.owner(),
                        identity: method.owner_identity().clone(),
                    },
                    arguments: method
                        .owner_arguments()
                        .iter()
                        .cloned()
                        .map(resolved::Argument::Type)
                        .collect(),
                    span: rawr_runtime::Span::NONE,
                })
            })
        });
        let types = receiver
            .into_iter()
            .chain(
                method
                    .parameters()
                    .iter()
                    .map(|parameter| native(&parameter.ty)),
            )
            .collect();
        keep(key, types);
    }
    inputs
}
/// Whether `ty` is a native type, or holds one in an `Option`, a `Vec`, a
/// `Box` or a tuple, as `island::Part::of` reads it, or is a script type
/// at type arguments, whose members' parts are found at them (D869).
fn holds_native(ty: &resolved::Type) -> bool {
    if let Some(inner) = ty
        .box_element()
        .or_else(|| ty.option_element())
        .or_else(|| ty.vec_element())
        .or_else(|| ty.iterated_element())
    {
        return holds_native(inner);
    }
    match ty {
        resolved::Type::Tuple { members, .. } => members.iter().any(holds_native),
        resolved::Type::Path(path) => match path.target {
            resolved::Target::Host { .. } => true,
            resolved::Target::Script { .. } => path
                .arguments
                .iter()
                .any(|argument| matches!(argument, resolved::Argument::Type(_))),
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod migration_tests;
#[cfg(test)]
mod model_tests;
#[cfg(test)]
mod nominal_tests;
#[cfg(test)]
mod registry_tests;
