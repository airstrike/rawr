//! The headers of a crate's traits and trait impls (D604): what rawr reads
//! to fix a type parameter that only a trait's defaults and the crate's
//! impls decide, as the `Renderer` of `fn view(&self) -> impl
//! Widget<Message>` is. Each type is written in the facade's own types: a
//! crate type it declares, a parameterless alias of one that is the only
//! name of what it names, a type parameter, or a primitive. A header that
//! names any other type is left out.
//!
//! Each header is written alone, a trait's, an impl's or the opaque types'
//! of one function, and notes what it reads ([`record`]): the graph's
//! entries, the definitions it looks up by semantic identity, and which
//! types its facade declares. So a header kept from an earlier plan is the
//! one a plan whose graph and facade read the same would write (#2222).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use crate::api;
use rawr_import_vocabulary::api::model;
use rawr_import_vocabulary::classify::representability::{convert, signature};

/// A trait Rawr code names: its path, relative to the root, its identity,
/// its type parameters other than `Self`, each with its default, and the
/// inputs and output a callable fills it with through its one impl for
/// every callable (`classify::blanket_call`).
pub struct TraitHeader {
    pub path: Box<str>,
    pub identity: [u8; 32],
    pub parameters: Box<[signature::Parameter]>,
    pub defaults: Box<[Option<convert::Type>]>,
    pub call: Option<(Box<[convert::Type]>, convert::Type)>,
    /// The names of its associated types, as `Class` of iced's
    /// `container::Catalog`.
    pub associated: Box<[Box<str>]>,
    /// The std traits each associated type's declaration bounds it by, by
    /// their paths as rustc prints them: `core::default::Default` of the
    /// `type State: Default + 'static` iced's `canvas::Program` declares.
    /// An associated type no std trait bounds is left out.
    pub associated_bounds: AssociatedBounds,
    /// Each trait rustc elaborates as its supertrait, by its path, as
    /// `core::fmt::Debug` of iced_core's `Window`.
    pub supertraits: Box<[Box<str>]>,
    /// The mutability of each impl of the trait for `&T` (`false`) or
    /// `&mut T` (`true`) that gives every associated type as `T`'s, as
    /// iced's `impl<T: Program> Program for &T` gives `type State =
    /// T::State`: `<&X as Trait>::Name` is `<X as Trait>::Name`.
    pub reference_forwards: Box<[bool]>,
    /// The names of every associated function it declares, sorted, as
    /// `size` and `layout` of iced's `Widget`: the methods a call through
    /// the trait in scope may name (D1190). `None` when the graph lacks
    /// one of its associated items, so the list may be incomplete.
    pub methods: Option<Box<[Box<str>]>>,
    /// The types its own crate implements it for, by identity, when they
    /// were read whole (`facade::Implementors`, D1190).
    pub implementors: Option<super::facade::Implementors>,
}

/// The std traits each associated type of a trait is bounded by, by the
/// associated type's name ([`TraitHeader::associated_bounds`]).
pub type AssociatedBounds = Box<[(Box<str>, Box<[Box<str>]>)]>;

/// One impl of a trait, as `impl<W, M, T, R> Widget<M, T, R> for Column<W>
/// where W: Widget<M, T, R>`: its own type parameters, the trait's identity
/// and type arguments other than `Self`, the self type, the where-clause
/// bounds that name a trait, and those that fix an associated type.
#[derive(Debug, PartialEq)]
pub struct ImplHeader {
    pub parameters: Box<[signature::Parameter]>,
    pub trait_identity: [u8; 32],
    pub arguments: Box<[convert::Type]>,
    pub self_type: convert::Type,
    pub bounds: Box<[ImplBound]>,
    pub projections: Box<[ImplProjection]>,
    /// Each associated type the impl gives, by name, at its own
    /// parameters with its lifetimes erased: `Class` of iced's `impl
    /// Catalog for Theme` is `StyleFn<'a, Self>`, a boxed callable.
    pub associated: Box<[(Box<str>, convert::Type)]>,
    /// The names of the trait's provided methods the impl leaves to the
    /// trait, as iced's `impl Widget for Text` leaves `overlay`: rustc
    /// selects the trait's own body for each.
    pub defaulted: Box<[Box<str>]>,
}

/// A where-clause bound of an [`ImplHeader`] that fixes an associated type,
/// as `Renderer: image::Renderer<Handle = Handle>` of iced's `impl Widget
/// for Image<Handle>`: `<ty as Trait>::Name` is `value`. Each case is a
/// type `ty` may be, with the associated type rustc's impls give it there,
/// so the bound fixes `value` once `ty` is known, as rustc's projection
/// does.
#[derive(Debug, PartialEq)]
pub struct ImplProjection {
    pub ty: convert::Type,
    pub value: convert::Type,
    pub cases: Box<[(convert::Type, convert::Type)]>,
}

/// A where-clause bound of an [`ImplHeader`]: `ty: Trait<arguments>`.
#[derive(Debug, PartialEq)]
pub struct ImplBound {
    pub ty: convert::Type,
    pub trait_identity: [u8; 32],
    pub arguments: Box<[convert::Type]>,
}

/// What every facade's headers read of one graph, read once for all of
/// them: its definitions by identity, its trait impls by the crate type
/// each is for, and the functions that give an opaque type.
pub struct Index<'g> {
    models: Models<'g>,
    /// The graph's positive impls of a trait, in graph order.
    implementations: Box<[&'g model::Implementation]>,
    /// The impls whose self type any facade may write: one that is no
    /// crate type, or a std type Rawr holds as its own.
    open: Box<[usize]>,
    /// The other impls, by the identity of the crate type each is for:
    /// only a facade that declares that type, or an alias of it, writes
    /// one (`Headers::ty`).
    by_type: BTreeMap<[u8; 32], Vec<usize>>,
    /// The functions that give an opaque type, in graph order.
    opaque: Box<[&'g model::Definition]>,
}

impl<'g> Index<'g> {
    /// What `graph` gives every facade's headers.
    pub fn new(graph: &'g api::Graph) -> Self {
        let models = Models::new(graph);
        let (implementations, open, by_type, opaque) = api::reads::paused(|| {
            let empty = BTreeSet::new();
            let none = BTreeMap::new();
            // Whether a type is a std type Rawr holds as its own reads
            // nothing a facade declares.
            let headers = models.facade(&empty, &none);
            let implementations = graph
                .implementations()
                .filter(|implementation| {
                    implementation.polarity() == model::Polarity::Positive
                        && matches!(implementation.trait_ref(), model::Trait::Trait { .. })
                })
                .collect::<Box<[_]>>();
            let mut open = Vec::new();
            let mut by_type = BTreeMap::<[u8; 32], Vec<usize>>::new();
            for (index, implementation) in implementations.iter().enumerate() {
                match implementation.self_type() {
                    model::Type::Definition { id, arguments } => {
                        let definition = identity(id);
                        let held = headers
                            .model(&definition)
                            .is_some_and(|model| headers.std_type(model, arguments).is_some());
                        if held {
                            open.push(index);
                        } else {
                            by_type.entry(definition).or_default().push(index);
                        }
                    }
                    _ => open.push(index),
                }
            }
            let opaque = graph
                .definitions()
                .filter(|definition| gives_opaque(definition))
                .collect::<Box<[_]>>();
            (implementations, open.into_boxed_slice(), by_type, opaque)
        });
        Self {
            models,
            implementations,
            open,
            by_type,
            opaque,
        }
    }

    /// The headers of `traits`, each a path relative to the root and the
    /// trait's identity, and of every trait impl whose types the facade
    /// declaring `declared` can write. `opaque` gives the number of
    /// parameters the facade declares each opaque type with: an opaque
    /// type's impl by its bounds is kept only where it writes the type at
    /// as many.
    pub fn headers(
        &self,
        declared: &BTreeSet<[u8; 32]>,
        opaque: &BTreeMap<[u8; 32], usize>,
        traits: &[(Box<str>, [u8; 32])],
    ) -> (Vec<TraitHeader>, Vec<ImplHeader>) {
        let headers = self.models.facade(declared, opaque);
        let mut trait_headers = traits
            .iter()
            .filter_map(|(path, identity)| headers.trait_header(path, identity))
            .collect::<Vec<_>>();
        trait_headers.sort_by(|left, right| left.path.cmp(&right.path));
        trait_headers.dedup_by(|left, right| left.path == right.path);
        // An impl for a crate type is written where the facade declares
        // the type or an alias whose target is the type at some arguments.
        let aliased = headers
            .aliases
            .iter()
            .filter_map(|(target, _)| match target {
                model::Type::Definition { id, .. } => Some(identity(id)),
                _ => None,
            });
        let mut candidates = self.open.to_vec();
        for definition in declared.iter().copied().chain(aliased) {
            if let Some(impls) = self.by_type.get(&definition) {
                candidates.extend_from_slice(impls);
            }
        }
        candidates.sort_unstable();
        candidates.dedup();
        let mut impls = candidates
            .into_iter()
            .filter_map(|index| headers.impl_header(self.implementations[index]))
            .collect::<Vec<_>>();
        for definition in &self.opaque {
            impls.extend(headers.opaque_headers(definition));
        }
        (trait_headers, impls)
    }
}

/// Whether `definition` is a function whose output names an opaque type.
fn gives_opaque(definition: &model::Definition) -> bool {
    let model::Kind::Function { signature, .. } = definition.kind() else {
        return false;
    };
    let mut opaques = Vec::new();
    crate::classify::impl_traits(signature.output(), &mut opaques);
    !opaques.is_empty()
}

/// One read of a header's work beyond the graph's accessors: what the
/// graph's definitions give a semantic identity, and what the facade the
/// header is for declares (#2222).
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) enum Key {
    /// A read of the graph through its accessors.
    Graph(api::reads::Read),
    /// The definition whose semantic identity this is.
    Model(#[serde(with = "rawr_import_vocabulary::hex")] [u8; 32]),
    /// Whether the facade declares the type of this identity.
    Declared(#[serde(with = "rawr_import_vocabulary::hex")] [u8; 32]),
    /// How many parameters the facade declares this opaque type with.
    Opaque(#[serde(with = "rawr_import_vocabulary::hex")] [u8; 32]),
    /// The facade's parameterless type aliases, each with what it names.
    Aliases,
    /// The crate type aliases that are the only name of their type.
    InstanceAliases,
}

thread_local! {
    static NOTED: RefCell<Vec<Key>> = const { RefCell::new(Vec::new()) };
}

/// Note that the header being written on this thread read `key`.
fn note(key: impl FnOnce() -> Key) {
    if api::reads::recording() {
        NOTED.with_borrow_mut(|noted| noted.push(key()));
    }
}

/// Run `work`, one header's of `graph`, and give the keys it read, each
/// once, in order.
pub(crate) fn record<T>(graph: &api::Graph, work: impl FnOnce() -> T) -> (T, Vec<Key>) {
    let mut saved = Saved(Some(NOTED.take()));
    let (done, noted) = api::reads::record(work);
    let own = NOTED.replace(
        saved
            .0
            .take()
            .expect("the outer keys stay set aside while the work runs"),
    );
    let mut keys = noted
        .reads(graph)
        .into_iter()
        .map(Key::Graph)
        .chain(own)
        .collect::<Vec<_>>();
    keys.sort_unstable();
    keys.dedup();
    (done, keys)
}

/// The keys noted before a [`record`], put back when it ends, by return or
/// unwind.
struct Saved(Option<Vec<Key>>);

impl Drop for Saved {
    fn drop(&mut self) {
        if let Some(keys) = self.0.take() {
            NOTED.replace(keys);
        }
    }
}

/// What every facade's headers read of a graph by identity, read once for
/// a plan: each definition by its semantic identity, and each
/// parameterless type alias.
pub(crate) struct Models<'g> {
    graph: &'g api::Graph,
    /// Each definition's index, by its semantic identity.
    models: BTreeMap<[u8; 32], usize>,
    /// Each parameterless type alias's target, with the alias's identity.
    aliases: Vec<(&'g model::Type, [u8; 32])>,
    /// The types only a crate's alias names (`classify::instance_aliases`).
    instances: std::cell::OnceCell<Box<[usize]>>,
}

impl<'g> Models<'g> {
    /// What `graph` gives every facade's headers. Its reads are no
    /// header's own: each header notes the identities it looks up.
    pub(crate) fn new(graph: &'g api::Graph) -> Self {
        api::reads::paused(|| {
            let identities = graph.surface_definitions();
            let models = identities
                .iter()
                .enumerate()
                .map(|(index, identity)| (*identity.as_bytes(), index))
                .collect();
            let aliases = graph
                .definitions()
                .zip(identities)
                .filter_map(|(definition, identity)| match definition.kind() {
                    model::Kind::TypeAlias { ty, generics } if generics.parameters().len() == 0 => {
                        Some((ty, *identity.as_bytes()))
                    }
                    _ => None,
                })
                .collect();
            Self {
                graph,
                models,
                aliases,
                instances: std::cell::OnceCell::new(),
            }
        })
    }

    /// The headers of the facade that declares `declared`, whose opaque
    /// types `opaque` counts the parameters of.
    pub(crate) fn facade<'f>(
        &'f self,
        declared: &'f BTreeSet<[u8; 32]>,
        opaque: &'f BTreeMap<[u8; 32], usize>,
    ) -> Headers<'g, 'f> {
        Headers {
            models: self,
            declared,
            opaque,
            aliases: self
                .aliases
                .iter()
                .filter(|(_, alias)| declared.contains(alias))
                .copied()
                .collect(),
            aliases_digest: std::cell::OnceCell::new(),
        }
    }

    /// The definition whose semantic identity is `identity`, read by no
    /// header.
    pub(crate) fn id(
        &self,
        identity: &[u8; 32],
    ) -> Option<&'g rawr_import_vocabulary::api::identity::Definition> {
        let index = *self.models.get(identity)?;
        api::reads::paused(|| self.graph.definition_at(index)).map(model::Definition::id)
    }

    fn instances(&self) -> &[usize] {
        note(|| Key::InstanceAliases);
        self.instances
            .get_or_init(|| api::reads::paused(|| crate::classify::instance_aliases(self.graph)))
    }
}

/// The headers of one facade: the traits it names, and the impls whose
/// types it can write. `opaque` gives the number of parameters the facade
/// declares each opaque type with: an opaque type's impl by its bounds is
/// kept only where it writes the type at as many.
pub(crate) struct Headers<'g, 'f> {
    models: &'f Models<'g>,
    declared: &'f BTreeSet<[u8; 32]>,
    opaque: &'f BTreeMap<[u8; 32], usize>,
    /// The declared parameterless aliases' targets, each with the alias's
    /// identity: the alias is that type's name (D604.5).
    aliases: Vec<(&'g model::Type, [u8; 32])>,
    /// The digest of [`Key::Aliases`], once asked.
    aliases_digest: std::cell::OnceCell<api::reads::Digest>,
}

fn identity(id: &rawr_import_vocabulary::api::identity::Definition) -> [u8; 32] {
    *rawr_import_vocabulary::surface::identity::of(id).as_bytes()
}

/// A digest that stands for a yes, beside [`api::reads::ABSENT`] for a no.
const PRESENT: api::reads::Digest = [1; 32];

impl<'g> Headers<'g, '_> {
    /// What this facade and its graph give `key`.
    pub(crate) fn digest(&self, key: &Key) -> api::reads::Digest {
        let graph = self.models.graph;
        api::reads::paused(|| match key {
            Key::Graph(read) => graph.read_digest(read),
            Key::Model(identity) => self
                .models
                .models
                .get(identity)
                .map_or(api::reads::ABSENT, |index| graph.definition_digest(*index)),
            Key::Declared(identity) => {
                if self.declared.contains(identity) {
                    PRESENT
                } else {
                    api::reads::ABSENT
                }
            }
            Key::Opaque(identity) => match self.opaque.get(identity) {
                Some(count) => Sha256::digest((*count as u64).to_le_bytes()).into(),
                None => api::reads::ABSENT,
            },
            // Each alias's definition holds what it names.
            Key::Aliases => *self.aliases_digest.get_or_init(|| {
                let mut digest = Sha256::new();
                for (_, alias) in &self.aliases {
                    if let Some(index) = self.models.models.get(alias) {
                        digest.update(graph.definition_digest(*index));
                    }
                }
                digest.finalize().into()
            }),
            Key::InstanceAliases => {
                let mut digest = Sha256::new();
                for index in self.models.instances() {
                    digest.update(graph.definition_digest(*index));
                }
                digest.finalize().into()
            }
        })
    }

    /// The graph this facade's headers read.
    pub(crate) const fn graph(&self) -> &'g api::Graph {
        self.models.graph
    }

    /// The definition whose semantic identity is `identity`.
    fn model(&self, identity: &[u8; 32]) -> Option<&'g model::Definition> {
        note(|| Key::Model(*identity));
        let index = *self.models.models.get(identity)?;
        api::reads::paused(|| self.models.graph.definition_at(index))
    }

    /// The std trait `id`, which the graph holds though no facade
    /// declares it, as `core::default::Default`.
    fn std_trait(
        &self,
        id: &rawr_import_vocabulary::api::identity::Definition,
    ) -> Option<&'g model::Definition> {
        note(|| Key::Model(identity(id)));
        let index = self.models.graph.definition_index(id)?;
        api::reads::paused(|| self.models.graph.definition_at(index))
    }

    /// Whether the facade declares the type whose identity is `identity`.
    fn declares(&self, identity: &[u8; 32]) -> bool {
        note(|| Key::Declared(*identity));
        self.declared.contains(identity)
    }

    fn ty(&self, ty: &model::Type) -> Option<convert::Type> {
        note(|| Key::Aliases);
        if let Some((_, alias)) = self.aliases.iter().find(|(target, _)| *target == ty) {
            return Some(convert::Type::Nominal {
                definition: rawr_identity::Definition::authenticated(*alias),
                arguments: Box::default(),
            });
        }
        Some(match ty {
            model::Type::Tuple(members) if members.is_empty() => convert::Type::Unit,
            model::Type::Primitive(name) => {
                convert::Type::Builtin(convert::Builtin::primitive(name)?)
            }
            model::Type::Parameter { index, .. } => convert::Type::Parameter(*index),
            // A shared `&str`, as iced's `impl Widget<..> for &str` is for:
            // Rawr's string, whose trait members the impl gives
            // (`rawr_import_vocabulary::surface::text`). One for `&'static str` alone is for a
            // string that lives for the program.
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
            model::Type::Definition { id, arguments } => {
                let definition = identity(id);
                // A std type Rawr holds as its own, as iced's `impl<T>
                // Widget for Option<T>` names `Option<T>`: the type the
                // classifier converts it to, which every facade can write.
                if let Some(model) = self.model(&definition)
                    && let Some(converted) = self.std_type(model, arguments)
                {
                    return converted;
                }
                if !self.declares(&definition) {
                    return None;
                }
                // The facade declares a type's type and const parameters, as
                // palette's `ArrayTable<const N: usize>`, and no lifetimes.
                // A const argument is one no facade type can write, as the
                // classifier refuses it in a signature.
                convert::Type::Nominal {
                    definition: rawr_identity::Definition::authenticated(definition),
                    arguments: arguments
                        .iter()
                        .filter_map(|argument| match argument {
                            model::Argument::Type(ty) => Some(self.ty(ty)),
                            model::Argument::Const(_) => Some(None),
                            model::Argument::Lifetime(_) => None,
                        })
                        .collect::<Option<_>>()?,
                }
            }
            _ => return None,
        })
    }

    /// `Option<T>`, `Result<T, E>` or `Vec<T>` of std, which Rawr holds as
    /// its own `Option`, `Result` and array: `Some` of the converted type,
    /// itself `None` when an argument can't be written. `None` for any
    /// other definition.
    fn std_type(
        &self,
        definition: &model::Definition,
        arguments: &[model::Argument],
    ) -> Option<Option<convert::Type>> {
        use crate::classify::{option_element, result_elements, vec_element};
        use rawr_import_vocabulary::classify::std_binding;
        // alloc's `String` is Rawr's string, as iced's `markdown::view`
        // gives an `impl Widget<Uri, ..>` whose `Uri` is a `String` (#917).
        if matches!(std_binding::of(definition), Some(std_binding::Std::String)) {
            return Some(Some(convert::Type::Builtin(convert::Builtin::String)));
        }
        // core's `fmt::Arguments<'_>`, as tracing-core's `impl Value for
        // fmt::Arguments<'_>` is for: the program's `format_args!` (#1561).
        if matches!(
            std_binding::of(definition),
            Some(std_binding::Std::Arguments)
        ) {
            return Some(Some(convert::Type::Builtin(convert::Builtin::Arguments)));
        }
        if let Some(element) = option_element(definition, arguments) {
            return Some(
                self.ty(element)
                    .map(|element| convert::Type::Option(Box::new(element))),
            );
        }
        if let Some((ok, err)) = result_elements(definition, arguments) {
            return Some(
                self.ty(ok)
                    .zip(self.ty(err))
                    .map(|(ok, err)| convert::Type::Result(Box::new(ok), Box::new(err))),
            );
        }
        let element = vec_element(definition, arguments)?;
        Some(self.ty(element).map(|element| convert::Type::Sequence {
            element: Box::new(element),
            owned: true,
            length: None,
        }))
    }

    /// A trait's type arguments other than `Self`, by its parameters.
    fn trait_arguments(
        &self,
        trait_id: &rawr_import_vocabulary::api::identity::Definition,
        arguments: &[model::Argument],
    ) -> Option<Box<[convert::Type]>> {
        let model::Kind::Trait { generics, .. } = self.model(&identity(trait_id))?.kind() else {
            return None;
        };
        // The parameters other than `Self` line up with the arguments'
        // tail, whether or not `Self` leads either list.
        let parameters = generics
            .parameters()
            .filter(|parameter| parameter.name() != "Self")
            .collect::<Vec<_>>();
        let offset = arguments.len().checked_sub(parameters.len())?;
        let pairs = parameters
            .iter()
            .zip(&arguments[offset..])
            .filter(|(parameter, _)| matches!(parameter.kind(), model::ParameterKind::Type { .. }))
            .collect::<Vec<_>>();
        let mut written = Vec::with_capacity(pairs.len());
        for (position, (_, argument)) in pairs.iter().enumerate() {
            let model::Argument::Type(ty) = argument else {
                return None;
            };
            match self.ty(ty) {
                Some(ty) => written.push(ty),
                // A type the facade can't write ends the arguments when it
                // and each one after it is the trait's default at the
                // arguments before it, as a bound written `impl
                // Widget<Message>` leaves them: rawr fills them in from
                // the trait's header, as rustc does (#1804).
                None if pairs[position..]
                    .iter()
                    .all(|(parameter, argument)| defaulted(parameter, argument, &pairs)) =>
                {
                    break;
                }
                None => return None,
            }
        }
        Some(written.into_boxed_slice())
    }

    fn parameters(generics: &model::Generics) -> Box<[signature::Parameter]> {
        generics
            .parameters()
            .filter(|parameter| matches!(parameter.kind(), model::ParameterKind::Type { .. }))
            .map(|parameter| {
                signature::Parameter::new(
                    parameter.index(),
                    parameter.name().into(),
                    signature::Kind::Type,
                )
            })
            .collect()
    }

    pub fn trait_header(&self, path: &str, trait_identity: &[u8; 32]) -> Option<TraitHeader> {
        let definition = self.model(trait_identity)?;
        let model::Kind::Trait {
            generics,
            elaborated,
            ..
        } = definition.kind()
        else {
            return None;
        };
        let mut parameters = Vec::new();
        let mut defaults = Vec::new();
        let mut own = Vec::new();
        for parameter in generics.parameters() {
            let model::ParameterKind::Type { default, .. } = parameter.kind() else {
                continue;
            };
            if parameter.name() == "Self" {
                continue;
            }
            parameters.push(signature::Parameter::new(
                parameter.index(),
                parameter.name().into(),
                signature::Kind::Type,
            ));
            defaults.push(match default {
                model::Default::Present(ty) => self.ty(ty),
                model::Default::Absent => None,
            });
            own.push(model::Argument::Type(model::Type::Parameter {
                owner: definition.id().clone(),
                index: parameter.index(),
            }));
        }
        // The call at the trait's own parameters. An input may be a borrow,
        // as `Fn(Input, &Theme)`'s is.
        let call = crate::classify::blanket_call(self.models.graph, definition.id(), &own)
            .and_then(|(inputs, output)| {
                let input = |ty: &model::Type| match ty {
                    model::Type::Reference { mutability, ty, .. } => {
                        Some(convert::Type::Borrowed {
                            mutable: *mutability == model::Mutability::Mutable,
                            ty: Box::new(self.ty(ty)?),
                        })
                    }
                    ty => self.ty(ty),
                };
                let inputs = inputs.iter().map(input).collect::<Option<Box<[_]>>>()?;
                Some((inputs, self.ty(&output)?))
            });
        Some(TraitHeader {
            path: path.into(),
            identity: *trait_identity,
            parameters: parameters.into_boxed_slice(),
            defaults: defaults.into_boxed_slice(),
            call,
            associated: self.associated_names(definition.kind()),
            associated_bounds: self.associated_bounds(definition.kind()),
            supertraits: elaborated.clone(),
            reference_forwards: self.reference_forwards(definition.id()),
            methods: self.methods(definition.kind()),
            implementors: definition.implementors().map(|implementors| {
                super::facade::Implementors::new(
                    implementors.types().map(identity).collect(),
                    implementors.blanket(),
                )
            }),
        })
    }

    /// The sorted names of the associated functions a trait of `kind`
    /// declares ([`TraitHeader::methods`]): `None` when one of its
    /// associated items is not in the graph, or is a rejected declaration
    /// whose class doesn't say whether it is a function.
    fn methods(&self, kind: &model::Kind) -> Option<Box<[Box<str>]>> {
        let model::Kind::Trait { associated, .. } = kind else {
            return None;
        };
        let mut names = Vec::new();
        for associated in associated.iter() {
            let definition = self.model(&identity(associated))?;
            let function = match definition.kind() {
                model::Kind::Function { .. } => true,
                model::Kind::Rejected { class, .. } => match class {
                    model::RejectedClass::Function
                    | model::RejectedClass::Method(_)
                    | model::RejectedClass::AssociatedFunction => true,
                    model::RejectedClass::Unavailable => return None,
                    model::RejectedClass::Declaration
                    | model::RejectedClass::Constant
                    | model::RejectedClass::AssociatedConstant => false,
                },
                _ => false,
            };
            if function {
                names.push(Box::<str>::from(definition.display_path().last()?));
            }
        }
        names.sort_unstable();
        names.dedup();
        Some(names.into_boxed_slice())
    }

    /// The mutability of each impl of the trait `trait_id` for a reference
    /// to one of its parameters whose associated types are each the
    /// parameter's own of the same trait at the same arguments
    /// ([`TraitHeader::reference_forwards`]).
    fn reference_forwards(
        &self,
        trait_id: &rawr_import_vocabulary::api::identity::Definition,
    ) -> Box<[bool]> {
        let types = |arguments: &[model::Argument]| {
            arguments
                .iter()
                .filter(|argument| !matches!(argument, model::Argument::Lifetime(_)))
                .cloned()
                .collect::<Vec<_>>()
        };
        let mut forwards = Vec::new();
        for implementation in self.models.graph.implementations_of(trait_id) {
            let (
                model::Polarity::Positive,
                model::Type::Reference { mutability, ty, .. },
                model::Trait::Trait { arguments, .. },
            ) = (
                implementation.polarity(),
                implementation.self_type(),
                implementation.trait_ref(),
            )
            else {
                continue;
            };
            let model::Type::Parameter { index, .. } = &**ty else {
                continue;
            };
            let written = types(arguments);
            let forwarded = |associated: &rawr_import_vocabulary::api::identity::Definition| {
                let Some(definition) = self.model(&identity(associated)) else {
                    return false;
                };
                let model::Kind::AssociatedType { default, .. } = definition.kind() else {
                    return true;
                };
                let model::Default::Present(model::Type::Projection {
                    trait_id: projected,
                    associated: named,
                    arguments,
                }) = default
                else {
                    return false;
                };
                let projected_arguments = types(arguments);
                let Some((model::Argument::Type(model::Type::Parameter { index: base, .. }), rest)) =
                    projected_arguments.split_first()
                else {
                    return false;
                };
                projected == trait_id
                    && base == index
                    && written.ends_with(rest)
                    && self
                        .model(&identity(named))
                        .and_then(|named| named.display_path().last())
                        == definition.display_path().last()
            };
            let mutable = *mutability == model::Mutability::Mutable;
            if implementation.associated().all(forwarded) && !forwards.contains(&mutable) {
                forwards.push(mutable);
            }
        }
        forwards.into_boxed_slice()
    }

    /// The names of the associated types a trait of `kind` declares.
    fn associated_names(&self, kind: &model::Kind) -> Box<[Box<str>]> {
        let model::Kind::Trait { associated, .. } = kind else {
            return Box::default();
        };
        associated
            .iter()
            .filter_map(|associated| {
                let definition = self.model(&identity(associated))?;
                matches!(definition.kind(), model::Kind::AssociatedType { .. })
                    .then(|| definition.display_path().last().map(Into::into))
                    .flatten()
            })
            .collect()
    }

    /// The std traits each associated type a trait of `kind` declares is
    /// bounded by, by name ([`TraitHeader::associated_bounds`]).
    fn associated_bounds(&self, kind: &model::Kind) -> AssociatedBounds {
        let model::Kind::Trait { associated, .. } = kind else {
            return Box::default();
        };
        associated
            .iter()
            .filter_map(|associated| {
                let definition = self.model(&identity(associated))?;
                let model::Kind::AssociatedType { bounds, .. } = definition.kind() else {
                    return None;
                };
                let traits = bounds
                    .iter()
                    .filter_map(|predicate| {
                        let model::Predicate::Bound {
                            bound: model::Bound::Trait { trait_id, .. },
                            ..
                        } = predicate
                        else {
                            return None;
                        };
                        // A std trait, which the driver reads in full
                        // (`Iterator`) or keeps as a leaf (`Default`), by
                        // its path as rustc prints it.
                        trait_id.unit().authority().sysroot()?;
                        let path = self
                            .std_trait(trait_id)?
                            .display_path()
                            .collect::<Vec<_>>()
                            .join("::");
                        (!path.is_empty()).then(|| path.into())
                    })
                    .collect::<Box<[Box<str>]>>();
                let name = definition.display_path().last()?;
                (!traits.is_empty()).then(|| (Box::<str>::from(&*name), traits))
            })
            .collect()
    }

    /// The associated types `implementation` gives, each by name at the
    /// impl's parameters, as the facade can write them.
    fn associated_values(
        &self,
        implementation: &model::Implementation,
    ) -> Box<[(Box<str>, convert::Type)]> {
        implementation
            .associated()
            .filter_map(|associated| {
                let definition = self.model(&identity(associated))?;
                let model::Kind::AssociatedType {
                    default: model::Default::Present(value),
                    ..
                } = definition.kind()
                else {
                    return None;
                };
                let name = definition.display_path().last()?;
                Some((name.into(), self.value_ty(value)?))
            })
            .collect()
    }

    /// `<P as Trait>::Name` of the impl's parameter `P`, as iced's
    /// fallback renderer gives `type Editor = A::Editor`: the projection,
    /// which an instance types by the impls of `P`'s type (D1197.3). `None`
    /// for any other type, or a trait that takes more than its `Self`.
    fn parameter_projection(&self, ty: &model::Type) -> Option<convert::Type> {
        let model::Type::Projection {
            trait_id,
            associated,
            arguments,
        } = ty
        else {
            return None;
        };
        let [model::Argument::Type(base @ model::Type::Parameter { .. })] = arguments.as_ref()
        else {
            return None;
        };
        let principal = identity(trait_id);
        if !matches!(self.model(&principal)?.kind(), model::Kind::Trait { .. }) {
            return None;
        }
        let name = self.model(&identity(associated))?.display_path().last()?;
        Some(convert::Type::Projection {
            base: Box::new(self.ty(base)?),
            principal: rawr_identity::Definition::authenticated(principal),
            name: name.into(),
        })
    }

    /// `ty` as [`Self::ty`] writes it, or a boxed closure `Box<dyn Fn(A..)
    /// -> B>`, as iced's `StyleFn<'a, Theme>` is, as the callable the
    /// bridge boxes a program's closure as (T417), each input `&T` a
    /// borrow.
    fn value_ty(&self, ty: &model::Type) -> Option<convert::Type> {
        if let Some(converted) = self.ty(ty) {
            return Some(converted);
        }
        if let Some(projected) = self.parameter_projection(ty) {
            return Some(projected);
        }
        let model::Type::Definition { id, arguments } = ty else {
            return None;
        };
        let boxed = self.model(&identity(id)).is_some_and(|definition| {
            matches!(
                rawr_import_vocabulary::classify::std_binding::of(definition),
                Some(rawr_import_vocabulary::classify::std_binding::Std::Box)
            )
        });
        // `Box<T, A>`: its allocator is the global one.
        let Some(model::Type::TraitObject { bounds, .. }) =
            rawr_import_vocabulary::classify::std_binding::type_argument(arguments, 0)
        else {
            return None;
        };
        if !boxed {
            return None;
        }
        let mut inputs = None;
        let mut output = None;
        for bound in bounds.iter() {
            match bound {
                model::ObjectBound::Trait(model::Bound::Trait {
                    trait_id,
                    arguments,
                    ..
                }) if self
                    .model(&identity(trait_id))
                    .and_then(|definition| definition.display_path().last())
                    .is_some_and(|name| matches!(name, "Fn" | "FnMut" | "FnOnce")) =>
                {
                    let Some(model::Argument::Type(model::Type::Tuple(members))) = arguments.last()
                    else {
                        return None;
                    };
                    inputs = Some(members);
                }
                model::ObjectBound::ProjectionEquality { ty, .. } => output = Some(ty),
                model::ObjectBound::Trait(_) => {}
            }
        }
        self.callable(inputs?, output)
    }

    /// The callable of `inputs` and `output` (unit when `None`), each input
    /// `&T` a borrow: `Definition::callable` at the inputs, then the output.
    fn callable(
        &self,
        inputs: &[model::Type],
        output: Option<&model::Type>,
    ) -> Option<convert::Type> {
        let input = |ty: &model::Type| match ty {
            model::Type::Reference { mutability, ty, .. } => Some(convert::Type::Borrowed {
                mutable: *mutability == model::Mutability::Mutable,
                ty: Box::new(self.ty(ty)?),
            }),
            ty => self.ty(ty),
        };
        let arguments = inputs
            .iter()
            .map(input)
            .chain([output.map_or(Some(convert::Type::Unit), |output| self.ty(output))])
            .collect::<Option<Box<[_]>>>()?;
        Some(convert::Type::Nominal {
            definition: rawr_import_vocabulary::surface::identity::callable(),
            arguments,
        })
    }

    /// Whether `trait_id` is one of `Fn`, `FnMut` and `FnOnce`.
    fn calls(&self, trait_id: &rawr_import_vocabulary::api::identity::Definition) -> bool {
        self.model(&identity(trait_id))
            .and_then(|definition| definition.display_path().last())
            .is_some_and(|name| matches!(name, "Fn" | "FnMut" | "FnOnce"))
    }

    /// An impl's bound `ty: Fn(A..) -> R` (or `FnMut`, `FnOnce`) as the
    /// bound of `ty` by [`Definition::callable`] at the callable of its
    /// inputs and output, `R` the bound `<ty as FnOnce<(A..)>>::Output ==
    /// R` among `predicates` gives: a callable's signature is what rustc
    /// infers the impl's parameters from, as `State` and `Message` of
    /// `impl<T: Fn(&mut State, Message) -> C> UpdateFn<State, Message> for
    /// T` given a function.
    ///
    /// [`Definition::callable`]: rawr_identity::Definition::callable
    fn call_bound(
        &self,
        predicate: &model::Predicate,
        predicates: &[&model::Predicate],
    ) -> Option<ImplBound> {
        let model::Predicate::Bound {
            ty,
            bound:
                model::Bound::Trait {
                    trait_id,
                    arguments,
                    polarity: model::Polarity::Positive,
                    ..
                },
        } = predicate
        else {
            return None;
        };
        if !self.calls(trait_id) {
            return None;
        }
        let Some(model::Argument::Type(model::Type::Tuple(inputs))) = arguments.last() else {
            return None;
        };
        let output = predicates.iter().find_map(|predicate| match predicate {
            model::Predicate::ProjectionEquality {
                projection:
                    model::Type::Projection {
                        trait_id,
                        arguments,
                        ..
                    },
                ty: value,
            } if self.calls(trait_id)
                && arguments
                    .iter()
                    .find(|argument| !matches!(argument, model::Argument::Lifetime(_)))
                    == Some(&model::Argument::Type(ty.clone())) =>
            {
                Some(value)
            }
            _ => None,
        });
        Some(ImplBound {
            ty: self.ty(ty)?,
            trait_identity: *rawr_import_vocabulary::surface::identity::callable().as_bytes(),
            arguments: Box::new([self.callable(inputs, output)?]),
        })
    }

    /// The impls an opaque type a function gives has by its bounds, as
    /// `fn opaque<Message, Theme, Renderer>(..) -> impl Widget<Message,
    /// Theme, Renderer>` gives a type that is `Widget<Message, Theme,
    /// Renderer>` at the arguments it captures. Rustc reads an opaque
    /// type's traits from its bounds alone, so the resolver selects these
    /// as any other impl. The self type is the opaque type at every type it
    /// captures. One the facade declares with other parameters (a capture
    /// left out, an associated type's value) has no such header.
    pub fn opaque_headers(&self, definition: &model::Definition) -> Vec<ImplHeader> {
        let model::Kind::Function {
            signature,
            generics,
        } = definition.kind()
        else {
            return Vec::new();
        };
        let mut opaques = Vec::new();
        crate::classify::impl_traits(signature.output(), &mut opaques);
        let mut headers = Vec::new();
        for opaque in opaques {
            let model::Type::ImplTrait {
                id,
                bounds,
                captures,
            } = opaque
            else {
                continue;
            };
            let opaque = identity(id);
            // A trait's method captures the trait's `Self`, its parameter 0,
            // as iced's `Widget::explain` gives `impl Widget` of the widget
            // it is called on.
            let Some(arguments) = captures
                .iter()
                .filter_map(|capture| match capture {
                    model::Argument::Type(model::Type::SelfType(owner))
                        if self.model(&identity(owner)).is_some_and(|model| {
                            matches!(model.kind(), model::Kind::Trait { .. })
                        }) =>
                    {
                        Some(Some(convert::Type::Parameter(0)))
                    }
                    model::Argument::Type(ty) => Some(self.ty(ty)),
                    _ => None,
                })
                .collect::<Option<Box<[_]>>>()
            else {
                continue;
            };
            note(|| Key::Opaque(opaque));
            if self.opaque.get(&opaque) != Some(&arguments.len()) {
                continue;
            }
            // The header's parameters are those the captures name, which
            // may be an enclosing impl's as well as the function's own.
            let mut named = BTreeSet::new();
            for argument in arguments.iter() {
                parameter_indices(argument, &mut named);
            }
            // An `impl Trait` input's parameter has no name a path can
            // spell, and one of an enclosing impl isn't among `generics`:
            // each is named as a signature names an argument's `impl
            // Trait`, which no crate's own parameter is.
            let parameters = named
                .iter()
                .map(|index| {
                    let name = generics
                        .parameters()
                        .find(|parameter| parameter.index() == *index)
                        .map(|parameter| parameter.name())
                        .filter(|name| {
                            !name.is_empty()
                                && name.chars().all(|c| c.is_alphanumeric() || c == '_')
                                && !name.starts_with(|c: char| c.is_ascii_digit())
                        })
                        .map_or_else(|| signature::argument_impl_name(*index), Into::into);
                    signature::Parameter::new(*index, name, signature::Kind::Type)
                })
                .collect::<Box<[_]>>();
            let self_type = convert::Type::Nominal {
                definition: rawr_identity::Definition::authenticated(opaque),
                arguments,
            };
            for (trait_id, arguments) in self.elaborate(bounds) {
                let Some(arguments) = self.trait_arguments(&trait_id, &arguments) else {
                    continue;
                };
                let mut bound = BTreeSet::new();
                for argument in arguments.iter() {
                    parameter_indices(argument, &mut bound);
                }
                if !bound.is_subset(&named) {
                    continue;
                }
                headers.push(ImplHeader {
                    parameters: parameters.clone(),
                    trait_identity: identity(&trait_id),
                    arguments,
                    self_type: self_type.clone(),
                    bounds: Box::default(),
                    projections: Box::default(),
                    associated: Box::default(),
                    defaulted: Box::default(),
                });
            }
        }
        headers
    }

    /// Each trait an opaque type's `bounds` name, at its arguments, then
    /// each of their supertraits at the arguments the bound gives the
    /// trait's parameters, as rustc elaborates an opaque type's bounds:
    /// `impl Framed<Message, Theme, Renderer>` is a `Widget<Message,
    /// Theme, Renderer>` too when `Widget` is a supertrait of `Framed`.
    fn elaborate(
        &self,
        bounds: &[model::Predicate],
    ) -> Vec<(
        rawr_import_vocabulary::api::identity::Definition,
        Box<[model::Argument]>,
    )> {
        /// Supertraits are read this deep.
        const DEPTH: usize = 8;
        let is_self = |ty: &model::Type| {
            matches!(
                ty,
                model::Type::SelfType(_) | model::Type::Parameter { index: 0, .. }
            )
        };
        let mut pending = Vec::new();
        let read = |predicates: &[model::Predicate],
                    bindings: &BTreeMap<u32, model::Type>,
                    depth: usize,
                    pending: &mut Vec<_>| {
            for predicate in predicates {
                let model::Predicate::Bound {
                    ty,
                    bound:
                        model::Bound::Trait {
                            trait_id,
                            arguments,
                            polarity: model::Polarity::Positive,
                            binders,
                        },
                } = predicate
                else {
                    continue;
                };
                if !binders.is_empty() || (depth != 0 && !is_self(ty)) {
                    continue;
                }
                let arguments = arguments
                    .iter()
                    .map(|argument| match argument {
                        model::Argument::Type(ty) => model::Argument::Type(
                            crate::classify::substitute_bindings(ty, bindings),
                        ),
                        other => other.clone(),
                    })
                    .collect::<Box<[_]>>();
                pending.push((trait_id.clone(), arguments, depth));
            }
        };
        read(bounds, &BTreeMap::new(), 0, &mut pending);
        let mut seen = Vec::<(
            rawr_import_vocabulary::api::identity::Definition,
            Box<[model::Argument]>,
        )>::new();
        while let Some((trait_id, arguments, depth)) = pending.pop() {
            if depth >= DEPTH
                || seen
                    .iter()
                    .any(|(known, given)| *known == trait_id && *given == arguments)
            {
                continue;
            }
            if let Some(model::Kind::Trait {
                supertraits,
                generics,
                ..
            }) = self
                .model(&identity(&trait_id))
                .map(|definition| definition.kind())
            {
                // The trait's parameters after `Self` take the bound's
                // arguments after `Self`, in order.
                let parameters = generics
                    .parameters()
                    .filter(|parameter| parameter.index() != 0)
                    .collect::<Vec<_>>();
                let offset = arguments.len().saturating_sub(parameters.len());
                let bindings = parameters
                    .iter()
                    .zip(&arguments[offset..])
                    .filter_map(|(parameter, argument)| match argument {
                        model::Argument::Type(ty) => Some((parameter.index(), ty.clone())),
                        _ => None,
                    })
                    .collect();
                read(supertraits, &bindings, depth + 1, &mut pending);
            }
            seen.push((trait_id, arguments));
        }
        seen
    }

    pub fn impl_header(&self, implementation: &model::Implementation) -> Option<ImplHeader> {
        if implementation.polarity() != model::Polarity::Positive {
            return None;
        }
        let model::Trait::Trait { id, arguments } = implementation.trait_ref() else {
            return None;
        };
        let generics = implementation.generics();
        let self_type = self.ty(implementation.self_type())?;
        let arguments = self.trait_arguments(id, arguments)?;
        let bounds = generics
            .predicates()
            .filter_map(|predicate| {
                let model::Predicate::Bound {
                    ty,
                    bound:
                        model::Bound::Trait {
                            trait_id,
                            arguments,
                            polarity: model::Polarity::Positive,
                            ..
                        },
                } = predicate
                else {
                    return None;
                };
                Some(ImplBound {
                    ty: self.ty(ty)?,
                    trait_identity: identity(trait_id),
                    arguments: self.trait_arguments(trait_id, arguments)?,
                })
            })
            .collect::<Vec<_>>();
        let predicates = generics.predicates().collect::<Vec<_>>();
        let bounds = bounds
            .into_iter()
            .chain(
                predicates
                    .iter()
                    .filter_map(|predicate| self.call_bound(predicate, &predicates)),
            )
            .collect();
        let projections = generics
            .predicates()
            .filter_map(|predicate| match predicate {
                model::Predicate::ProjectionEquality { projection, ty } => {
                    self.impl_projection(projection, ty)
                }
                _ => None,
            })
            .collect();
        Some(ImplHeader {
            parameters: Self::parameters(generics),
            trait_identity: identity(id),
            arguments,
            self_type,
            bounds,
            projections,
            associated: self.associated_values(implementation),
            defaulted: self.defaulted(implementation, id),
        })
    }

    /// The names of the methods of `implementation`, an impl of the trait
    /// `trait_id`, that the trait declares rather than the impl: its
    /// provided methods the impl doesn't override. The impl's own items
    /// are what it writes, so each provided method of the trait whose name
    /// none of them has is left to the trait, as rustc selects the trait's
    /// body for it. A generic impl's method runs from source per instance
    /// (D1144.5). A concrete impl's stays the native method it is wherever
    /// the build holds it (D1141.2.4, D1159.1), and runs the trait's body
    /// from source where a from-source body first reaches it and the build
    /// holds none, as iced's `<Theme as combo_box::Catalog>::default_input()`
    /// (D1197.2).
    fn defaulted(
        &self,
        implementation: &model::Implementation,
        trait_id: &rawr_import_vocabulary::api::identity::Definition,
    ) -> Box<[Box<str>]> {
        let name = |definition: &model::Definition| -> Option<Box<str>> {
            definition.display_path().last().map(Into::into)
        };
        let mut written = Vec::new();
        let mut defaulted = Vec::new();
        for associated in implementation.associated() {
            let Some(definition) = self.model(&identity(associated)) else {
                continue;
            };
            let Some(member) = name(definition) else {
                continue;
            };
            let left = matches!(definition.owner(), model::Owner::Definition(owner) if owner == trait_id)
                && matches!(definition.kind(), model::Kind::Function { .. });
            if left {
                defaulted.push(member);
            } else {
                written.push(member);
            }
        }
        if let Some(model::Kind::Trait { provided, .. }) =
            self.model(&identity(trait_id)).map(model::Definition::kind)
        {
            for member in provided
                .iter()
                .filter_map(|provided| self.model(&identity(provided)))
                .filter_map(name)
            {
                if !written.contains(&member) && !defaulted.contains(&member) {
                    defaulted.push(member);
                }
            }
        }
        defaulted.into_boxed_slice()
    }

    /// The where-clause bound `<this as Trait>::Name == value`, with a case
    /// for each type the facade names that `this` may be: each of the
    /// trait's impls for a type it declares, and each type only a crate's
    /// alias names, at the associated type rustc's impls give it there.
    /// `None` for a trait that takes arguments besides `Self`, or a bound
    /// whose types the facade can't write.
    fn impl_projection(
        &self,
        projection: &model::Type,
        value: &model::Type,
    ) -> Option<ImplProjection> {
        let model::Type::Projection {
            trait_id,
            associated,
            arguments,
        } = projection
        else {
            return None;
        };
        let [model::Argument::Type(this)] = arguments
            .iter()
            .filter(|argument| !matches!(argument, model::Argument::Lifetime(_)))
            .collect::<Vec<_>>()[..]
        else {
            return None;
        };
        let name = self.model(&identity(associated))?.display_path().last()?;
        let candidates = crate::classify::projection_candidates(
            self.models.graph,
            trait_id,
            self.models.instances(),
        );
        let mut cases = Vec::new();
        for candidate in &candidates {
            let Some(at) =
                crate::classify::associated_at(self.models.graph, trait_id, name, candidate, 0)
            else {
                continue;
            };
            let (Some(case), Some(at)) = (self.ty(candidate), self.ty(&at)) else {
                continue;
            };
            if !cases.iter().any(|(known, _)| *known == case) {
                cases.push((case, at));
            }
        }
        Some(ImplProjection {
            ty: self.ty(this)?,
            value: self.ty(value)?,
            cases: cases.into_boxed_slice(),
        })
    }
}

/// Whether `argument` is `parameter`'s default, the trait's parameters in
/// it at the arguments `pairs` gives them, as `Renderer` is in a bound
/// written `impl Widget<Message>`.
fn defaulted(
    parameter: &model::Parameter,
    argument: &model::Argument,
    pairs: &[(&&model::Parameter, &model::Argument)],
) -> bool {
    let (
        model::ParameterKind::Type {
            default: model::Default::Present(default),
            ..
        },
        model::Argument::Type(argument),
    ) = (parameter.kind(), argument)
    else {
        return false;
    };
    let bindings = pairs
        .iter()
        .filter_map(|(parameter, argument)| match argument {
            model::Argument::Type(ty) => Some((parameter.index(), ty.clone())),
            _ => None,
        })
        .collect();
    crate::classify::substitute_bindings(default, &bindings) == *argument
}

/// The indices of the type parameters `ty` names.
fn parameter_indices(ty: &convert::Type, found: &mut BTreeSet<u32>) {
    match ty {
        convert::Type::Parameter(index) => {
            found.insert(*index);
        }
        convert::Type::Nominal { arguments, .. }
        | convert::Type::Tuple(arguments)
        | convert::Type::Script { arguments, .. } => {
            for argument in arguments.iter() {
                parameter_indices(argument, found);
            }
        }
        convert::Type::Option(inner)
        | convert::Type::Sequence { element: inner, .. }
        | convert::Type::Borrowed { ty: inner, .. }
        | convert::Type::Range(inner)
        | convert::Type::ProfileMessage { payload: inner, .. }
        | convert::Type::Projection { base: inner, .. } => parameter_indices(inner, found),
        convert::Type::ConstArray { element, parameter } => {
            found.insert(*parameter);
            parameter_indices(element, found);
        }
        convert::Type::Result(ok, err)
        | convert::Type::FunctionItem {
            input: ok,
            output: err,
        } => {
            parameter_indices(ok, found);
            parameter_indices(err, found);
        }
        convert::Type::Object(object) => {
            for ty in object.types() {
                parameter_indices(ty, found);
            }
        }
        convert::Type::Unit
        | convert::Type::Never
        | convert::Type::Builtin(_)
        | convert::Type::Constant(_)
        | convert::Type::Inferred => {}
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{Index, Models};

    /// A trait's header lists the names of the associated functions it
    /// declares, and none of its associated types (D1190).
    #[test]
    fn a_trait_header_lists_the_traits_methods() {
        let (graph, shape) = crate::test_fixture::trait_methods();
        let models = Models::new(&graph);
        let identity = super::identity(&shape);
        let header = models
            .facade(&BTreeSet::new(), &BTreeMap::new())
            .trait_header("Shape", &identity)
            .expect("the fixture's trait has a header");
        assert_eq!(header.methods.as_deref(), Some(&[Box::from("area")][..]));
    }

    /// A trait's header lists by identity the types its own crate
    /// implements it for, as its definition was read (D1190).
    #[test]
    fn a_trait_header_lists_the_types_its_crate_implements_it_for() {
        let (graph, shape, types) = crate::test_fixture::trait_implementors();
        let models = Models::new(&graph);
        let header = models
            .facade(&BTreeSet::new(), &BTreeMap::new())
            .trait_header("Shape", &super::identity(&shape))
            .expect("the fixture's trait has a header");
        let implementors = header
            .implementors
            .expect("the trait's implementors were read whole");
        let mut expected = types.each_ref().map(super::identity);
        expected.sort_unstable();
        assert_eq!(implementors.types(), expected);
        assert!(!implementors.blanket());
    }

    /// An [`Index`] gives a facade the headers a scan of every impl and
    /// every function of the graph gives it, whatever the facade declares.
    #[test]
    fn an_index_writes_the_headers_a_scan_of_the_whole_graph_does() {
        let graph = crate::test_fixture::iced_profile();
        let identities = graph
            .surface_definitions()
            .iter()
            .map(|identity| *identity.as_bytes())
            .collect::<Vec<_>>();
        let every = identities.iter().copied().collect::<BTreeSet<_>>();
        let half = identities
            .iter()
            .copied()
            .step_by(2)
            .collect::<BTreeSet<_>>();
        let opaque = crate::api::opaque::identities(&graph)
            .into_iter()
            .map(|identity| (identity, 0))
            .collect::<BTreeMap<_, _>>();
        let index = Index::new(&graph);
        let models = Models::new(&graph);
        let mut written = 0;
        for declared in [BTreeSet::new(), half, every] {
            for opaque in [BTreeMap::new(), opaque.clone()] {
                let (_, indexed) = index.headers(&declared, &opaque, &[]);
                let headers = models.facade(&declared, &opaque);
                let mut scanned = graph
                    .implementations()
                    .filter_map(|implementation| headers.impl_header(implementation))
                    .collect::<Vec<_>>();
                for definition in graph.definitions() {
                    scanned.extend(headers.opaque_headers(definition));
                }
                assert_eq!(indexed, scanned);
                written += scanned.len();
            }
        }
        assert!(
            written > 0,
            "the iced profile's facades write some impl headers"
        );
    }
}
