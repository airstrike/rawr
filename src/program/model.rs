//! Generation-bound runtime models for nominal values.

use super::{construction, schema, GenerationId};
use crate::resolve::{item, Program};
use crate::resolved;
use crate::types::{dynamic::Union, nominal};
use crate::{capability, type_def, Dynamic, ImmutableString};
use std::any::TypeId;
use std::collections::{BTreeMap, BTreeSet};

#[cfg(feature = "rust-import")]
pub(crate) mod island;
#[cfg(feature = "rust-import")]
pub(crate) mod migration;

type EnumConstruction = (nominal::Kind, nominal::variant::Id, nominal::Members);

type StructConstruction = (nominal::Kind, nominal::Members);

type Definitions =
    std::collections::HashMap<type_def::Identity, crate::Shared<Definition>, ahash::RandomState>;

/// Each script type's definition by the address of its schema's parts,
/// which the model's own definitions keep alive: a schema a lowering of
/// this generation names is the model's own, so finding its definition
/// hashes one address and compares no path. A schema of another
/// generation is never found here, and is looked up by its identity.
type BySchema = std::collections::HashMap<usize, crate::Shared<Definition>, ahash::RandomState>;

/// Each script type's definition by the id its program's types name it by.
type ById = std::collections::HashMap<type_def::Id, crate::Shared<Definition>, ahash::RandomState>;

/// The immutable nominal runtime model paired with one executable generation.
#[derive(Clone)]
pub(crate) struct Model {
    generation: GenerationId,
    /// Each script type's definition, by its identity.
    definitions: Definitions,
    /// The same definitions by their schemas, which every call's entry
    /// check and every construction looks one up by.
    by_schema: BySchema,
    /// The same definitions by their ids, which a member's type names.
    by_id: ById,
    /// The type of each parameter of each function of a script's trait
    /// impls, by its owner's path and member (`Arc::Program<Message>::draw`),
    /// where it has a runtime type: what a native value native code gives
    /// it is attested as (D594).
    members: BTreeMap<String, Box<[Option<crate::host::runtime::type_ref::Type>]>>,
    /// The type of each by-value parameter of a public function or method
    /// that is a native type, or holds one in an `Option`, a `Vec`, a `Box`
    /// or a tuple, by whether the function belongs to a type and its path,
    /// the receiver first: what each native value native code gives a
    /// marked function is attested as (#1139, #1224).
    inputs: BTreeMap<(bool, String), Box<[Option<resolved::Type>]>>,
    /// Each associated type of a script's impl of a crate trait, by the
    /// path of the type the runner names it by (`associated_path`): a type
    /// Rust code holds as a script value, as a `type State =
    /// RefCell<Vec<Cache>>` of a canvas program, is a proxy whose `Default` is made here.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    associated: BTreeMap<String, resolved::Type>,
    /// Each script type, in the order the program defines them, in a
    /// universe runner (`rawr_import::universe`), with the name the runner
    /// gives it: [`crossing_name`] of its index, so it depends on the shape
    /// of the program's native calls and never on its type names. Empty
    /// elsewhere.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    crossing: Box<[Crossed]>,
    /// Each marked type by the identity of its mirror in rawr's copy of a
    /// native root's crate (`resolve::Program::mirrored`): a type that
    /// names the mirror, as a native alias's `Element<'a, Message>` over
    /// the marked `Theme` does, names the marked type, as the lowering's
    /// types do (#1484).
    #[cfg(feature = "rust-import")]
    mirrored: BTreeMap<crate::host::type_def::import::Identity, type_def::Identity>,
}

/// A script type as a universe runner names it.
#[derive(Clone)]
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
pub(crate) struct Crossed {
    /// Its path below its crate (`State`, `app::State`).
    pub(crate) path: String,
    /// [`crossing_name`] of its index among the types of its program: the
    /// crate, or the module with its own `main` it is in.
    pub(crate) name: String,
    /// Whether its program is the crate.
    pub(crate) root: bool,
}

/// A script struct or enum as its program declares it, which a model is
/// built of ([`Model::new`]).
pub(crate) struct Declared<'program> {
    /// Its definition among the program's types.
    pub(crate) definition: &'program type_def::Definition,
    pub(crate) name: ImmutableString,
    /// Its generic type parameters, in order.
    pub(crate) generics: Box<[ImmutableString]>,
    pub(crate) layout: Layout,
}

/// A declared type's members.
pub(crate) enum Layout {
    /// A struct's fields, `named` or a tuple's.
    Struct { named: bool, fields: Box<[Field]> },
    /// An enum's variants, in declaration order.
    Enum(Box<[Variant]>),
}

/// A declared struct's field.
pub(crate) struct Field {
    pub(crate) name: ImmutableString,
    pub(crate) ty: resolved::Type,
    /// Its attributes as written, one per line, without the inert ones,
    /// which a save's migration compares to keep a renamed field's value
    /// (D1164).
    pub(crate) attributes: ImmutableString,
}

/// A declared enum's variant.
pub(crate) struct Variant {
    pub(crate) id: nominal::variant::Id,
    /// A struct variant's fields' names.
    pub(crate) fields: Option<Box<[ImmutableString]>>,
    pub(crate) payload: Box<[resolved::Type]>,
    /// Whether it is the enum's `#[default]` variant.
    pub(crate) default: bool,
}

/// The name a runner gives the script type at `index` in its program's
/// definition order: `__RawrScript0`, `__RawrScript1`, ...
#[must_use]
pub(crate) fn crossing_name(index: usize) -> String {
    format!("{CROSSING}{index}")
}

const CROSSING: &str = "__RawrScript";

/// The path, below its crate, of the type a runner names the associated
/// type `name` of a script impl for the script type at `owner` by
/// (`owner`'s modules, then its name): a proxy beside the owner's.
#[must_use]
pub(crate) fn associated_path(owner: &str, name: &str) -> String {
    match owner.rsplit_once("::") {
        Some((modules, owner)) => format!("{modules}::__Rawr{owner}{name}"),
        None => format!("__Rawr{owner}{name}"),
    }
}

#[derive(Clone)]
struct Definition {
    /// The id its program names it by.
    id: type_def::Id,
    /// The type's name and its members' names, which a derived `Debug`
    /// writes.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    names: Names,
    /// The type's generic type parameters, in order.
    generics: Box<[ImmutableString]>,
    schema: schema::Fingerprint,
    capabilities: capability::Set,
    shape: Shape,
    /// An enum's `#[default]` variant, which a derived `Default` builds.
    default_variant: Option<nominal::variant::Id>,
    /// The type as each value it makes holds it, with the count of its
    /// live values (#1746).
    kind: nominal::Kind,
}

#[derive(Clone)]
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
struct Names {
    name: ImmutableString,
    /// A struct's fields, `None` for a tuple or unit struct.
    fields: Option<Box<[ImmutableString]>>,
    /// Each struct variant's fields.
    variants: BTreeMap<nominal::variant::Id, Box<[ImmutableString]>>,
    /// An enum's variants in declaration order, which a derived
    /// `PartialOrd` orders them by.
    order: Box<[nominal::variant::Id]>,
    /// A struct's fields' attributes, each field's as written, one per
    /// line, without the inert ones, which a save's migration compares to
    /// keep a renamed field's value (D1164).
    attributes: Box<[ImmutableString]>,
}

#[derive(Clone)]
enum Shape {
    Struct(Box<[resolved::Type]>),
    Enum(BTreeMap<nominal::variant::Id, Box<[resolved::Type]>>),
}

/// Exact owned values recursively validated for one nominal construction.
///
/// The fields and constructor remain private to this module. The proof is not
/// cloneable and can only be consumed once by a nominal constructor.
pub(crate) struct Construction {
    generation: GenerationId,
    kind: nominal::Kind,
    target: Target,
    members: nominal::Members,
}

enum Target {
    Struct,
    Enum(nominal::variant::Id),
}

impl Model {
    /// The model of `generation`'s script types `declared`, which a
    /// universe runner names as `crossing` gives (empty elsewhere). The
    /// types of its members, inputs and associated types are read from it
    /// as it is, and given to it after (`with_associated`, `with_members`,
    /// `with_inputs`).
    pub(crate) fn new<'program>(
        generation: GenerationId,
        declared: impl IntoIterator<Item = Declared<'program>>,
        crossing: Box<[Crossed]>,
    ) -> Self {
        let mut runtime = Definitions::default();
        let mut by_schema = BySchema::default();
        let mut by_id = ById::default();
        for Declared {
            definition,
            name,
            generics,
            layout,
        } in declared
        {
            let (names, shape, default_variant) = match layout {
                Layout::Struct { named, fields } => (
                    Names {
                        name,
                        fields: named
                            .then(|| fields.iter().map(|field| field.name.clone()).collect()),
                        variants: BTreeMap::new(),
                        order: Box::default(),
                        attributes: fields
                            .iter()
                            .map(|field| field.attributes.clone())
                            .collect(),
                    },
                    Shape::Struct(fields.into_iter().map(|field| field.ty).collect()),
                    None,
                ),
                Layout::Enum(variants) => {
                    let names = Names {
                        name,
                        fields: None,
                        variants: variants
                            .iter()
                            .filter_map(|variant| {
                                Some((variant.id.clone(), variant.fields.clone()?))
                            })
                            .collect(),
                        order: variants.iter().map(|variant| variant.id.clone()).collect(),
                        attributes: Box::default(),
                    };
                    let default_variant = variants
                        .iter()
                        .find(|variant| variant.default)
                        .map(|variant| variant.id.clone());
                    let shape = Shape::Enum(
                        variants
                            .into_iter()
                            .map(|variant| (variant.id, variant.payload))
                            .collect(),
                    );
                    (names, shape, default_variant)
                }
            };
            let identity = type_def::Identity::Script(definition.key().clone());
            let census = nominal::census::Entry::of(&identity);
            let kind = nominal::Kind::new(identity.clone(), definition.schema().clone(), census);
            let entry = crate::Shared::new(Definition {
                id: definition.id(),
                names,
                generics,
                schema: definition.schema().clone(),
                capabilities: definition.capabilities(),
                shape,
                default_variant,
                kind,
            });
            by_schema.insert(entry.schema.address(), entry.clone());
            by_id.insert(definition.id(), entry.clone());
            runtime.insert(identity, entry);
        }
        Self {
            generation,
            definitions: runtime,
            by_schema,
            by_id,
            members: BTreeMap::new(),
            inputs: BTreeMap::new(),
            associated: BTreeMap::new(),
            crossing,
            #[cfg(feature = "rust-import")]
            mirrored: BTreeMap::new(),
        }
    }

    /// This model with `associated`, each associated type of a script's
    /// impl of a crate trait by the path a runner names it by
    /// ([`associated_path`]).
    #[must_use]
    pub(crate) fn with_associated(self, associated: BTreeMap<String, resolved::Type>) -> Self {
        Self { associated, ..self }
    }

    /// This model with `members`, the type of each parameter of each
    /// function of a script's trait impls by its owner's path and member
    /// (D594), each read from this model.
    #[must_use]
    pub(crate) fn with_members(
        self,
        members: BTreeMap<String, Box<[Option<crate::host::runtime::type_ref::Type>]>>,
    ) -> Self {
        Self { members, ..self }
    }

    /// This model with `inputs`, the types of the by-value parameters of
    /// public functions that hold native values, by whether each function
    /// belongs to a type and its path (#1139, #1224).
    #[must_use]
    pub(crate) fn with_inputs(
        self,
        inputs: BTreeMap<(bool, String), Box<[Option<resolved::Type>]>>,
    ) -> Self {
        Self { inputs, ..self }
    }

    /// This model with each marked type named by the identity of its
    /// mirror in rawr's copy of a native root's crate (`mirrored`).
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub(crate) fn with_mirrored(
        self,
        mirrored: BTreeMap<crate::host::type_def::import::Identity, type_def::Identity>,
    ) -> Self {
        Self { mirrored, ..self }
    }

    /// The marked type whose mirror `definition` is.
    #[cfg(feature = "rust-import")]
    pub(crate) fn mirrored(
        &self,
        definition: &crate::host::type_def::Definition,
    ) -> Option<&type_def::Identity> {
        self.mirrored.get(definition.identity().imported()?)
    }

    /// The types of the by-value parameters of marked functions that hold
    /// native values, by whether each function belongs to a type and its
    /// path, as [`Self::inputs`] keeps them.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) fn island_inputs(&self) -> &BTreeMap<(bool, String), Box<[Option<resolved::Type>]>> {
        &self.inputs
    }

    /// The name the runner gives the script type at `path` below its crate
    /// (`State`, `app::State`): [`crossing_name`] of its index, or `path`
    /// itself when no script type is there.
    #[must_use]
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) fn crossing_path(&self, path: &str) -> String {
        match self.crossing.iter().find(|known| known.path == path) {
            Some(known) => known.name.clone(),
            None => path.to_owned(),
        }
    }

    /// The type of each parameter of the function of a script's trait impl
    /// at `path` (D594), where it has one.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) fn member_types(
        &self,
        path: &str,
    ) -> Option<&[Option<crate::host::runtime::type_ref::Type>]> {
        self.members.get(path).map(|types| &**types)
    }

    pub(crate) fn prove_struct(
        &self,
        identity: &type_def::Identity,
        schema: &schema::Fingerprint,
        members: nominal::Members,
    ) -> Result<Construction, construction::Error> {
        let definition = self.definition(identity, schema)?;
        let Shape::Struct(fields) = &definition.shape else {
            return Err(construction::Error::KindMismatch {
                target: identity.clone(),
                expected: construction::Kind::Struct,
                actual: construction::Kind::Enum,
            });
        };
        self.validate_members(identity, None, &members, fields)?;
        Ok(Construction {
            generation: self.generation,
            kind: definition.kind.clone(),
            target: Target::Struct,
            members,
        })
    }

    pub(crate) fn prove_enum(
        &self,
        identity: &type_def::Identity,
        schema: &schema::Fingerprint,
        variant: &nominal::variant::Id,
        members: nominal::Members,
    ) -> Result<Construction, construction::Error> {
        let definition = self.definition(identity, schema)?;
        let Shape::Enum(variants) = &definition.shape else {
            return Err(construction::Error::KindMismatch {
                target: identity.clone(),
                expected: construction::Kind::Enum,
                actual: construction::Kind::Struct,
            });
        };
        let Some(payload) = variants.get(variant) else {
            return Err(construction::Error::UnknownVariant {
                target: identity.clone(),
                variant: variant.name().into(),
            });
        };
        self.validate_members(identity, Some(variant.name()), &members, payload)?;
        Ok(Construction {
            generation: self.generation,
            kind: definition.kind.clone(),
            target: Target::Enum(variant.clone()),
            members,
        })
    }

    pub(crate) fn validate_value(
        &self,
        value: &Dynamic,
        identity: &type_def::Identity,
        schema: &schema::Fingerprint,
    ) -> Result<(), construction::Error> {
        let definition = self.definition(identity, schema)?;
        self.validate_nominal(
            value,
            identity,
            definition,
            Reach::Whole,
            &mut BTreeSet::new(),
        )
    }

    /// Validate `value`'s own representation as the script type `identity`:
    /// its identity, its schema and how many members it holds, which a
    /// call checks of a receiver or parameter where it enters, since the
    /// body reads its fields where they are. Each member is checked where
    /// it enters a call in turn, so the check costs the same whatever the
    /// value holds.
    pub(crate) fn validate_entry(
        &self,
        value: &Dynamic,
        identity: &type_def::Identity,
        schema: &schema::Fingerprint,
    ) -> Result<(), construction::Error> {
        let definition = self.definition(identity, schema)?;
        self.validate_nominal(
            value,
            identity,
            definition,
            Reach::Own,
            &mut BTreeSet::new(),
        )
    }

    /// Validate `value` as the script type `identity` given `arguments`:
    /// a member of a parameter's type is checked against its argument, and
    /// skipped when the type's arguments aren't known.
    pub(crate) fn validate_value_exact(
        &self,
        value: &Dynamic,
        identity: &type_def::Identity,
        schema: &schema::Fingerprint,
        arguments: &[crate::host::runtime::type_ref::Type],
        registry: &crate::host::runtime::Registry,
    ) -> Result<(), crate::host::runtime::type_ref::Error> {
        let definition = self.definition(identity, schema)?;
        let parameters = if arguments.len() == definition.generics.len() {
            definition
                .generics
                .iter()
                .cloned()
                .zip(arguments.iter().cloned())
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        self.validate_nominal_exact(
            value,
            identity,
            definition,
            &parameters,
            registry,
            &mut BTreeSet::new(),
        )
    }

    /// `value`'s text as a derived `Debug` writes it, for a value of a
    /// script type; `None` for any other value.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) fn debug_text(&self, value: &Dynamic) -> Option<String> {
        let (identity, members, variant) = match &value.0 {
            Union::Struct(value, ..) => (value.identity(), value.fields(), None),
            Union::Enum(value, ..) => (value.identity(), value.payload(), Some(value.variant())),
            _ => return None,
        };
        let names = &self.definitions.get(identity)?.names;
        let members = members.iter().map(|member| self.member_debug(member));
        let (name, fields) = match variant {
            None => (names.name.as_str(), names.fields.as_deref()),
            Some(variant) => (
                variant.name(),
                names.variants.get(variant).map(AsRef::as_ref),
            ),
        };
        let mut text = name.to_owned();
        match fields {
            Some(fields) => {
                let members = fields
                    .iter()
                    .zip(members)
                    .map(|(field, member)| format!("{field}: {member}"))
                    .collect::<Vec<_>>();
                if members.is_empty() {
                    text.push_str(" {}");
                } else {
                    text.push_str(&format!(" {{ {} }}", members.join(", ")));
                }
            }
            None => {
                let members = members.collect::<Vec<_>>();
                if !members.is_empty() {
                    text.push_str(&format!("({})", members.join(", ")));
                }
            }
        }
        Some(text)
    }

    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    fn member_debug(&self, value: &Dynamic) -> String {
        if let Some(text) = self.debug_text(value) {
            return text;
        }
        if let Some(option) = crate::option::read(value) {
            return match option {
                Some(inner) => format!("Some({})", self.member_debug(&inner)),
                None => "None".to_owned(),
            };
        }
        if let Some(result) = crate::result::read(value) {
            return match result {
                Ok(inner) => format!("Ok({})", self.member_debug(&inner)),
                Err(inner) => format!("Err({})", self.member_debug(&inner)),
            };
        }
        if let Some(text) = value.read_lock::<ImmutableString>() {
            return format!("{:?}", text.as_str());
        }
        if let Some(array) = value.read_lock::<crate::Array>() {
            return format!(
                "[{}]",
                array
                    .iter()
                    .map(|element| self.member_debug(element))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        }
        format!("{value:?}")
    }

    /// The id this generation's program names the type of `schema` by,
    /// when `schema` is this generation's own: the type of a value it
    /// made, found by one address.
    pub(crate) fn id_of(&self, schema: &schema::Fingerprint) -> Option<type_def::Id> {
        self.by_schema
            .get(&schema.address())
            .map(|definition| definition.id)
    }

    /// The attributes of each field of the struct `identity`, as its
    /// definition's names keep them, without the inert ones.
    #[cfg(feature = "rust-import")]
    pub(crate) fn field_attributes(&self, identity: &type_def::Identity) -> &[ImmutableString] {
        self.definitions
            .get(identity)
            .map_or(&[], |definition| &definition.names.attributes)
    }

    pub(crate) fn schema(&self, identity: &type_def::Identity) -> Option<&schema::Fingerprint> {
        self.definitions
            .get(identity)
            .map(|definition| &definition.schema)
    }

    pub(crate) fn runtime(&self, identity: &type_def::Identity) -> Option<TypeId> {
        Some(match &self.definitions.get(identity)?.shape {
            Shape::Struct(_) => TypeId::of::<nominal::Struct>(),
            Shape::Enum(_) => TypeId::of::<nominal::Enum>(),
        })
    }

    pub(crate) fn kind(&self, identity: &type_def::Identity) -> Option<type_def::Kind> {
        match &self.definitions.get(identity)?.shape {
            Shape::Struct(_) => Some(type_def::Kind::Struct),
            Shape::Enum(_) => Some(type_def::Kind::Enum),
        }
    }

    /// The derived `Default` of the script type at `path` (`State`,
    /// `app::State`), by its modules and name. `None` when no type is
    /// there (D594).
    #[cfg(feature = "rust-import")]
    pub(crate) fn default_by_path(
        &self,
        path: &str,
    ) -> Option<Result<Dynamic, construction::Error>> {
        // A script impl's associated type the runner names by a proxy.
        if let Some(ty) = self.associated.get(path) {
            return Some(self.default_for_type(ty, &mut BTreeSet::new()));
        }
        let (identity, definition) = self.script_by_path(path)?;
        Some(self.materialize_default(identity, &definition.schema))
    }

    /// The script type the runner names by `path`, as a class stand-in's
    /// tag names it (D1125.1). `None` when the program has no such type.
    #[cfg(feature = "rust-import")]
    pub(crate) fn script_at(&self, path: &str) -> Option<&type_def::Identity> {
        self.script_by_path(path).map(|(identity, _)| identity)
    }

    /// The script type the runner names by `path` (D594): the crate's own
    /// where a module with its own `main` counts one there too, named by
    /// its index in a universe runner.
    #[cfg(feature = "rust-import")]
    fn script_by_path(&self, path: &str) -> Option<(&type_def::Identity, &Definition)> {
        let named = || self.crossing.iter().filter(|known| known.name == path);
        let path = named()
            .find(|known| known.root)
            .or_else(|| named().next())
            .map_or(path, |known| known.path.as_str());
        // The first in the identities' order, where two match.
        self.definitions
            .iter()
            .filter(|(identity, _)| {
                let type_def::Identity::Script(key) = identity else {
                    return false;
                };
                let mut segments = path.rsplit("::");
                segments.next() == Some(key.name())
                    && key
                        .modules()
                        .iter()
                        .rev()
                        .map(ImmutableString::as_str)
                        .eq(segments)
            })
            .min_by_key(|(identity, _)| *identity)
            .map(|(identity, definition)| (identity, &**definition))
    }

    pub(crate) fn materialize_default(
        &self,
        identity: &type_def::Identity,
        schema: &schema::Fingerprint,
    ) -> Result<Dynamic, construction::Error> {
        self.default_nominal(identity, schema, &mut BTreeSet::new())
    }

    fn default_nominal(
        &self,
        identity: &type_def::Identity,
        schema: &schema::Fingerprint,
        active: &mut BTreeSet<type_def::Identity>,
    ) -> Result<Dynamic, construction::Error> {
        let definition = self.definition(identity, schema)?;
        if !definition.capabilities.contains(capability::Kind::Default) {
            return Err(construction::Error::MissingDefault {
                target: identity.clone(),
            });
        }
        let Shape::Struct(fields) = &definition.shape else {
            // A derived `Default` builds the `#[default]` unit variant.
            let Some(variant) = &definition.default_variant else {
                return Err(construction::Error::KindMismatch {
                    target: identity.clone(),
                    expected: construction::Kind::Struct,
                    actual: construction::Kind::Enum,
                });
            };
            let proof = self.prove_enum(identity, schema, variant, Default::default())?;
            return nominal::Enum::construct(self, identity, schema, variant, proof)
                .map(Into::into);
        };
        if !active.insert(identity.clone()) {
            return Err(construction::Error::RecursiveDefault {
                target: identity.clone(),
            });
        }
        let members = fields
            .iter()
            .enumerate()
            .map(|(index, ty)| {
                self.default_for_type(ty, active)
                    .map_err(|source| construction::Error::Member {
                        target: identity.clone(),
                        index,
                        source: Box::new(source),
                    })
            })
            .collect::<Result<nominal::Members, _>>();
        active.remove(identity);
        let members = members?;
        let proof = self.prove_struct(identity, schema, members)?;
        nominal::Struct::construct(self, identity, schema, proof).map(Into::into)
    }

    fn default_for_type(
        &self,
        ty: &resolved::Type,
        active: &mut BTreeSet<type_def::Identity>,
    ) -> Result<Dynamic, construction::Error> {
        match ty {
            resolved::Type::Unit(_) => Ok(Dynamic::UNIT),
            resolved::Type::Tuple { members, .. } => members
                .iter()
                .map(|member| self.default_for_type(member, active))
                .collect::<Result<crate::Array, _>>()
                .map(Dynamic::from_array),
            resolved::Type::Path(_) if let Some(inner) = ty.box_element() => {
                self.default_for_type(inner, active)
            }
            // `Rc<T>` and `Arc<T>`: a new allocation of `T`'s default; a
            // `Weak`, `Weak::new()`.
            resolved::Type::Path(_) if let Some(inner) = ty.counted_element() => self
                .default_for_type(inner, active)
                .map(crate::std_value::counted::new),
            resolved::Type::Path(_) if ty.weak_element().is_some() => {
                Ok(crate::std_value::counted::weak())
            }
            resolved::Type::Path(_)
                if let Some((element, length)) = ty.array_element()
                    && let Some(length) = length.fixed() =>
            {
                (0..length)
                    .map(|_| self.default_for_type(element, active))
                    .collect::<Result<crate::Array, _>>()
                    .map(Dynamic::from_array)
            }
            // `[T; N]` of a const parameter has no `Default`, as in Rust.
            resolved::Type::Path(_) if ty.array_element().is_some() => {
                Err(construction::Error::ValueType {
                    expected: type_name(ty),
                    actual: "no executable Default implementation".into(),
                })
            }
            resolved::Type::Reference { .. } => Err(construction::Error::ValueType {
                expected: type_name(ty),
                actual: "no executable Default implementation".into(),
            }),
            // `RefCell<T>` and `Cell<T>`: a cell of `T`'s default.
            resolved::Type::Path(_) if let Some((cell, inner)) = ty.cell_element() => {
                let plain = cell == "Cell";
                self.default_for_type(inner, active)
                    .map(|value| crate::std_value::cell::made(value, plain))
            }
            resolved::Type::Path(_) if let Some(inner) = ty.reverse_element() => self
                .default_for_type(inner, active)
                .map(|value| Dynamic::from(std::cmp::Reverse(value))),
            resolved::Type::Path(path) => match &path.target {
                resolved::Target::Builtin => match crate::host::runtime_builtin(&path.name) {
                    "Option" => Ok(crate::option::none()),
                    "Vec" | "VecDeque" | "HashMap" | "HashSet" | "BTreeMap" | "BTreeSet" => {
                        Ok(Dynamic::from_array(crate::Array::new()))
                    }
                    "bool" => Ok(false.into()),
                    "char" => Ok('\0'.into()),
                    "i64" | "i128" => Ok(0_i64.into()),
                    "f64" => Ok(0.0_f64.into()),
                    "String" => Ok(ImmutableString::new().into()),
                    "Duration" => Ok(Dynamic::from(std::time::Duration::ZERO)),
                    // `Range<T>`'s derived `Default`, `T`'s at both ends.
                    "Range" => {
                        let element = match path.arguments.first() {
                            Some(resolved::Argument::Type(element)) => {
                                self.default_for_type(element, active)?
                            }
                            _ => Dynamic::UNIT,
                        };
                        crate::std_value::range::empty(&element).ok_or_else(|| {
                            construction::Error::ValueType {
                                expected: path.name.clone(),
                                actual: "no executable Default implementation".into(),
                            }
                        })
                    }
                    "RangeFull" => Ok(Dynamic::from(..)),
                    _ => Err(construction::Error::ValueType {
                        expected: path.name.clone(),
                        actual: "no executable Default implementation".into(),
                    }),
                },
                resolved::Target::Script { identity, .. } => {
                    let nested = self.definitions.get(identity).ok_or_else(|| {
                        construction::Error::UnknownTarget {
                            target: identity.clone(),
                        }
                    })?;
                    self.default_nominal(identity, &nested.schema.clone(), active)
                }
                resolved::Target::Parameter
                | resolved::Target::Opaque(_)
                | resolved::Target::Projection(..)
                | resolved::Target::Alias(_)
                | resolved::Target::Std(_) => Err(construction::Error::ValueType {
                    expected: path.name.clone(),
                    actual: "no executable Default implementation of a generic parameter".into(),
                }),
                resolved::Target::Host { definition, .. } => {
                    if let Some(value) = definition
                        .native_identity()
                        .and_then(crate::host::value::host_default)
                    {
                        return Ok(value);
                    }
                    // An imported type's own `Default`, which the runner
                    // registered (D594).
                    if let Some(value) = definition.identity().imported().and_then(|identity| {
                        crate::host::value::imported_default(identity.as_bytes())
                    }) {
                        return Ok(value);
                    }
                    let _ = definition;
                    Err(construction::Error::ValueType {
                        expected: path.name.clone(),
                        actual: "no executable host Default implementation".into(),
                    })
                }
            },
        }
    }

    fn definition(
        &self,
        identity: &type_def::Identity,
        schema: &schema::Fingerprint,
    ) -> Result<&Definition, construction::Error> {
        if let Some(definition) = self.by_schema.get(&schema.address()) {
            // A schema's parts name its type, so the model's own schema is
            // its own type's.
            debug_assert!(self
                .definitions
                .get(identity)
                .is_some_and(|known| crate::Shared::ptr_eq(known, definition)));
            return Ok(definition);
        }
        let Some(definition) = self.definitions.get(identity) else {
            return Err(construction::Error::UnknownTarget {
                target: identity.clone(),
            });
        };
        if &definition.schema != schema {
            return Err(construction::Error::SchemaMismatch {
                target: identity.clone(),
            });
        }
        Ok(definition)
    }

    /// Validate the members a construction is given: each member's own
    /// identity, schema and arity (D1151.1). A nested value was checked
    /// whole where it was built, so it is not walked again.
    fn validate_members(
        &self,
        identity: &type_def::Identity,
        variant: Option<&str>,
        members: &[Dynamic],
        expected: &[resolved::Type],
    ) -> Result<(), construction::Error> {
        self.validate_members_with_shared(
            identity,
            variant,
            members,
            expected,
            Reach::Own,
            &mut BTreeSet::new(),
        )
    }

    fn validate_members_with_shared(
        &self,
        identity: &type_def::Identity,
        variant: Option<&str>,
        members: &[Dynamic],
        expected: &[resolved::Type],
        reach: Reach,
        shared: &mut BTreeSet<usize>,
    ) -> Result<(), construction::Error> {
        validate_arity(identity, variant, members, expected)?;
        for (index, (value, ty)) in members.iter().zip(expected).enumerate() {
            self.validate_type(value, ty, reach, shared)
                .map_err(|source| construction::Error::Member {
                    target: identity.clone(),
                    index,
                    source: Box::new(source),
                })?;
        }
        Ok(())
    }

    /// Validate `value` as a member of type `expected`. With
    /// [`Reach::Own`], a sequence's elements and a script value's members
    /// are not walked.
    fn validate_type(
        &self,
        value: &Dynamic,
        expected: &resolved::Type,
        reach: Reach,
        shared: &mut BTreeSet<usize>,
    ) -> Result<(), construction::Error> {
        // A part a move took out of its local, which Rust leaves
        // inaccessible, is `()` (`__rawr_clear`).
        if value.is_unit() {
            return Ok(());
        }
        // A number, a `bool`, a `char` or a `String`, which a struct's
        // fields hold most, is checked by its value's kind alone.
        if let Some(matches) = scalar_matches(value, expected) {
            return if matches {
                Ok(())
            } else {
                Err(construction::Error::ValueType {
                    expected: type_name(expected),
                    actual: value.type_name().into(),
                })
            };
        }
        if let Some(element) = expected.option_element() {
            return match crate::option::read(value) {
                Some(Some(inner)) => self.validate_type(&inner, element, reach, shared),
                Some(None) => Ok(()),
                None => Err(construction::Error::ValueType {
                    expected: type_name(expected),
                    actual: value.type_name().into(),
                }),
            };
        }
        if let Some(element) = expected.sequence_element() {
            // A native vector a script made (D651): its elements are native
            // values its exact witness proved where the vector was made.
            if crate::place::get(value)
                .is_some_and(|place| place.witness().sequence_element().is_some())
            {
                return Ok(());
            }
            let Ok(array) = value.as_array_ref() else {
                return Err(construction::Error::ValueType {
                    expected: type_name(expected),
                    actual: value.type_name().into(),
                });
            };
            if matches!(reach, Reach::Own) {
                return Ok(());
            }
            return array
                .iter()
                .try_for_each(|value| self.validate_type(value, element, reach, shared));
        }
        if let Some((element, length)) = expected.array_element() {
            let array = value
                .as_array_ref()
                .ok()
                .filter(|array| length.admits(array.len()))
                .ok_or_else(|| construction::Error::ValueType {
                    expected: type_name(expected),
                    actual: value.type_name().into(),
                })?;
            if matches!(reach, Reach::Own) {
                return Ok(());
            }
            return array
                .iter()
                .try_for_each(|value| self.validate_type(value, element, reach, shared));
        }
        if let Some(element) = expected.box_element() {
            return self.validate_type(value, element, reach, shared);
        }
        // An `Rc`'s or `Arc`'s value was checked where it was made.
        let pointer = if expected.counted_element().is_some() {
            Some(crate::std_value::counted::value(value).is_some())
        } else if expected.weak_element().is_some() {
            Some(crate::std_value::counted::is_weak(value))
        } else {
            None
        };
        if let Some(pointer) = pointer {
            return if pointer {
                Ok(())
            } else {
                Err(construction::Error::ValueType {
                    expected: type_name(expected),
                    actual: value.type_name().into(),
                })
            };
        }

        // A `RefCell`'s value is checked where it is stored.
        if expected.cell_element().is_some() {
            return if crate::std_value::cell::is_cell(value) {
                Ok(())
            } else {
                Err(construction::Error::ValueType {
                    expected: type_name(expected),
                    actual: value.type_name().into(),
                })
            };
        }
        // A shared reference, as a `&'a State` field, is its referent's
        // value at runtime.
        if let resolved::Type::Reference {
            mutable: false,
            target,
            ..
        } = expected
        {
            return self.validate_type(value, target, reach, shared);
        }
        // A `&mut` field holds the reference to its place (D1113): the
        // shared handle of the place's local, then the path below it.
        if let resolved::Type::Reference { mutable: true, .. } = expected
            && value
                .as_array_ref()
                .is_ok_and(|path| path.first().is_some_and(Dynamic::is_shared))
        {
            return Ok(());
        }
        if let Some((ok, err)) = expected.result_elements() {
            return match crate::result::read(value) {
                Some(Ok(inner)) => self.validate_type(&inner, ok, reach, shared),
                Some(Err(inner)) => self.validate_type(&inner, err, reach, shared),
                None => Err(construction::Error::ValueType {
                    expected: type_name(expected),
                    actual: value.type_name().into(),
                }),
            };
        }
        let resolved::Type::Path(path) = expected else {
            return matches_simple_type(value, expected);
        };
        let resolved::Target::Script {
            definition,
            identity,
        } = &path.target
        else {
            return matches_simple_type(value, expected);
        };
        let definition = self
            .by_id
            .get(definition)
            .or_else(|| self.definitions.get(identity))
            .ok_or_else(|| construction::Error::UnknownTarget {
                target: identity.clone(),
            })?;
        self.validate_nominal(value, identity, definition, reach, shared)
    }

    fn validate_nominal(
        &self,
        value: &Dynamic,
        identity: &type_def::Identity,
        definition: &Definition,
        reach: Reach,
        shared: &mut BTreeSet<usize>,
    ) -> Result<(), construction::Error> {
        if let Union::Shared(cell, ..) = &value.0 {
            let address = crate::Shared::as_ptr(cell).cast::<()>() as usize;
            if !shared.insert(address) {
                return Err(construction::Error::Cycle {
                    target: identity.clone(),
                });
            }
            let guard = crate::func::shared_read(cell);
            let result = self.validate_nominal(&guard, identity, definition, reach, shared);
            shared.remove(&address);
            return result;
        }

        match (&value.0, &definition.shape) {
            (Union::Struct(value, ..), Shape::Struct(fields)) => {
                validate_identity_schema(value.identity(), value.schema(), identity, definition)?;
                match reach {
                    Reach::Whole => self.validate_members_with_shared(
                        identity,
                        None,
                        value.fields(),
                        fields,
                        reach,
                        shared,
                    ),
                    Reach::Own => validate_arity(identity, None, value.fields(), fields),
                }
            }
            (Union::Enum(value, ..), Shape::Enum(variants)) => {
                validate_identity_schema(value.identity(), value.schema(), identity, definition)?;
                let Some(payload) = variants.get(value.variant()) else {
                    return Err(construction::Error::UnknownVariant {
                        target: identity.clone(),
                        variant: value.variant().name().into(),
                    });
                };
                let variant = Some(value.variant().name());
                match reach {
                    Reach::Whole => self.validate_members_with_shared(
                        identity,
                        variant,
                        value.payload(),
                        payload,
                        reach,
                        shared,
                    ),
                    Reach::Own => validate_arity(identity, variant, value.payload(), payload),
                }
            }
            (Union::Struct(..), Shape::Enum(_)) => Err(construction::Error::KindMismatch {
                target: identity.clone(),
                expected: construction::Kind::Enum,
                actual: construction::Kind::Struct,
            }),
            (Union::Enum(..), Shape::Struct(_)) => Err(construction::Error::KindMismatch {
                target: identity.clone(),
                expected: construction::Kind::Struct,
                actual: construction::Kind::Enum,
            }),
            _ => Err(construction::Error::ValueType {
                expected: identity_name(identity),
                actual: value.type_name().into(),
            }),
        }
    }

    fn validate_nominal_exact(
        &self,
        value: &Dynamic,
        identity: &type_def::Identity,
        definition: &Definition,
        parameters: &[(ImmutableString, crate::host::runtime::type_ref::Type)],
        registry: &crate::host::runtime::Registry,
        shared: &mut BTreeSet<usize>,
    ) -> Result<(), crate::host::runtime::type_ref::Error> {
        if let Union::Shared(cell, ..) = &value.0 {
            let address = crate::Shared::as_ptr(cell).cast::<()>() as usize;
            if !shared.insert(address) {
                return Err(crate::program::construction::Error::Cycle {
                    target: identity.clone(),
                }
                .into());
            }
            let guard = crate::func::shared_read(cell);
            let result = self
                .validate_nominal_exact(&guard, identity, definition, parameters, registry, shared);
            shared.remove(&address);
            return result;
        }

        let (members, expected, variant) = match (&value.0, &definition.shape) {
            (Union::Struct(value, ..), Shape::Struct(fields)) => {
                validate_identity_schema(value.identity(), value.schema(), identity, definition)?;
                (value.fields(), fields.as_ref(), None)
            }
            (Union::Enum(value, ..), Shape::Enum(variants)) => {
                validate_identity_schema(value.identity(), value.schema(), identity, definition)?;
                let expected = variants.get(value.variant()).ok_or_else(|| {
                    crate::program::construction::Error::UnknownVariant {
                        target: identity.clone(),
                        variant: value.variant().name().into(),
                    }
                })?;
                (
                    value.payload(),
                    expected.as_ref(),
                    Some(value.variant().name().into()),
                )
            }
            (Union::Struct(..), Shape::Enum(_)) => {
                return Err(crate::program::construction::Error::KindMismatch {
                    target: identity.clone(),
                    expected: construction::Kind::Enum,
                    actual: construction::Kind::Struct,
                }
                .into());
            }
            (Union::Enum(..), Shape::Struct(_)) => {
                return Err(crate::program::construction::Error::KindMismatch {
                    target: identity.clone(),
                    expected: construction::Kind::Struct,
                    actual: construction::Kind::Enum,
                }
                .into());
            }
            _ => {
                return Err(crate::program::construction::Error::ValueType {
                    expected: identity_name(identity),
                    actual: value.type_name().into(),
                }
                .into());
            }
        };

        if members.len() != expected.len() {
            return Err(crate::program::construction::Error::InvalidArity {
                target: identity.clone(),
                variant,
                expected: expected.len(),
                actual: members.len(),
            }
            .into());
        }
        for (index, (member, expected)) in members.iter().zip(expected).enumerate() {
            // A generic type's value does not carry its type arguments, so a
            // member of a parameter's type (`content: W`) holds any value,
            // unless the witness gave the arguments (review 1).
            if names_parameter(expected) && parameters.is_empty() {
                continue;
            }
            // Nor does it carry what a projection of a parameter is at those
            // arguments, as `class: Theme::Class<'a>` of iced's `Container`
            // at iced's `Theme`: the impl the arguments select gives it, and
            // the member holds that value.
            if names_projection(expected) {
                continue;
            }
            let ty =
                crate::host::runtime::type_ref::Type::from_resolved_in(expected, self, parameters)?;
            ty.validate(member, self, registry).map_err(|source| {
                crate::host::runtime::type_ref::Error::Member {
                    target: identity.clone(),
                    index,
                    source: Box::new(source),
                }
            })?;
        }
        Ok(())
    }
}

/// Whether `ty` names a projection anywhere, as `Theme::Class<'a>`.
fn names_projection(ty: &crate::resolved::Type) -> bool {
    use crate::resolved::{Argument, Target, Type};
    match ty {
        Type::Unit(_) => false,
        Type::Tuple { members, .. } => members.iter().any(names_projection),
        Type::Reference { target, .. } => names_projection(target),
        Type::Path(path) => {
            matches!(path.target, Target::Projection(..))
                || path.arguments.iter().any(|argument| match argument {
                    Argument::Type(ty) => names_projection(ty),
                    Argument::Lifetime(_) => false,
                })
        }
    }
}

/// Whether `ty` names a generic parameter anywhere.
fn names_parameter(ty: &crate::resolved::Type) -> bool {
    use crate::resolved::{Argument, Target, Type};
    match ty {
        Type::Unit(_) => false,
        Type::Tuple { members, .. } => members.iter().any(names_parameter),
        Type::Reference { target, .. } => names_parameter(target),
        Type::Path(path) => {
            matches!(path.target, Target::Parameter | Target::Projection(..))
                || path.arguments.iter().any(|argument| match argument {
                    Argument::Type(ty) => names_parameter(ty),
                    Argument::Lifetime(_) => false,
                })
        }
    }
}

impl Construction {
    pub(crate) fn into_struct(
        self,
        model: &Model,
        expected_identity: &type_def::Identity,
        expected_schema: &schema::Fingerprint,
    ) -> Result<StructConstruction, construction::Error> {
        self.verify(model, expected_identity, expected_schema)?;
        if !matches!(self.target, Target::Struct) {
            return Err(construction::Error::KindMismatch {
                target: self.kind.identity().clone(),
                expected: construction::Kind::Struct,
                actual: construction::Kind::Enum,
            });
        }
        Ok((self.kind, self.members))
    }

    pub(crate) fn into_enum(
        self,
        model: &Model,
        expected_identity: &type_def::Identity,
        expected_schema: &schema::Fingerprint,
        expected_variant: &nominal::variant::Id,
    ) -> Result<EnumConstruction, construction::Error> {
        self.verify(model, expected_identity, expected_schema)?;
        let Target::Enum(actual_variant) = self.target else {
            return Err(construction::Error::KindMismatch {
                target: self.kind.identity().clone(),
                expected: construction::Kind::Enum,
                actual: construction::Kind::Struct,
            });
        };
        if &actual_variant != expected_variant {
            return Err(construction::Error::VariantMismatch {
                target: self.kind.identity().clone(),
                expected: expected_variant.name().into(),
                actual: actual_variant.name().into(),
            });
        }
        Ok((self.kind, actual_variant, self.members))
    }

    fn verify(
        &self,
        model: &Model,
        expected_identity: &type_def::Identity,
        expected_schema: &schema::Fingerprint,
    ) -> Result<(), construction::Error> {
        if self.generation != model.generation {
            return Err(construction::Error::CrossGeneration {
                issued: self.generation,
                current: model.generation,
            });
        }
        if self.kind.schema().is(expected_schema) {
            // A schema's parts name its type.
            model.definition(expected_identity, expected_schema)?;
            return Ok(());
        }
        if self.kind.identity() != expected_identity {
            return Err(construction::Error::TargetMismatch {
                expected: expected_identity.clone(),
                actual: self.kind.identity().clone(),
            });
        }
        if self.kind.schema() != expected_schema {
            return Err(construction::Error::SchemaMismatch {
                target: self.kind.identity().clone(),
            });
        }
        model.definition(expected_identity, expected_schema)?;
        Ok(())
    }
}

/// How much of a value a validation reaches.
#[derive(Clone, Copy)]
enum Reach {
    /// The value and every member below it.
    Whole,
    /// The value's own identity, schema and arity.
    Own,
}

/// Whether `members` are as many as the `expected` types of `identity`'s
/// fields, or of its `variant`'s payload.
fn validate_arity(
    identity: &type_def::Identity,
    variant: Option<&str>,
    members: &[Dynamic],
    expected: &[resolved::Type],
) -> Result<(), construction::Error> {
    if members.len() != expected.len() {
        return Err(construction::Error::InvalidArity {
            target: identity.clone(),
            variant: variant.map(Into::into),
            expected: expected.len(),
            actual: members.len(),
        });
    }
    Ok(())
}

fn validate_identity_schema(
    actual_identity: &type_def::Identity,
    actual_schema: &schema::Fingerprint,
    expected_identity: &type_def::Identity,
    expected: &Definition,
) -> Result<(), construction::Error> {
    // A schema's parts name its type: the definition's own schema is its
    // type's, in its representation.
    if actual_schema.is(&expected.schema) {
        return Ok(());
    }
    if actual_identity != expected_identity {
        return Err(construction::Error::TargetMismatch {
            expected: expected_identity.clone(),
            actual: actual_identity.clone(),
        });
    }
    // A value an earlier generation made stays valid while its
    // representation does, whatever its type derives now (D553.6).
    if !actual_schema.same_representation(&expected.schema) {
        return Err(construction::Error::SchemaMismatch {
            target: expected_identity.clone(),
        });
    }
    Ok(())
}

/// Whether `value` is of the scalar type `expected` names, as
/// `nominal::matches_type` decides it: `None` when `expected` is no
/// builtin scalar.
fn scalar_matches(value: &Dynamic, expected: &resolved::Type) -> Option<bool> {
    let resolved::Type::Path(path) = expected else {
        return None;
    };
    if !matches!(path.target, resolved::Target::Builtin) || !path.arguments.is_empty() {
        return None;
    }
    Some(match path.name.as_str() {
        "i8" | "i16" | "i32" | "i64" | "isize" | "u8" | "u16" | "u32" | "u64" | "usize" => {
            value.is_int()
        }
        "f32" | "f64" => value.is_float(),
        "bool" => value.is_bool(),
        "char" => value.is_char(),
        "String" => value.is_string(),
        _ => return None,
    })
}

fn matches_simple_type(
    value: &Dynamic,
    expected: &resolved::Type,
) -> Result<(), construction::Error> {
    if nominal::matches_type(value, expected) {
        Ok(())
    } else {
        Err(construction::Error::ValueType {
            expected: type_name(expected),
            actual: value.type_name().into(),
        })
    }
}

fn type_name(ty: &resolved::Type) -> ImmutableString {
    match ty {
        resolved::Type::Unit(_) => "()".into(),
        resolved::Type::Tuple { members, .. } => format!(
            "({})",
            members.iter().map(type_name).collect::<Vec<_>>().join(", ")
        )
        .into(),
        resolved::Type::Reference { .. } => "reference".into(),
        resolved::Type::Path(_) if let Some((element, length)) = ty.array_element() => {
            format!("[{}; {length}]", type_name(element)).into()
        }
        resolved::Type::Path(path) => path.name.clone(),
    }
}

fn identity_name(identity: &type_def::Identity) -> ImmutableString {
    match identity {
        type_def::Identity::Host(identity) => format!("host::{identity:?}").into(),
        type_def::Identity::Script(key) => key.to_string().into(),
    }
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
        .map(|declared| declared.definition.id())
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
        item::Kind::Struct(item) => Declared {
            definition: definitions[&item.definition],
            name: item.name.text.clone(),
            generics: generics(&item.generics),
            layout: Layout::Struct {
                named: matches!(item.form, crate::item::StructForm::Named),
                fields: item
                    .fields
                    .iter()
                    .map(|field| Field {
                        name: field.name.text.clone(),
                        ty: field.ty.clone(),
                        attributes: field
                            .attributes
                            .iter()
                            .filter(|attribute| {
                                attribute.path.global
                                    || !crate::item::inert(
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
                    })
                    .collect(),
            },
        },
        item::Kind::Enum(item) => Declared {
            definition: definitions[&item.definition],
            name: item.name.text.clone(),
            generics: generics(&item.generics),
            layout: Layout::Enum(
                item.variants
                    .iter()
                    .map(|variant| Variant {
                        id: nominal::variant::Id::from_name(&variant.name),
                        fields: variant
                            .fields
                            .as_ref()
                            .map(|fields| fields.iter().map(|field| field.text.clone()).collect()),
                        payload: variant.payload.clone(),
                        default: variant.default.is_some(),
                    })
                    .collect(),
            ),
        },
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
            let crossed = Crossed {
                path: modules
                    .iter()
                    .map(ImmutableString::as_str)
                    .chain([key.name()])
                    .collect::<Vec<_>>()
                    .join("::"),
                name: crossing_name(*index),
                root: space.is_empty(),
            };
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
pub(crate) fn mirroring(model: Model, program: &Program, host: &crate::host::Registry) -> Model {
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
) -> BTreeMap<String, Box<[Option<crate::host::runtime::type_ref::Type>]>> {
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
                crate::host::runtime::type_ref::Type::from_resolved_in(ty, model, &[]).ok()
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
                    span: crate::Span::NONE,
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
mod tests {
    use crate::program::{construction, GenerationId};
    use crate::resolve::{self, item};
    use crate::types::nominal::{self, variant};
    use crate::{host, type_def, Dynamic, Engine};

    #[test]
    fn proof_owns_the_exact_values_that_were_validated() {
        let program = resolve("enum Message { Add(i64) }");
        let model = super::new(GenerationId::issue(), &program);
        let (definition, item) = enum_definition(&program, "Message");
        let identity = identity(definition);
        let variant = variant::Id::from_name(&item.variants[0].name);
        let mut loose = Dynamic::from(42_i64);
        let proof = model
            .prove_enum(
                &identity,
                definition.schema(),
                &variant,
                smallvec::smallvec![loose.clone()],
            )
            .unwrap();

        loose = Dynamic::from(7_i64);
        let value =
            nominal::Enum::construct(&model, &identity, definition.schema(), &variant, proof)
                .unwrap();

        assert_eq!(loose.as_int().unwrap(), 7);
        assert_eq!(value.payload()[0].as_int().unwrap(), 42);
    }

    #[test]
    fn proof_rejects_an_equivalent_but_distinct_generation() {
        let program = resolve("struct Counter { value: i64 }");
        let issued = super::new(GenerationId::issue(), &program);
        let current = super::new(GenerationId::issue(), &program);
        let definition = struct_definition(&program, "Counter").0;
        let identity = identity(definition);
        let proof = issued
            .prove_struct(
                &identity,
                definition.schema(),
                smallvec::smallvec![Dynamic::from(42_i64)],
            )
            .unwrap();

        assert!(matches!(
            nominal::Struct::construct(&current, &identity, definition.schema(), proof,),
            Err(construction::Error::CrossGeneration { .. })
        ));
    }

    #[test]
    fn proof_rejects_target_kind_schema_and_variant_substitution() {
        let source =
            "struct A { value: i64 } struct B { value: i64 } enum Choice { A(i64), B(i64) }";
        let program = resolve(source);
        let generation = GenerationId::issue();
        let model = super::new(generation, &program);
        let a = struct_definition(&program, "A").0;
        let b = struct_definition(&program, "B").0;
        let a_identity = identity(a);
        let b_identity = identity(b);
        let target_proof = model
            .prove_struct(
                &a_identity,
                a.schema(),
                smallvec::smallvec![Dynamic::from(1_i64)],
            )
            .unwrap();
        assert!(matches!(
            nominal::Struct::construct(&model, &b_identity, b.schema(), target_proof,),
            Err(construction::Error::TargetMismatch { .. })
        ));

        let (choice, choice_item) = enum_definition(&program, "Choice");
        let choice_identity = identity(choice);
        let first = variant::Id::from_name(&choice_item.variants[0].name);
        let second = variant::Id::from_name(&choice_item.variants[1].name);
        let kind_proof = model
            .prove_enum(
                &choice_identity,
                choice.schema(),
                &first,
                smallvec::smallvec![Dynamic::from(1_i64)],
            )
            .unwrap();
        assert!(matches!(
            nominal::Struct::construct(&model, &choice_identity, choice.schema(), kind_proof,),
            Err(construction::Error::KindMismatch { .. })
        ));

        let variant_proof = model
            .prove_enum(
                &choice_identity,
                choice.schema(),
                &first,
                smallvec::smallvec![Dynamic::from(1_i64)],
            )
            .unwrap();
        assert!(matches!(
            nominal::Enum::construct(
                &model,
                &choice_identity,
                choice.schema(),
                &second,
                variant_proof,
            ),
            Err(construction::Error::VariantMismatch { .. })
        ));

        let changed = resolve("struct A { value: bool }");
        let changed_model = super::new(generation, &changed);
        let changed_a = struct_definition(&changed, "A").0;
        let schema_proof = model
            .prove_struct(
                &a_identity,
                a.schema(),
                smallvec::smallvec![Dynamic::from(1_i64)],
            )
            .unwrap();
        assert!(matches!(
            nominal::Struct::construct(
                &changed_model,
                &a_identity,
                changed_a.schema(),
                schema_proof,
            ),
            Err(construction::Error::SchemaMismatch { .. })
        ));
    }

    #[test]
    fn validator_rejects_wrong_arity_and_stale_nested_schema() {
        let program = resolve("struct Inner { value: i64 } struct Outer { inner: Inner } enum Event { Move(i64, bool) }");
        let model = super::new(GenerationId::issue(), &program);
        let (event, event_item) = enum_definition(&program, "Event");
        let event_identity = identity(event);
        let move_variant = variant::Id::from_name(&event_item.variants[0].name);
        assert!(matches!(
            model.prove_enum(
                &event_identity,
                event.schema(),
                &move_variant,
                smallvec::smallvec![Dynamic::from(1_i64)],
            ),
            Err(construction::Error::InvalidArity {
                expected: 2,
                actual: 1,
                ..
            })
        ));

        let old_inner = struct_definition(&program, "Inner").0;
        let old_identity = identity(old_inner);
        let inner_proof = model
            .prove_struct(
                &old_identity,
                old_inner.schema(),
                smallvec::smallvec![Dynamic::from(1_i64)],
            )
            .unwrap();
        let inner: Dynamic =
            nominal::Struct::construct(&model, &old_identity, old_inner.schema(), inner_proof)
                .unwrap()
                .into();

        let changed = resolve("struct Inner { value: bool } struct Outer { inner: Inner }");
        let changed_model = super::new(GenerationId::issue(), &changed);
        let outer = struct_definition(&changed, "Outer").0;
        let outer_identity = identity(outer);
        assert!(matches!(
            changed_model.prove_struct(
                &outer_identity,
                outer.schema(),
                smallvec::smallvec![inner],
            ),
            Err(construction::Error::Member { source, .. })
                if matches!(*source, construction::Error::SchemaMismatch { .. })
        ));
    }

    /// D1151.1: a construction checks each field's own identity, schema and
    /// arity, and does not walk a sequence field's elements, which were
    /// checked where they were built. A whole-value check still does.
    #[test]
    fn construction_checks_each_field_s_own_schema_and_not_its_subtree() {
        let program = resolve("struct Inner { value: i64 } struct Outer { items: Vec<Inner> }");
        let model = super::new(GenerationId::issue(), &program);
        let inner = struct_definition(&program, "Inner").0;
        let inner_identity = identity(inner);
        let proof = model
            .prove_struct(
                &inner_identity,
                inner.schema(),
                smallvec::smallvec![Dynamic::from(1_i64)],
            )
            .unwrap();
        let old: Dynamic =
            nominal::Struct::construct(&model, &inner_identity, inner.schema(), proof)
                .unwrap()
                .into();

        let changed = resolve("struct Inner { value: bool } struct Outer { items: Vec<Inner> }");
        let changed_model = super::new(GenerationId::issue(), &changed);
        let outer = struct_definition(&changed, "Outer").0;
        let outer_identity = identity(outer);
        let items = Dynamic::from_array(vec![old]);
        let proof = changed_model
            .prove_struct(&outer_identity, outer.schema(), smallvec::smallvec![items])
            .unwrap();
        let value: Dynamic =
            nominal::Struct::construct(&changed_model, &outer_identity, outer.schema(), proof)
                .unwrap()
                .into();

        assert!(matches!(
            changed_model.validate_value(&value, &outer_identity, outer.schema()),
            Err(construction::Error::Member { .. })
        ));
    }

    /// A save that changes a struct's fields makes a new model, which
    /// finds no definition by the old schema: a construction and a
    /// method's entry check against the new one.
    #[test]
    fn a_saved_struct_is_checked_against_its_new_schema() {
        let program = resolve("struct State { value: i64 }");
        let model = super::new(GenerationId::issue(), &program);
        let state = struct_definition(&program, "State").0;
        let state_identity = identity(state);
        let fields = || smallvec::smallvec![Dynamic::from(1_i64)];
        let proof = model
            .prove_struct(&state_identity, state.schema(), fields())
            .unwrap();
        let old: Dynamic =
            nominal::Struct::construct(&model, &state_identity, state.schema(), proof)
                .unwrap()
                .into();
        assert!(model
            .validate_entry(&old, &state_identity, state.schema())
            .is_ok());

        let saved = resolve("struct State { value: i64, ready: bool }");
        let saved_model = super::new(GenerationId::issue(), &saved);
        let new_state = struct_definition(&saved, "State").0;
        assert!(matches!(
            saved_model.prove_struct(&state_identity, state.schema(), fields()),
            Err(construction::Error::SchemaMismatch { .. })
        ));
        assert!(matches!(
            saved_model.validate_entry(&old, &state_identity, new_state.schema()),
            Err(construction::Error::SchemaMismatch { .. })
        ));
        let proof = saved_model
            .prove_struct(
                &state_identity,
                new_state.schema(),
                smallvec::smallvec![Dynamic::from(1_i64), Dynamic::from(true)],
            )
            .unwrap();
        let new: Dynamic =
            nominal::Struct::construct(&saved_model, &state_identity, new_state.schema(), proof)
                .unwrap()
                .into();
        assert!(saved_model
            .validate_entry(&new, &state_identity, new_state.schema())
            .is_ok());
        assert!(matches!(
            model.validate_entry(&new, &state_identity, state.schema()),
            Err(construction::Error::SchemaMismatch { .. })
        ));

        // A save that keeps the fields keeps the old value valid (D553.6).
        let kept = resolve("#[derive(Clone)] struct State { value: i64 }");
        let kept_model = super::new(GenerationId::issue(), &kept);
        let kept_state = struct_definition(&kept, "State").0;
        assert!(kept_model
            .validate_entry(&old, &state_identity, kept_state.schema())
            .is_ok());
    }

    /// A scalar field is checked by its value's kind: a number of the
    /// other kind, or a `String` where a `bool` is, is refused.
    #[test]
    fn a_scalar_field_is_checked_by_its_values_kind() {
        let program = resolve("struct Sample { width: f32, count: u8, on: bool, name: String }");
        let model = super::new(GenerationId::issue(), &program);
        let sample = struct_definition(&program, "Sample").0;
        let sample_identity = identity(sample);
        let prove = |fields: Vec<Dynamic>| {
            model.prove_struct(&sample_identity, sample.schema(), fields.into())
        };
        let text = || Dynamic::from(crate::ImmutableString::from("a"));
        assert!(prove(vec![
            Dynamic::from_float(1.5),
            Dynamic::from(3_i64),
            Dynamic::from(true),
            text()
        ])
        .is_ok());
        for fields in [
            vec![
                Dynamic::from(1_i64),
                Dynamic::from(3_i64),
                Dynamic::from(true),
                text(),
            ],
            vec![
                Dynamic::from_float(1.5),
                Dynamic::from_float(3.0),
                Dynamic::from(true),
                text(),
            ],
            vec![
                Dynamic::from_float(1.5),
                Dynamic::from(3_i64),
                text(),
                text(),
            ],
            vec![
                Dynamic::from_float(1.5),
                Dynamic::from(3_i64),
                Dynamic::from(true),
                Dynamic::from(true),
            ],
        ] {
            assert!(matches!(
                prove(fields),
                Err(construction::Error::Member { .. })
            ));
        }
    }

    #[test]
    fn default_materialization_uses_the_current_nominal_schema_recursively() {
        let program = resolve(
            "#[derive(Default)] struct Inner { enabled: bool } #[derive(Default)] struct Outer { count: i64, inner: Inner }",
        );
        let model = super::new(GenerationId::issue(), &program);
        let outer = struct_definition(&program, "Outer").0;
        let value = model
            .materialize_default(&identity(outer), outer.schema())
            .unwrap();
        let outer_value = value.read_lock::<nominal::Struct>().unwrap();

        assert_eq!(outer_value.identity(), &identity(outer));
        assert_eq!(outer_value.schema(), outer.schema());
        assert_eq!(outer_value.fields()[0].as_int().unwrap(), 0);
        let inner_value = outer_value.fields()[1]
            .read_lock::<nominal::Struct>()
            .unwrap();
        assert!(!inner_value.fields()[0].as_bool().unwrap());
    }

    #[test]
    fn default_materialization_rejects_types_without_the_capability() {
        let program = resolve("struct State { value: i64 }");
        let model = super::new(GenerationId::issue(), &program);
        let state = struct_definition(&program, "State").0;

        assert!(matches!(
            model.materialize_default(&identity(state), state.schema()),
            Err(construction::Error::MissingDefault { .. })
        ));
    }

    fn resolve(source: &str) -> resolve::Program {
        let engine = Engine::new();
        resolve::resolve(engine.parse_unit(source).unwrap(), &host::Registry::new()).unwrap()
    }

    fn struct_definition<'a>(
        program: &'a resolve::Program,
        name: &str,
    ) -> (&'a type_def::Definition, &'a item::Struct) {
        let definition = definition(program, name);
        let shell = program
            .items()
            .iter()
            .find(|shell| shell.key.as_ref().is_some_and(|key| key.name() == name))
            .unwrap();
        let item::Kind::Struct(item) = &shell.kind else {
            panic!("expected struct");
        };
        (definition, item)
    }

    fn enum_definition<'a>(
        program: &'a resolve::Program,
        name: &str,
    ) -> (&'a type_def::Definition, &'a item::Enum) {
        let definition = definition(program, name);
        let shell = program
            .items()
            .iter()
            .find(|shell| shell.key.as_ref().is_some_and(|key| key.name() == name))
            .unwrap();
        let item::Kind::Enum(item) = &shell.kind else {
            panic!("expected enum");
        };
        (definition, item)
    }

    fn definition<'a>(program: &'a resolve::Program, name: &str) -> &'a type_def::Definition {
        program
            .types()
            .iter()
            .find(|definition| definition.name() == name)
            .unwrap()
    }

    fn identity(definition: &type_def::Definition) -> type_def::Identity {
        type_def::Identity::Script(definition.key().clone())
    }
}
