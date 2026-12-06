//! Compile-time capabilities promised by resolved nominal types.

use crate::resolve::{item, std_path, Error, Expansion, LocatedError};
use crate::resolved;
use crate::{program, std_table, type_def, ImmutableString, Span};
use std::collections::BTreeMap;

/// A capability that can be derived by a Rawr nominal type.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Kind {
    /// A value can be produced without arguments.
    Default,
    /// A value has a deterministic debug representation.
    Debug,
    /// A value can be cloned under Rawr value semantics.
    Clone,
    /// A value can be copied under Rawr value semantics.
    Copy,
    /// A value supports partial equality.
    PartialEq,
    /// A value supports total equality.
    Eq,
    /// A value supports partial ordering (`#[derive(PartialOrd)]`).
    PartialOrd,
    /// A value supports total ordering (`#[derive(Ord)]`).
    Ord,
    /// A value can key a hashed collection (`#[derive(Hash)]`).
    Hash,
    /// A value may cross the framework's thread boundary.
    Send,
    /// A value contains no non-static borrowed data.
    Static,
    /// An imported type the crate implements `Iterator` for: a `for` loop
    /// walks it by its `next` (D558 slice 2). Never derived.
    Iterator,
    /// An imported type the crate implements `std::error::Error` for: a
    /// value of it boxes as a `Box<dyn Error>` (#1451). Never derived.
    Error,
}

impl Kind {
    const ALL: [Self; 13] = [
        Self::Default,
        Self::Debug,
        Self::Clone,
        Self::Copy,
        Self::PartialEq,
        Self::Eq,
        Self::PartialOrd,
        Self::Ord,
        Self::Hash,
        Self::Send,
        Self::Static,
        Self::Iterator,
        Self::Error,
    ];

    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "Default" => Some(Self::Default),
            "Debug" => Some(Self::Debug),
            "Clone" => Some(Self::Clone),
            "Copy" => Some(Self::Copy),
            "PartialEq" => Some(Self::PartialEq),
            "Eq" => Some(Self::Eq),
            "Hash" => Some(Self::Hash),
            _ => None,
        }
    }

    /// A derivable std trait: the capabilities `from_name` reads in bounds,
    /// and `PartialOrd` and `Ord`, whose bounds are traits.
    pub(crate) fn from_derive(name: &str) -> Option<Self> {
        match name {
            "PartialOrd" => Some(Self::PartialOrd),
            "Ord" => Some(Self::Ord),
            name => Self::from_name(name),
        }
    }

    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Debug => "Debug",
            Self::Clone => "Clone",
            Self::Copy => "Copy",
            Self::PartialEq => "PartialEq",
            Self::Eq => "Eq",
            Self::PartialOrd => "PartialOrd",
            Self::Ord => "Ord",
            Self::Hash => "Hash",
            Self::Send => "Send",
            Self::Static => "Static",
            Self::Iterator => "Iterator",
            Self::Error => "Error",
        }
    }

    /// The std trait the capability is, by definition: `core::fmt::Debug`
    /// for `Debug`. `None` for `Send` and `Static`, which no impl states,
    /// and `Iterator`, which is never derived.
    pub(crate) const fn std_trait(self) -> Option<&'static str> {
        match self {
            Self::Default => Some("core::default::Default"),
            Self::Debug => Some("core::fmt::Debug"),
            Self::Clone => Some("core::clone::Clone"),
            Self::Copy => Some("core::marker::Copy"),
            Self::PartialEq => Some("core::cmp::PartialEq"),
            Self::Eq => Some("core::cmp::Eq"),
            Self::PartialOrd => Some("core::cmp::PartialOrd"),
            Self::Ord => Some("core::cmp::Ord"),
            Self::Hash => Some("core::hash::Hash"),
            Self::Send | Self::Static | Self::Iterator | Self::Error => None,
        }
    }

    const fn bit(self) -> u16 {
        match self {
            Self::Default => 1 << 0,
            Self::Debug => 1 << 1,
            Self::Clone => 1 << 2,
            Self::Copy => 1 << 3,
            Self::PartialEq => 1 << 4,
            Self::Eq => 1 << 5,
            Self::Send => 1 << 6,
            Self::Static => 1 << 7,
            Self::PartialOrd => 1 << 8,
            Self::Ord => 1 << 9,
            Self::Hash => 1 << 10,
            Self::Iterator => 1 << 11,
            Self::Error => 1 << 12,
        }
    }
}

/// An opaque set proving the capabilities validated for one type definition.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Set(u16);

/// An exact canonical set of capabilities attached to a symbolic item.
///
/// The representation is compared directly and is not a serialized digest or
/// a cross-version compatibility promise.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Fingerprint(Box<[Name]>);

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
enum Name {
    Default,
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Send,
    Static,
    Iterator,
    Error,
}

impl Set {
    /// Create an empty capability set.
    #[must_use]
    pub const fn new() -> Self {
        Self(0)
    }

    /// Create a canonical set from explicit capability declarations.
    #[must_use]
    pub fn from_explicit(capabilities: impl IntoIterator<Item = Kind>) -> Self {
        let mut set = Self::new();
        for capability in capabilities {
            set.insert(capability);
        }
        set
    }

    /// Return whether this set contains a capability.
    #[must_use]
    pub const fn contains(self, capability: Kind) -> bool {
        self.0 & capability.bit() != 0
    }

    fn insert(&mut self, capability: Kind) {
        self.0 |= capability.bit();
    }

    fn remove(&mut self, capability: Kind) {
        self.0 &= !capability.bit();
    }

    pub(crate) fn fingerprint(self) -> Fingerprint {
        let capabilities = Kind::ALL
            .into_iter()
            .filter(|capability| self.contains(*capability))
            .map(Name::from)
            .collect();
        Fingerprint(capabilities)
    }

    pub(crate) fn iter(self) -> impl Iterator<Item = Kind> {
        Kind::ALL
            .into_iter()
            .filter(move |capability| self.contains(*capability))
    }
}

impl Default for Fingerprint {
    fn default() -> Self {
        Set::default().fingerprint()
    }
}

impl From<Kind> for Name {
    fn from(value: Kind) -> Self {
        match value {
            Kind::Default => Self::Default,
            Kind::Debug => Self::Debug,
            Kind::Clone => Self::Clone,
            Kind::Copy => Self::Copy,
            Kind::PartialEq => Self::PartialEq,
            Kind::Eq => Self::Eq,
            Kind::PartialOrd => Self::PartialOrd,
            Kind::Ord => Self::Ord,
            Kind::Hash => Self::Hash,
            Kind::Send => Self::Send,
            Kind::Static => Self::Static,
            Kind::Iterator => Self::Iterator,
            Kind::Error => Self::Error,
        }
    }
}

impl crate::digest::Write for Set {
    fn write(&self, writer: &mut crate::digest::Writer) -> Result<(), crate::digest::Error> {
        writer.tag(0x2200);
        writer.count(self.iter().count());
        for capability in self.iter() {
            write_kind(writer, capability);
        }
        Ok(())
    }
}

impl crate::digest::Write for Fingerprint {
    fn write(&self, writer: &mut crate::digest::Writer) -> Result<(), crate::digest::Error> {
        writer.tag(0x2210);
        writer.count(self.0.len());
        for capability in &self.0 {
            writer.tag(match capability {
                Name::Default => 0x2221,
                Name::Debug => 0x2222,
                Name::Clone => 0x2223,
                Name::Copy => 0x2224,
                Name::PartialEq => 0x2225,
                Name::Eq => 0x2226,
                Name::Send => 0x2227,
                Name::Static => 0x2228,
                Name::PartialOrd => 0x2229,
                Name::Ord => 0x222a,
                Name::Hash => 0x222b,
                Name::Iterator => 0x222c,
                Name::Error => 0x222d,
            });
        }
        Ok(())
    }
}

// Only the imported event mapper digests, a rust-import build's.
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
fn write_kind(writer: &mut crate::digest::Writer, capability: Kind) {
    writer.tag(match capability {
        Kind::Default => 0x2231,
        Kind::Debug => 0x2232,
        Kind::Clone => 0x2233,
        Kind::Copy => 0x2234,
        Kind::PartialEq => 0x2235,
        Kind::Eq => 0x2236,
        Kind::Send => 0x2237,
        Kind::Static => 0x2238,
        Kind::PartialOrd => 0x2239,
        Kind::Ord => 0x223a,
        Kind::Hash => 0x223b,
        Kind::Iterator => 0x223c,
        Kind::Error => 0x223d,
    });
}

#[derive(Clone)]
struct Request {
    source: program::source::Id,
    owner: ImmutableString,
    owner_span: Span,
    kind: type_def::Kind,
    members: Box<[resolved::Type]>,
    requested: Set,
    spans: BTreeMap<Kind, Span>,
    /// An enum's derived `Default`: `Ok` with one `#[default]` unit
    /// variant, else Rust's reason.
    enum_default: Result<(), &'static str>,
    /// Each crate derive whose expansion isn't loaded: as written, the
    /// macro it names, and where it is written.
    unexpanded: Vec<(ImmutableString, ImmutableString, Span)>,
    /// The helper attributes the item's loaded crate derives declare,
    /// which the item and its members may carry.
    helpers: Vec<ImmutableString>,
}

/// What a `#[derive(..)]` path names, resolved as rustc resolves it in the
/// macro namespace: through the file's `use`, then the std prelude.
#[derive(Clone, Debug, Eq, PartialEq)]
enum Derive {
    /// One of std's derives.
    Std(Kind),
    /// A crate's derive macro, at the path the program's `use` or path
    /// names it by (`serde::Serialize`).
    Crate(ImmutableString),
    /// A crate's derive macro whose expansion is loaded beside the item:
    /// its items are the program's own, and its helper attributes the
    /// item's.
    Expanded(Box<[ImmutableString]>),
    /// Nothing in scope.
    Unknown,
}

/// The std derive `path` names, as `std::fmt::Debug` or `core::cmp::Ord`.
fn std_derive(path: &[&str]) -> Option<Kind> {
    let [root, module, name] = path else {
        return None;
    };
    if !matches!(*root, "std" | "core") {
        return None;
    }
    let kind = Kind::from_derive(name)?;
    let home = match kind {
        Kind::Debug => "fmt",
        Kind::Clone => "clone",
        Kind::Copy => "marker",
        Kind::Default => "default",
        Kind::Hash => "hash",
        Kind::PartialEq | Kind::Eq | Kind::PartialOrd | Kind::Ord => "cmp",
        Kind::Send | Kind::Static | Kind::Iterator | Kind::Error => return None,
    };
    (*module == home).then_some(kind)
}

/// What the derive `path`, written in a file whose imports are `uses`,
/// names.
fn derive_target(
    path: &crate::item::type_ref::Path,
    uses: &[&item::Use],
    host: &crate::host::Registry,
) -> Derive {
    let segments = path
        .segments
        .iter()
        .map(|segment| segment.name.text.as_str())
        .collect::<Vec<_>>();
    let binding = |name: &str| {
        uses.iter()
            .flat_map(|used| used.bindings.iter())
            .find(|binding| binding.name.text == name)
    };
    let named = |qualified: &str| {
        let parts = qualified.split("::").collect::<Vec<_>>();
        if let Some(kind) = std_derive(&parts) {
            Derive::Std(kind)
        } else if host.derive_macro(qualified) {
            Derive::Crate(qualified.into())
        } else {
            Derive::Unknown
        }
    };
    match segments.as_slice() {
        [] => Derive::Unknown,
        // A name a `use` brought into the macro namespace, else std's
        // prelude. A `use` of a trait alone leaves the prelude's derive.
        [name] if !path.global => {
            if let Some(binding) = binding(name)
                && let found @ (Derive::Std(_) | Derive::Crate(_)) = named(&binding.qualified)
            {
                return found;
            }
            Kind::from_derive(name).map_or(Derive::Unknown, Derive::Std)
        }
        [first, rest @ ..] => {
            let mut qualified = match binding(first) {
                Some(binding) if !path.global => binding.qualified.to_string(),
                _ => (*first).to_string(),
            };
            for segment in rest {
                qualified.push_str("::");
                qualified.push_str(segment);
            }
            named(&qualified)
        }
    }
}

/// A crate derive whose expansion a program loaded: the macro the expansion
/// came from (`serde::Serialize`) and the helper attributes it declares
/// (`serde`), as its kept source names them.
#[derive(Clone, Debug)]
pub(crate) struct Loaded {
    pub(crate) resolved: ImmutableString,
    pub(crate) helpers: Box<[ImmutableString]>,
}

/// Each crate derive whose expansion a program loaded, by the source and
/// span of the derive as written.
pub(crate) type Expanded = BTreeMap<(program::source::Id, Span), Loaded>;

pub(crate) fn resolve(
    items: &[item::Shell],
    host: &crate::host::Registry,
    expanded: &Expanded,
) -> Result<BTreeMap<type_def::Id, Set>, LocatedError> {
    let mut requests = BTreeMap::new();
    let mut uses = BTreeMap::<program::source::Id, Vec<&item::Use>>::new();
    for shell in items {
        if let item::Kind::Use(used) = &shell.kind {
            uses.entry(shell.source).or_default().push(used);
        }
    }
    let derive =
        |source: program::source::Id, path: &crate::item::type_ref::Path| match derive_target(
            path,
            uses.get(&source).map_or(&[][..], Vec::as_slice),
            host,
        ) {
            Derive::Crate(resolved) => match expanded.get(&(source, path.span)) {
                Some(loaded) if loaded.resolved == resolved => {
                    Derive::Expanded(loaded.helpers.clone())
                }
                _ => Derive::Crate(resolved),
            },
            target => target,
        };
    let mut unexpanded = Vec::new();

    for shell in items {
        let request = match &shell.kind {
            item::Kind::Struct(item) => Request::new(
                &derive,
                shell.source,
                &item.header,
                &item.name.text,
                item.name.span,
                type_def::Kind::Struct,
                item.fields
                    .iter()
                    .map(|field| {
                        // A `&str` field is a shared reference: `Copy`.
                        if field.shared_str {
                            resolved::Type::Reference {
                                mutable: false,
                                lifetime: None,
                                target: Box::new(field.ty.clone()),
                                span: field.span,
                            }
                        } else {
                            field.ty.clone()
                        }
                    })
                    .collect(),
            )
            .map_err(|error| LocatedError::primary(shell.source, error))?,
            item::Kind::Enum(item) => Request::new(
                &derive,
                shell.source,
                &item.header,
                &item.name.text,
                item.name.span,
                type_def::Kind::Enum,
                item.variants
                    .iter()
                    .flat_map(|variant| variant.payload.iter().cloned())
                    .collect(),
            )
            .map(|request| Request {
                enum_default: match item
                    .variants
                    .iter()
                    .filter(|variant| variant.default.is_some())
                    .collect::<Vec<_>>()
                    .as_slice()
                {
                    [variant] if variant.payload.is_empty() => Ok(()),
                    [_] => Err("the `#[default]` attribute may only be used on unit enum variants"),
                    [] => Err("no default declared: mark a unit variant `#[default]`"),
                    _ => Err("multiple declared defaults"),
                },
                ..request
            })
            .map_err(|error| LocatedError::primary(shell.source, error))?,
            item::Kind::Function(item) => {
                attributes_in_scope(shell, &item.header.attributes, &uses, &[])?;
                continue;
            }
            item::Kind::Use(_) | item::Kind::Impl(_) | item::Kind::Trait(_) => continue,
        };
        // An item whose crate derive isn't expanded yet is rustc's to
        // expand first, and its attributes are checked once it is.
        if request.unexpanded.is_empty() {
            let members: Vec<&crate::item::Attribute> = match &shell.kind {
                item::Kind::Struct(item) => item
                    .fields
                    .iter()
                    .flat_map(|field| field.attributes.iter())
                    .collect(),
                item::Kind::Enum(item) => item
                    .variants
                    .iter()
                    .flat_map(|variant| {
                        variant
                            .attributes
                            .iter()
                            .chain(variant.field_attributes.iter().flatten())
                    })
                    .collect(),
                _ => Vec::new(),
            };
            let header = match &shell.kind {
                item::Kind::Struct(item) => &item.header,
                item::Kind::Enum(item) => &item.header,
                _ => unreachable!("only nominal items create capability requests"),
            };
            attributes_in_scope(
                shell,
                header.attributes.iter().chain(members),
                &uses,
                &request.helpers,
            )?;
        }
        if let Some(&(_, _, attribute)) = request.unexpanded.first() {
            let header = match &shell.kind {
                item::Kind::Struct(item) => &item.header,
                item::Kind::Enum(item) => &item.header,
                _ => unreachable!("only nominal items create capability requests"),
            };
            unexpanded.push((
                request.owner.clone(),
                attribute,
                Expansion {
                    source: shell.source,
                    path: shell.key.as_ref().map_or_else(
                        || request.owner.clone(),
                        |key| crate::package::expansion_path(key.modules(), key.name()),
                    ),
                    item: header.written_span(shell.span),
                    derives: request
                        .unexpanded
                        .iter()
                        .map(|(written, resolved, _)| (written.clone(), resolved.clone()))
                        .collect(),
                },
            ));
        }

        let definition = match &shell.kind {
            item::Kind::Struct(item) => item.definition,
            item::Kind::Enum(item) => item.definition,
            item::Kind::Use(_)
            | item::Kind::Impl(_)
            | item::Kind::Trait(_)
            | item::Kind::Function(_) => {
                unreachable!("only nominal items create capability requests")
            }
        };
        requests.insert(definition, request);
    }
    // rustc expands every crate derive at once, so each is asked for in one
    // failure, at the first.
    if let Some((owner, attribute, first)) = unexpanded.first() {
        return Err(LocatedError::primary(
            first.source,
            Error::ExpansionRequired {
                owner: owner.clone(),
                attribute: *attribute,
                items: unexpanded
                    .iter()
                    .map(|(_, _, expansion)| expansion.clone())
                    .collect(),
            },
        ));
    }

    // Structural capabilities are coinductive: a recursive enum can provide
    // `Clone`, for example, when every way out of the cycle also provides it.
    // `Send` and `Static` are facts proven for every script nominal rather
    // than source-requested derives, so they enter the same greatest fixed
    // point even when they do not appear in an attribute. `Default` is
    // constructive instead, so it starts empty and is added only after all
    // fields already have a finite default proof.
    // A hand-written `impl Clone for T` (or `PartialEq`, `Eq`, `Copy`,
    // `Default`, `Debug`) provides the capability outright, as an impl does
    // in Rust; deriving it as well is a conflicting implementation.
    let mut manual = BTreeMap::<type_def::Id, Set>::new();
    for shell in items {
        let item::Kind::Impl(implementation) = &shell.kind else {
            continue;
        };
        let Some(item::TraitImpl::User { name, arguments }) = &implementation.trait_ else {
            continue;
        };
        let Some(capability) = Kind::from_derive(&name.text) else {
            continue;
        };
        // `impl PartialEq<Feet> for Meters` compares with another type: the
        // capability, and a derive, are the comparison with `Self`.
        if !compares_with_self(arguments, &implementation.owner) {
            continue;
        }
        let resolved::Type::Path(resolved::Path {
            target: resolved::Target::Script { definition, .. },
            ..
        }) = &implementation.owner
        else {
            continue;
        };
        if let Some(request) = requests.get(definition)
            && request.requested.contains(capability)
        {
            return Err(LocatedError::primary(
                shell.source,
                Error::InvalidDerive {
                    owner: request.owner.clone(),
                    capability: capability.name().into(),
                    reason: "conflicting implementations: it is both derived and implemented"
                        .into(),
                    attribute: name.span,
                    declaration: request.owner_span,
                },
            ));
        }
        manual.entry(*definition).or_default().insert(capability);
    }

    let mut resolved: BTreeMap<_, _> = requests
        .iter()
        .map(|(&definition, request)| {
            let mut candidates = request.requested;
            candidates.remove(Kind::Default);
            candidates.insert(Kind::Send);
            candidates.insert(Kind::Static);
            for capability in manual
                .get(&definition)
                .into_iter()
                .flat_map(|set| set.iter())
            {
                candidates.insert(capability);
            }
            (definition, candidates)
        })
        .collect();

    let mut objects = objects(items);
    native_objects(
        requests.values().flat_map(|request| request.members.iter()),
        host,
        &mut objects,
    );
    loop {
        let previous = resolved.clone();
        let mut next = previous.clone();

        for (&definition, request) in &requests {
            let set = next
                .get_mut(&definition)
                .expect("each capability request has one result set");

            for capability in Kind::ALL {
                if manual
                    .get(&definition)
                    .is_some_and(|set| set.contains(capability))
                {
                    continue;
                }
                if !request.requested.contains(capability)
                    && !matches!(capability, Kind::Send | Kind::Static)
                {
                    continue;
                }
                if capability == Kind::Default {
                    if !set.contains(capability)
                        && request.supports(
                            definition,
                            capability,
                            Known {
                                types: &previous,
                                objects: &objects,
                            },
                        )
                    {
                        set.insert(capability);
                    }
                } else if set.contains(capability)
                    && !request.supports(
                        definition,
                        capability,
                        Known {
                            types: &previous,
                            objects: &objects,
                        },
                    )
                {
                    set.remove(capability);
                }
            }
        }

        if next == previous {
            break;
        }
        resolved = next;
    }

    for (&definition, request) in &requests {
        let set = resolved
            .get(&definition)
            .expect("each capability request has one result set");

        for capability in Kind::ALL {
            if request.requested.contains(capability) && !set.contains(capability) {
                return Err(LocatedError::primary(
                    request.source,
                    Error::InvalidDerive {
                        owner: request.owner.clone(),
                        capability: capability.name().into(),
                        reason: request.reason(
                            definition,
                            capability,
                            Known {
                                types: &resolved,
                                objects: &objects,
                            },
                        ),
                        attribute: request.spans[&capability],
                        declaration: request.owner_span,
                    },
                ));
            }
        }
    }

    Ok(resolved)
}

/// What a derive's members are proved against: the program's types'
/// capabilities so far, and each program trait's as a `dyn` type.
#[derive(Clone, Copy)]
struct Known<'a> {
    types: &'a BTreeMap<type_def::Id, Set>,
    objects: &'a BTreeMap<ImmutableString, Set>,
}

/// The capabilities each program trait's `dyn` type has: those its
/// supertraits name, through their own supertraits. Traits are known by
/// name crate-wide, so two traits of one name give what both give.
fn objects(items: &[item::Shell]) -> BTreeMap<ImmutableString, Set> {
    let mut declared = BTreeMap::<&ImmutableString, Vec<&item::Trait>>::new();
    for shell in items {
        if let item::Kind::Trait(declaration) = &shell.kind {
            declared
                .entry(&declaration.name.text)
                .or_default()
                .push(declaration);
        }
    }
    let mut objects = BTreeMap::new();
    for name in declared.keys() {
        let mut given = None::<Set>;
        for declaration in &declared[name] {
            let mut set = Set::new();
            let mut seen = Vec::new();
            let mut pending = vec![*declaration];
            while let Some(each) = pending.pop() {
                set.0 |= each.supertraits.0 .0;
                for parent in &each.supertraits.1 {
                    if seen.contains(&&parent.text) {
                        continue;
                    }
                    seen.push(&parent.text);
                    pending.extend(declared.get(&parent.text).into_iter().flatten());
                }
            }
            given = Some(given.map_or(set, |given| Set(given.0 & set.0)));
        }
        objects.insert((*name).clone(), given.unwrap_or_default());
    }
    objects
}

/// The capabilities of each crate trait's `dyn` type among the derives'
/// `members`, by the name the resolver writes it with (its path,
/// `type_ref::native_trait`), as rustc elaborates the trait's supertraits
/// (the header's `supertraits`): `dyn Window` of iced_core's `trait Window:
/// HasWindowHandle + HasDisplayHandle + Debug` is `Debug`, whether a `use`
/// or a path names it.
fn native_objects<'a>(
    members: impl IntoIterator<Item = &'a resolved::Type>,
    host: &crate::host::Registry,
    objects: &mut BTreeMap<ImmutableString, Set>,
) {
    #[cfg(feature = "rust-import")]
    {
        let mut pending = members.into_iter().collect::<Vec<_>>();
        while let Some(ty) = pending.pop() {
            match ty {
                resolved::Type::Unit(_) => {}
                resolved::Type::Tuple { members, .. } => pending.extend(members.iter()),
                resolved::Type::Reference { target, .. } => pending.push(target),
                resolved::Type::Path(path) => {
                    pending.extend(path.arguments.iter().filter_map(|argument| match argument {
                        resolved::Argument::Type(ty) => Some(ty),
                        resolved::Argument::Lifetime(_) => None,
                    }));
                    let Some(name) = ty.dyn_trait() else {
                        continue;
                    };
                    if !resolved::is_native_trait(name) || objects.contains_key(name) {
                        continue;
                    }
                    let Some(header) = crate::host::path::Path::parse(name)
                        .ok()
                        .and_then(|path| host.trait_header(&path))
                    else {
                        continue;
                    };
                    objects.insert(name.into(), supertraits_give(&header.supertraits));
                }
            }
        }
    }
    #[cfg(not(feature = "rust-import"))]
    let _ = (members.into_iter(), host, objects);
}

/// What a `dyn` type of a trait whose elaborated supertraits are
/// `supertraits`, by their paths, derives: each std trait among them.
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
fn supertraits_give(supertraits: &[ImmutableString]) -> Set {
    let mut set = Set::new();
    for supertrait in supertraits {
        let parts = supertrait.split("::").collect::<Vec<_>>();
        let kind = match parts.as_slice() {
            ["core" | "std", "marker", "Send"] => Some(Kind::Send),
            _ => std_derive(&parts),
        };
        if let Some(kind) = kind {
            set.insert(kind);
        }
    }
    set
}

/// rustc's error for an attribute among `attributes`, on `shell`'s item
/// or its members, that names nothing in scope, where `helpers` are the
/// helper attributes its crate derives declare
/// ([`crate::resolve::attribute::unknown`]).
fn attributes_in_scope<'a>(
    shell: &item::Shell,
    attributes: impl IntoIterator<Item = &'a crate::item::Attribute>,
    uses: &BTreeMap<program::source::Id, Vec<&item::Use>>,
    helpers: &[ImmutableString],
) -> Result<(), LocatedError> {
    let uses = uses.get(&shell.source).map_or(&[][..], Vec::as_slice);
    match crate::resolve::attribute::unknown(attributes, uses, helpers) {
        Some(error) => Err(LocatedError::primary(shell.source, error)),
        None => Ok(()),
    }
}

impl Request {
    fn new(
        derive: &dyn Fn(program::source::Id, &crate::item::type_ref::Path) -> Derive,
        source: program::source::Id,
        header: &crate::item::Header,
        owner: &str,
        owner_span: Span,
        kind: type_def::Kind,
        members: Box<[resolved::Type]>,
    ) -> Result<Self, Error> {
        let mut requested = Set::default();
        let mut spans = BTreeMap::new();
        let mut unexpanded = Vec::new();
        let mut helpers = Vec::new();

        for attribute in &header.attributes {
            if attribute.path.segments.len() != 1
                || attribute.path.segments[0].name.text != "derive"
            {
                continue;
            }

            for argument in &attribute.arguments {
                let name = argument
                    .segments
                    .iter()
                    .map(|segment| segment.name.text.as_str())
                    .collect::<Vec<_>>()
                    .join("::");
                let capability = match derive(source, argument) {
                    Derive::Std(capability) => capability,
                    // rustc expands it, and its items are the program's
                    // (D740).
                    Derive::Crate(path) => {
                        unexpanded.push((
                            crate::item::written_path(argument).into(),
                            path,
                            argument.span,
                        ));
                        continue;
                    }
                    Derive::Expanded(declared) => {
                        helpers.extend(declared);
                        continue;
                    }
                    Derive::Unknown => {
                        return Err(Error::Syntax {
                            message: format!("cannot find derive macro `{name}` in this scope")
                                .into(),
                            label: ImmutableString::new(),
                            help: None,
                            at: argument.span,
                        });
                    }
                };
                if spans.insert(capability, argument.span).is_some() {
                    return Err(Error::InvalidDerive {
                        owner: owner.into(),
                        capability: capability.name().into(),
                        reason: "capability is derived more than once".into(),
                        attribute: argument.span,
                        declaration: owner_span,
                    });
                }
                requested.insert(capability);
            }
        }

        Ok(Self {
            source,
            owner: owner.into(),
            owner_span,
            kind,
            members,
            requested,
            spans,
            enum_default: Ok(()),
            unexpanded,
            helpers,
        })
    }

    fn supports(&self, definition: type_def::Id, capability: Kind, known: Known<'_>) -> bool {
        if capability == Kind::Default && self.kind == type_def::Kind::Enum {
            return self.enum_default.is_ok();
        }
        if capability == Kind::Copy && !known.types[&definition].contains(Kind::Clone) {
            return false;
        }
        if capability == Kind::Eq && !known.types[&definition].contains(Kind::PartialEq) {
            return false;
        }
        // `Ord: Eq + PartialOrd`, `PartialOrd: PartialEq`.
        if capability == Kind::PartialOrd && !known.types[&definition].contains(Kind::PartialEq) {
            return false;
        }
        if capability == Kind::Ord
            && !(known.types[&definition].contains(Kind::Eq)
                && known.types[&definition].contains(Kind::PartialOrd))
        {
            return false;
        }

        self.members
            .iter()
            .all(|ty| type_supports(ty, capability, known))
    }

    /// Rust's reason the derive of `capability` fails. A field or variant
    /// payload that lacks it is named by its type, as rustc's E0277 names it.
    fn reason(
        &self,
        definition: type_def::Id,
        capability: Kind,
        known: Known<'_>,
    ) -> ImmutableString {
        if capability == Kind::Default
            && let Err(reason) = self.enum_default
        {
            return reason.into();
        }
        let proven = |kind| known.types[&definition].contains(kind);
        let requirement = match capability {
            Kind::Copy if !self.requested.contains(Kind::Clone) => Some("Copy requires Clone"),
            Kind::Copy if !proven(Kind::Clone) => Some("Clone could not be proven"),
            Kind::Eq if !self.requested.contains(Kind::PartialEq) => Some("Eq requires PartialEq"),
            Kind::Eq if !proven(Kind::PartialEq) => Some("PartialEq could not be proven"),
            Kind::PartialOrd if !proven(Kind::PartialEq) => Some("PartialOrd requires PartialEq"),
            Kind::Ord if !(proven(Kind::Eq) && proven(Kind::PartialOrd)) => {
                Some("Ord requires Eq and PartialOrd")
            }
            _ => None,
        };
        if let Some(requirement) = requirement {
            return requirement.into();
        }
        match self
            .members
            .iter()
            .find(|ty| !type_supports(ty, capability, known))
        {
            Some(ty) => format!(
                "the field or variant payload `{}` doesn't implement `{}`",
                crate::resolved::full_type_name(ty),
                capability.name()
            )
            .into(),
            None => "capability requirements are not satisfied".into(),
        }
    }
}

fn type_supports(ty: &resolved::Type, capability: Kind, known: Known<'_>) -> bool {
    match ty {
        resolved::Type::Unit(_) => true,
        resolved::Type::Tuple { members, .. } => members
            .iter()
            .all(|member| type_supports(member, capability, known)),
        // A shared `&T` is `Copy` and `Clone`, and derives the comparison
        // and `Debug` traits from `T`.
        resolved::Type::Reference {
            mutable: false,
            target,
            ..
        } => match capability {
            Kind::Clone | Kind::Copy => true,
            Kind::Debug
            | Kind::PartialEq
            | Kind::Eq
            | Kind::PartialOrd
            | Kind::Ord
            | Kind::Hash => type_supports(target, capability, known),
            _ => false,
        },
        // A `&mut T` derives the comparison and `Debug` traits from `T`,
        // read through the reference (D1113).
        resolved::Type::Reference { target, .. } => match capability {
            Kind::Debug
            | Kind::PartialEq
            | Kind::Eq
            | Kind::PartialOrd
            | Kind::Ord
            | Kind::Hash => type_supports(target, capability, known),
            _ => false,
        },
        // `Option<T>` is `Default`, and otherwise derives from `T`.
        resolved::Type::Path(_) if let Some(element) = ty.option_element() => {
            capability == Kind::Default || type_supports(element, capability, known)
        }
        // `Vec<T>` and `VecDeque<T>` are `Default`, and otherwise derive
        // from `T`.
        resolved::Type::Path(_) if let Some(element) = ty.sequence_element() => {
            capability == Kind::Default || type_supports(element, capability, known)
        }
        // `[T; N]` derives from `T`; Rust's `Default` stops at 32 elements
        // (and holds for `[T; 0]` whatever `T`), so an array of a const
        // parameter's length has none.
        resolved::Type::Path(_) if let Some((element, length)) = ty.array_element() => {
            match (capability, length.fixed()) {
                (Kind::Default, Some(0)) => true,
                (Kind::Default, None) => false,
                (Kind::Default, Some(length)) if length > 32 => false,
                _ => type_supports(element, capability, known),
            }
        }
        // Maps and sets are `Default`, never `Copy`, and otherwise derive
        // from their arguments; only the B-tree kinds are ordered or `Hash`.
        resolved::Type::Path(_) if let Some((name, arguments)) = ty.keyed_arguments() => {
            match capability {
                Kind::Default => true,
                Kind::Copy => false,
                Kind::PartialOrd | Kind::Ord | Kind::Hash if name.starts_with("Hash") => false,
                _ => arguments
                    .iter()
                    .all(|argument| type_supports(argument, capability, known)),
            }
        }
        // `RefCell<T>` and `Cell<T>` are never `Copy` or `Hash`, and
        // otherwise derive from `T`. A `Cell`'s value is copied out, so its
        // traits other than `Default`, `Send` and `Static` also need
        // `T: Copy`.
        resolved::Type::Path(_) if let Some((cell, element)) = ty.cell_element() => {
            !matches!(capability, Kind::Copy | Kind::Hash)
                && (cell == "RefCell"
                    || matches!(capability, Kind::Default | Kind::Send | Kind::Static)
                    || type_supports(element, Kind::Copy, known))
                && type_supports(element, capability, known)
        }
        // std's `dyn Error` is `Debug`, its supertrait.
        resolved::Type::Path(_) if ty.dyn_trait() == Some("Error") => capability == Kind::Debug,
        // A program's `dyn Trait` has what its supertraits give, as
        // `dyn Window` of `trait Window: Debug` is `Debug`.
        resolved::Type::Path(_)
            if let Some(supertraits) = ty.dyn_trait().and_then(|name| known.objects.get(name)) =>
        {
            supertraits.contains(capability)
        }
        // `Reverse<T>` derives everything from `T`.
        resolved::Type::Path(_) if let Some(element) = ty.reverse_element() => {
            type_supports(element, capability, known)
        }
        // `Box<T>` derives from `T`, and is never `Copy`. `Rc<T>` and
        // `Arc<T>` are `Clone` for any `T`, and an `Rc` is not `Send`.
        resolved::Type::Path(_) if let Some((pointer, element)) = ty.pointer_element() => {
            match (pointer, capability) {
                (_, Kind::Copy) | ("Rc", Kind::Send) => false,
                ("Rc" | "Arc", Kind::Clone) => true,
                _ => type_supports(element, capability, known),
            }
        }
        // A `Weak` is `Clone`, `Debug` and `Default` for any `T`, and
        // compares, orders or hashes nothing; std's `sync::Weak` crosses
        // threads as its `T` does, and `rc::Weak` never.
        resolved::Type::Path(_) if let Some((weak, element)) = ty.weak_element() => {
            match (weak, capability) {
                (_, Kind::Clone | Kind::Debug | Kind::Default) => true,
                ("Weak", Kind::Send) => false,
                (_, Kind::Send | Kind::Static) => type_supports(element, capability, known),
                _ => false,
            }
        }
        // A function type is `Copy`, `Clone`, `Debug` and the marker `Eq`;

        // Rawr does not compare, hash or default function values.
        resolved::Type::Path(_) if ty.fn_signature().is_some() => {
            matches!(
                capability,
                Kind::Clone | Kind::Copy | Kind::Debug | Kind::Eq
            )
        }
        // `Result<T, E>` is never `Default`, and otherwise derives from both.
        resolved::Type::Path(_) if let Some((ok, err)) = ty.result_elements() => {
            capability != Kind::Default
                && type_supports(ok, capability, known)
                && type_supports(err, capability, known)
        }
        resolved::Type::Path(path) => match &path.target {
            resolved::Target::Builtin => builtin_supports(&path.name, capability),
            // A generic parameter's capabilities are checked where it is
            // instantiated, as a derive's bounds are.
            resolved::Target::Parameter
            | resolved::Target::Opaque(_)
            | resolved::Target::Projection(..)
            | resolved::Target::Alias(_)
            | resolved::Target::Std(_) => true,
            resolved::Target::Host { definition, .. } => {
                definition.capabilities().contains(capability)
            }
            resolved::Target::Script { definition, .. } => known
                .types
                .get(definition)
                .is_some_and(|set| set.contains(capability)),
        },
    }
}

/// Whether a trait impl for `owner` whose header writes `arguments` is the
/// impl at `Self`: no argument, so its default `Rhs = Self`, or `Self` or
/// the owner itself.
pub(crate) fn compares_with_self(arguments: &[resolved::Type], owner: &resolved::Type) -> bool {
    match arguments {
        [] => true,
        [argument] => {
            matches!(
                argument,
                resolved::Type::Path(resolved::Path { name, target: resolved::Target::Parameter, .. })
                    if name.as_str() == "Self"
            ) || crate::resolved::full_type_name(argument) == crate::resolved::full_type_name(owner)
        }
        _ => false,
    }
}

/// Whether rawr's builtin type `name` has `capability`: std implements
/// the capability's trait for the std type it stands for. Each such type
/// owns its value, so it is `Send` and `Static`.
pub(crate) fn builtin_supports(name: &str, capability: Kind) -> bool {
    let Some(key) = std_path::builtin_key(crate::host::runtime_builtin(name)) else {
        return false;
    };
    match capability.std_trait() {
        Some(definition) => std_table::impls(definition, key).next().is_some(),
        None => matches!(capability, Kind::Send | Kind::Static),
    }
}

#[cfg(test)]
mod tests {
    use super::Kind;
    use crate::host::facade;
    use crate::{capability, resolve, Engine, ImmutableString};

    struct Opaque;

    #[test]
    fn send_and_static_are_intrinsic_coinductive_facts() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit(
                "struct Leaf { text: String } \
                 enum Cycle { End, Next(Box<Cycle>) } \
                 struct Root { leaf: Leaf, cycle: Cycle }",
            )
            .unwrap();
        let program = resolve::resolve(unit, engine.host_registry()).unwrap();

        for definition in program.types() {
            let capabilities = definition.capabilities();
            assert!(capabilities.contains(Kind::Send));
            assert!(capabilities.contains(Kind::Static));
            assert!(!capabilities.contains(Kind::Clone));
        }
    }

    #[test]
    fn references_break_intrinsic_structural_facts() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit("struct Borrowed<'a> { value: &'a i64 }")
            .unwrap();
        let program = resolve::resolve(unit, engine.host_registry()).unwrap();
        let capabilities = program.types()[0].capabilities();

        assert!(!capabilities.contains(Kind::Send));
        assert!(!capabilities.contains(Kind::Static));
    }

    #[test]
    fn a_crate_traits_elaborated_supertraits_give_its_dyn_types_derives() {
        // iced_core's `trait Window: HasWindowHandle + HasDisplayHandle +
        // Debug`, as the extraction elaborates it.
        let given = super::supertraits_give(&[
            "core::fmt::Debug".into(),
            "raw_window_handle::HasDisplayHandle".into(),
            "raw_window_handle::HasWindowHandle".into(),
        ]);
        assert!(given.contains(super::Kind::Debug));
        assert!(!given.contains(super::Kind::Clone));
        assert!(!given.contains(super::Kind::Send));
    }

    #[cfg(feature = "rust-import")]
    #[test]
    fn a_crate_traits_dyn_field_derives_its_supertraits_by_its_path() {
        let resolved = |supertraits: &[&str], source: &str| {
            let mut engine = Engine::new();
            let mut builder = facade::Builder::new("ui", facade::Abi::new(1).unwrap()).unwrap();
            builder
                .trait_header(
                    "Window",
                    [0x57; 32],
                    Box::default(),
                    Box::default(),
                    None,
                    None,
                    Box::default(),
                    supertraits.iter().map(|path| (*path).into()).collect(),
                )
                .unwrap();
            let mut allocation = crate::host::TestImportAllocation::default();
            let (facade, _) = builder
                .finish_imported(Box::default(), &mut allocation)
                .unwrap();
            engine.register_host_facade(facade).unwrap();
            let unit = engine.parse_unit(source).unwrap();
            resolve::resolve(unit, engine.host_registry()).map(|_| ())
        };
        for source in [
            "#[derive(Debug)] struct Shell<'a> { window: &'a dyn ui::Window }",
            "#[derive(Debug)] struct Shell<'a> { window: Option<&'a dyn ui::Window> }",
        ] {
            let debug = resolved(&["core::fmt::Debug"], source);
            assert!(debug.is_ok(), "{source}: {}", debug.err().unwrap());
            assert!(resolved(&[], source).is_err(), "{source}");
        }
    }

    #[test]
    fn a_dyn_field_derives_what_its_traits_supertraits_give() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit(
                "use std::fmt::Debug; \
                 trait Handle: Debug {} \
                 trait Window: Handle {} \
                 #[derive(Debug)] struct Shell<'a> { window: &'a dyn Window }",
            )
            .unwrap();
        let program = resolve::resolve(unit, engine.host_registry()).unwrap();

        assert!(program.types()[0].capabilities().contains(Kind::Debug));
        let unit = engine
            .parse_unit("trait Plain {} #[derive(Debug)] struct Shell<'a> { plain: &'a dyn Plain }")
            .unwrap();
        assert!(resolve::resolve(unit, engine.host_registry()).is_err());
    }

    #[test]
    fn a_dyn_field_of_a_trait_a_use_reaches_derives_its_supertraits() {
        // iced_core's `shell.rs` reaches `trait Window` of `window.rs`
        // through `use crate::Window`.
        let compiled = |window: &str| {
            let root = std::path::Path::new("/derive-fixture");
            let entry = root.join("src/main.rs");
            let snapshot = crate::package::snapshot::Snapshot::new(
                entry.clone(),
                vec![
                    (
                        root.join("Cargo.toml"),
                        "[package]\nname = \"shells\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
                            .into(),
                    ),
                    (
                        entry,
                        "// rawr\nmod shell;\nmod window;\npub use window::Window;\n\
                         fn main() {\n    let shell: Option<shell::Shell<'static>> = None;\n    \
                         println!(\"{shell:?}\");\n}\n"
                            .into(),
                    ),
                    (root.join("src/window.rs"), format!("// rawr\n{window}\n").into()),
                    (
                        root.join("src/shell.rs"),
                        "// rawr\nuse crate::Window;\n\
                         #[derive(Debug)]\npub struct Shell<'a> {\n    window: &'a dyn Window,\n}\n"
                            .into(),
                    ),
                ],
            )
            .unwrap();
            crate::package::Compiler::new(&Engine::new())
                .compile_package_snapshot(&snapshot)
                .map_err(|error| error.to_string())
        };

        let debug = compiled("use std::fmt::Debug;\npub trait Window: Debug {}");
        assert!(debug.is_ok(), "{}", debug.err().unwrap());
        let plain = compiled("pub trait Window {}").err().unwrap();
        assert!(plain.contains("doesn't implement `Debug`"), "{plain}");
    }

    #[test]
    fn a_failed_derive_names_the_member_type_that_lacks_it() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit("struct Plain; #[derive(Debug)] struct Shell { plain: Plain }")
            .unwrap();
        let error = resolve::resolve(unit, engine.host_registry())
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("the field or variant payload `Plain` doesn't implement `Debug`"),
            "{error}"
        );
    }

    #[test]
    fn a_hand_debug_impl_gives_a_field_its_debug() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit(
                "#[derive(Clone)] struct Waker { wake: u8 } \
                 impl std::fmt::Debug for Waker { \
                     fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { \
                         f.debug_struct(\"Waker\").finish() \
                     } \
                 } \
                 #[derive(Debug)] struct Shell { waker: Waker }",
            )
            .unwrap();
        let program = resolve::resolve(unit, engine.host_registry()).unwrap();

        assert!(program.types()[1].capabilities().contains(Kind::Debug));
    }

    #[test]
    fn host_edges_require_each_explicit_structural_fact() {
        let mut engine = Engine::new();
        let mut builder = facade::Builder::new("host", facade::Abi::new(1).unwrap()).unwrap();
        builder
            .type_::<Opaque>("Opaque", &[], &[capability::Kind::Send])
            .unwrap();
        engine
            .register_host_facade(builder.finish().unwrap())
            .unwrap();

        let unit = engine
            .parse_unit("use host::Opaque; struct Wrapper { value: Opaque }")
            .unwrap();
        let program = resolve::resolve(unit, engine.host_registry()).unwrap();
        let capabilities = program.types()[0].capabilities();

        assert!(capabilities.contains(Kind::Send));
        assert!(!capabilities.contains(Kind::Static));
    }

    #[test]
    fn structural_facts_are_not_parseable_derives() {
        for capability in ["Send", "Static"] {
            let source = format!("#[derive({capability})] struct Value;");
            let error = crate::package::Compiler::new(&Engine::new())
                .compile(&source)
                .unwrap_err();
            assert!(
                error.to_string().contains(&format!(
                    "cannot find derive macro `{capability}` in this scope"
                )),
                "{error}"
            );
        }
    }

    /// An engine whose crate `serde` has the derive macros `Serialize` and
    /// `Deserialize`.
    fn serde() -> Engine {
        let mut engine = Engine::new();
        let mut builder = facade::Builder::new("serde", facade::Abi::new(1).unwrap()).unwrap();
        builder.derive("Serialize").unwrap();
        builder.derive("Deserialize").unwrap();
        engine
            .register_host_facade(builder.finish().unwrap())
            .unwrap();
        engine
    }

    /// The resolver's error for `source`, and the text its span covers.
    fn derive_error(engine: &Engine, source: &str) -> (resolve::Error, String) {
        let unit = engine.parse_unit(source).unwrap();
        let Err(error) = resolve::resolve(unit, engine.host_registry()) else {
            panic!("expected `{source}` to be rejected");
        };
        let text = error.primary_span().text(source).to_owned();
        (error, text)
    }

    #[test]
    fn a_std_derive_resolves_by_its_name_or_its_std_path() {
        let engine = Engine::new();
        let unit = engine
            .parse_unit(
                "use std::fmt::Debug; \
                 #[derive(Debug, std::clone::Clone, core::cmp::PartialEq)] struct Value;",
            )
            .unwrap();
        let program = resolve::resolve(unit, engine.host_registry()).unwrap();
        let capabilities = program.types()[0].capabilities();
        assert!(capabilities.contains(Kind::Debug));
        assert!(capabilities.contains(Kind::Clone));
        assert!(capabilities.contains(Kind::PartialEq));
    }

    #[test]
    fn a_derive_that_names_nothing_is_rustcs_cannot_find() {
        let engine = serde();
        for (source, name) in [
            ("#[derive(Debug, Serialize)] struct Value;", "Serialize"),
            ("#[derive(serde::Hash)] struct Value;", "serde::Hash"),
            (
                "#[derive(std::fmt::Clone)] struct Value;",
                "std::fmt::Clone",
            ),
        ] {
            let (error, text) = derive_error(&engine, source);
            assert!(
                matches!(&error, resolve::Error::Syntax { message, .. }
                    if *message == format!("cannot find derive macro `{name}` in this scope")),
                "{error:?}"
            );
            assert_eq!(text, name);
        }
    }

    #[test]
    fn a_crates_derive_resolves_through_use_or_its_path_and_asks_for_its_expansion() {
        let engine = serde();
        for (source, written, resolved) in [
            (
                "use serde::{Deserialize, Serialize};\n\
                 #[derive(Debug, Clone, Serialize)] struct Point { x: i64 }",
                "Serialize",
                "serde::Serialize",
            ),
            (
                "use serde::Deserialize as Load;\n#[derive(Load)] enum Shape { Dot }",
                "Load",
                "serde::Deserialize",
            ),
            // A `use` in a function's body, as pokedex's `search` names
            // `Deserialize` beside the structs it derives on.
            (
                "fn search() {\n    use serde::Deserialize;\n    \
                 #[derive(Debug, Deserialize)] struct Entry { name: String }\n}",
                "Deserialize",
                "serde::Deserialize",
            ),
            (
                "#[derive(Debug, serde::Deserialize)] struct Point { x: i64 }",
                "serde::Deserialize",
                "serde::Deserialize",
            ),
        ] {
            let (error, text) = derive_error(&engine, source);
            let resolve::Error::ExpansionRequired { items, .. } = &error else {
                panic!("{error:?}");
            };
            let [item] = items.as_ref() else {
                panic!("{items:?}");
            };
            // Only the crate's derive is rustc's to expand; the item's text
            // starts at its attributes.
            assert_eq!(
                &*item.derives,
                [(
                    ImmutableString::from(written),
                    ImmutableString::from(resolved)
                )]
            );
            assert!(item.item.text(source).starts_with("#[derive("), "{source}");
            assert_eq!(text, written);
        }
    }

    #[test]
    fn every_unexpanded_item_is_asked_for_at_once() {
        let source = "use serde::Serialize;\n\
                      #[derive(Serialize)] struct A;\n\
                      #[derive(Debug, Serialize)] enum B { C }";
        let (error, text) = derive_error(&serde(), source);
        let resolve::Error::ExpansionRequired { items, .. } = &error else {
            panic!("{error:?}");
        };
        assert_eq!(items.len(), 2);
        assert_eq!(text, "Serialize");
    }
}
