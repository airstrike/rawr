//! What one classified path adds to its root's facade (#1618).
//!
//! An outcome's contribution is a function of the outcome alone, read with
//! every plan it names: the items and types it declares at its paths, the
//! trait or module it names, the builtin or crate type alias it is, and the
//! variant it re-exports. A plan applies each outcome's contribution in
//! order, so one kept from an earlier plan of the same outcome is the one
//! it would generate again.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{
    builtin_alias, copy, declared, defaults, item, parameters, path, ty, type_definition, Facade,
    Item, ItemKind, Type, TypeAlias, TypeDefinition,
};
use rawr_import_vocabulary::classify::representability::{self, Representability};

/// What one outcome adds to its root's facade, in order.
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Contribution {
    ops: Box<[Op]>,
}

/// Each outcome's contribution one plan applied, by the digest of the
/// outcome with every plan it names in place, each unit of its facades'
/// headers under what it read (`headers`), and each path's sites by what
/// it read (`sites`).
#[derive(Default, Deserialize, Serialize)]
pub struct Contributions {
    #[serde(serialize_with = "entries", deserialize_with = "from_entries")]
    by_digest: BTreeMap<Digest, Kept>,
    headers: super::headers::Kept,
    sites: super::sites::Kept,
    /// How many the plan that gave these generated anew.
    #[serde(skip)]
    fresh: usize,
    /// How many header units and paths' sites the plan wrote anew.
    #[serde(skip)]
    written: Written,
}

/// How many header units and paths' sites a plan wrote, rather than
/// taking an earlier plan's.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Written {
    pub headers: usize,
    pub sites: usize,
}

/// An outcome's digest with its plans in place.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub(crate) struct Digest(#[serde(with = "rawr_import_vocabulary::hex")] [u8; 32]);

/// One outcome's contribution, and the definition its path names, or the
/// path itself when it names none.
#[derive(Clone, Deserialize, Serialize)]
pub(crate) struct Kept {
    contribution: Arc<Contribution>,
    target: Option<rawr_identity::Definition>,
    /// The path, its root alias first, when it names no definition: the
    /// crate its root selects keeps it.
    unnamed: Option<Box<str>>,
    /// Whether the plan that gave it generated it.
    #[serde(skip)]
    fresh: bool,
}

impl Contributions {
    /// The contribution kept for the outcome whose digest is `digest`.
    pub(super) fn get(&self, digest: [u8; 32]) -> Option<&Arc<Contribution>> {
        self.by_digest
            .get(&Digest(digest))
            .map(|kept| &kept.contribution)
    }

    /// Keep `contribution`, of the outcome whose digest is `digest` and
    /// whose path `export` names `target`; `fresh` when this plan generated
    /// it.
    pub(super) fn keep(
        &mut self,
        digest: [u8; 32],
        contribution: Arc<Contribution>,
        export: &rawr_import_vocabulary::api::identity::Export,
        target: Option<rawr_identity::Definition>,
        fresh: bool,
    ) -> Result<(), crate::surface::Error> {
        let unnamed = match target {
            Some(_) => None,
            None => Some(unnamed(export)?),
        };
        self.fresh += usize::from(fresh);
        self.by_digest.insert(
            Digest(digest),
            Kept {
                contribution,
                target,
                unnamed,
                fresh,
            },
        );
        Ok(())
    }

    /// How many the plan that gave these generated anew.
    pub const fn fresh(&self) -> usize {
        self.fresh
    }

    /// Each unit of the plan's headers, under what it read.
    pub(super) const fn headers(&self) -> &super::headers::Kept {
        &self.headers
    }

    /// Each path's sites of the plan.
    pub(super) const fn sites(&self) -> &super::sites::Kept {
        &self.sites
    }

    /// Keep `headers`, the units of the plan's headers, and `sites`, its
    /// paths' sites, of which it wrote `written`.
    pub(super) fn keep_parts(
        &mut self,
        headers: super::headers::Kept,
        sites: super::sites::Kept,
        written: Written,
    ) {
        self.headers = headers;
        self.sites = sites;
        self.written = written;
    }

    /// How many header units and paths' sites the plan that gave these
    /// wrote anew.
    #[cfg_attr(not(test), allow(dead_code))]
    pub const fn written(&self) -> Written {
        self.written
    }

    /// The contributions, header units and sites the plan that gave these
    /// generated or wrote, not yet kept, by their owners: `owner` gives a
    /// contribution's or a site's by what its path belongs to, and
    /// `item_owner` a header unit's by the item whose crate keeps it.
    pub fn fresh_parts<O: Ord>(
        &self,
        mut owner: impl FnMut(Owner<'_>) -> O,
        mut item_owner: impl FnMut(&rawr_import_vocabulary::api::identity::Definition) -> O,
    ) -> BTreeMap<O, Self> {
        let mut parts = BTreeMap::<O, Self>::new();
        for (digest, kept) in self.by_digest.iter().filter(|(_, kept)| kept.fresh) {
            parts
                .entry(owner(kept.owner()))
                .or_default()
                .by_digest
                .insert(*digest, kept.clone());
        }
        for (part, headers) in self.headers.fresh_parts(|unit| item_owner(unit.owner())) {
            parts.entry(part).or_default().headers = headers;
        }
        for (part, sites) in self
            .sites
            .fresh_parts(|target| owner(Owner::Definition(target)))
        {
            parts.entry(part).or_default().sites = sites;
        }
        parts
    }

    /// These contributions with those of `later` beside them: of each
    /// definition's paths, and of each path that names none, `later`'s,
    /// then up to [`CANDIDATES`] in all, as another plan may read an
    /// outcome as an earlier one did.
    pub fn with(self, later: Self) -> Self {
        let Self {
            by_digest: earlier,
            headers,
            sites,
            ..
        } = self;
        let mut per_owner = BTreeMap::<OwnerKey, usize>::new();
        for kept in later.by_digest.values() {
            *per_owner.entry(kept.owner_key()).or_default() += 1;
        }
        let mut by_digest = later.by_digest;
        for (digest, kept) in earlier {
            let count = per_owner.entry(kept.owner_key()).or_default();
            if *count < CANDIDATES && !by_digest.contains_key(&digest) {
                *count += 1;
                by_digest.insert(digest, kept);
            }
        }
        Self {
            by_digest,
            headers: headers.with(&later.headers),
            sites: sites.with(&later.sites),
            fresh: 0,
            written: Written::default(),
        }
    }

    /// The reader of a layer's contributions that keeps those `keep`
    /// takes ([`Read`]).
    pub fn read<F: Fn(Option<&rawr_identity::Definition>, Option<&str>) -> bool>(
        keep: F,
    ) -> Read<F> {
        Read(keep)
    }
}

/// [`Contributions`] as their layer writes them, with only the
/// contributions `keep` takes by what each belongs to, its target or its
/// unnamed path: another's is parsed and dropped at once, never kept, as a
/// layer of a crate's facade holds every graph's that reached it (#2698).
pub struct Read<F>(F);

impl<'de, F: Fn(Option<&rawr_identity::Definition>, Option<&str>) -> bool>
    serde::de::DeserializeSeed<'de> for Read<F>
{
    type Value = Contributions;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_struct("Contributions", &["by_digest", "headers", "sites"], self)
    }
}

impl<'de, F: Fn(Option<&rawr_identity::Definition>, Option<&str>) -> bool> serde::de::Visitor<'de>
    for Read<F>
{
    type Value = Contributions;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a layer's contributions")
    }

    fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut contributions = Contributions::default();
        while let Some(field) = map.next_key::<Box<str>>()? {
            match &*field {
                "by_digest" => {
                    contributions.by_digest = map.next_value_seed(Selected(&self.0))?;
                }
                "headers" => contributions.headers = map.next_value()?,
                "sites" => contributions.sites = map.next_value()?,
                _ => {
                    map.next_value::<serde::de::IgnoredAny>()?;
                }
            }
        }
        Ok(contributions)
    }
}

/// The entries of a layer's `by_digest` that the filter takes.
struct Selected<'f, F>(&'f F);

impl<'de, F: Fn(Option<&rawr_identity::Definition>, Option<&str>) -> bool>
    serde::de::DeserializeSeed<'de> for Selected<'_, F>
{
    type Value = BTreeMap<Digest, Kept>;

    fn deserialize<D: serde::Deserializer<'de>>(
        self,
        deserializer: D,
    ) -> Result<Self::Value, D::Error> {
        deserializer.deserialize_seq(self)
    }
}

impl<'de, F: Fn(Option<&rawr_identity::Definition>, Option<&str>) -> bool> serde::de::Visitor<'de>
    for Selected<'_, F>
{
    type Value = BTreeMap<Digest, Kept>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("a layer's kept contributions")
    }

    fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        let mut kept = BTreeMap::new();
        while let Some((digest, entry)) = seq.next_element::<(Digest, Kept)>()? {
            if (self.0)(entry.target.as_ref(), entry.unnamed.as_deref()) {
                kept.insert(digest, entry);
            }
        }
        Ok(kept)
    }
}

/// What a kept contribution belongs to: the definition its path names, or
/// the path, its root alias first, when it names none.
#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub enum Owner<'k> {
    Definition(&'k rawr_identity::Definition),
    Unnamed(&'k str),
}

impl<'k> Owner<'k> {
    /// The root alias an unnamed path starts at.
    pub fn root(self) -> Option<&'k str> {
        match self {
            Self::Definition(_) => None,
            Self::Unnamed(path) => path.split("::").next(),
        }
    }
}

/// What a kept contribution belongs to, owned, so earlier layers' entries
/// can move into the joined one while it is counted.
#[derive(Clone, Eq, Ord, PartialEq, PartialOrd)]
enum OwnerKey {
    Definition(rawr_identity::Definition),
    Unnamed(Box<str>),
}

impl Kept {
    fn owner_key(&self) -> OwnerKey {
        match &self.target {
            Some(target) => OwnerKey::Definition(*target),
            None => OwnerKey::Unnamed(self.unnamed.clone().unwrap_or_default()),
        }
    }

    fn owner(&self) -> Owner<'_> {
        match &self.target {
            Some(target) => Owner::Definition(target),
            None => Owner::Unnamed(self.unnamed.as_deref().unwrap_or_default()),
        }
    }
}

/// `export`'s path as a kept contribution names it, its root alias first.
pub fn unnamed(
    export: &rawr_import_vocabulary::api::identity::Export,
) -> Result<Box<str>, crate::surface::Error> {
    let mut path = String::new();
    let length = export
        .path()
        .map(|segment| segment.len() + 2)
        .fold(export.root_alias().len(), usize::saturating_add);
    path.try_reserve_exact(length)
        .map_err(|_| crate::surface::Error::Allocation)?;
    path.push_str(export.root_alias());
    for segment in export.path() {
        path.push_str("::");
        path.push_str(segment);
    }
    Ok(path.into_boxed_str())
}

/// A map written as a sequence of its entries, as JSON keys are strings.
fn entries<K: Serialize, V: Serialize, S: serde::Serializer>(
    map: &BTreeMap<K, V>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(map.iter())
}

/// A map read from the sequence of entries [`entries`] writes.
fn from_entries<'de, K, V, D>(deserializer: D) -> Result<BTreeMap<K, V>, D::Error>
where
    K: Deserialize<'de> + Ord,
    V: Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Vec::<(K, V)>::deserialize(deserializer)?
        .into_iter()
        .collect())
}

/// The most contributions an entry keeps of one definition's paths.
const CANDIDATES: usize = 4;

/// One addition to a root's facade.
#[derive(Clone, Deserialize, Serialize)]
enum Op {
    Item(
        #[serde(
            serialize_with = "super::bodies::serialize_item",
            deserialize_with = "super::bodies::deserialize_item"
        )]
        Item,
    ),
    Type(
        #[serde(
            serialize_with = "super::bodies::serialize_type",
            deserialize_with = "super::bodies::deserialize_type"
        )]
        TypeDefinition,
    ),
    /// A trait or module Rawr code names, by its path.
    Trait(Box<str>),
    /// A builtin's alias: its path and the builtin's Rust name.
    Builtin(Box<str>, Box<str>),
    TypeAlias(TypeAlias),
    /// A trait Rawr code names, whose header is written once every type
    /// is in (D604).
    NamedTrait {
        path: Box<str>,
        identity: [u8; 32],
        outputs: Option<representability::signature::Outputs>,
    },
    /// A re-exported variant, named through a path to its enum once every
    /// type is in.
    Variant {
        path: Box<str>,
        identity: [u8; 32],
        variant: Box<str>,
    },
    /// An item of a trait impl another crate writes for the type, held in
    /// that crate's table under the impl's segment, which extends the type
    /// (D1209.2): the writer's stable crate id, the segment, the type's
    /// identity, the type's role in the impl (D1210.2) and the item, at
    /// its path below the segment.
    Moved {
        writer: Box<str>,
        segment: Box<str>,
        extends: [u8; 32],
        role: rawr_import_vocabulary::surface::Role,
        #[serde(
            serialize_with = "super::bodies::serialize_item",
            deserialize_with = "super::bodies::deserialize_item"
        )]
        item: Item,
    },
}

/// An item a trait impl another crate writes adds to that crate's table:
/// the writer's stable crate id, the impl's segment, the type it extends
/// with its role, and the item (`Op::Moved`).
pub(super) type Moved = (Box<str>, super::Extension, Item);

impl Contribution {
    /// What `outcome` adds to its root's facade, its case lists
    /// converted once in `converted`.
    pub(crate) fn of(
        outcome: crate::classify::Outcome<'_>,
        converted: &mut super::converted::Converted,
    ) -> Result<Self, crate::surface::Error> {
        Ok(Self {
            ops: ops(outcome, converted)?.into_boxed_slice(),
        })
    }
}

fn ops(
    outcome: crate::classify::Outcome<'_>,
    converted: &mut super::converted::Converted,
) -> Result<Vec<Op>, crate::surface::Error> {
    let mut ops = Vec::new();
    let named_trait = matches!(
        outcome.representability(),
        Representability::Rejected(reason)
            if reason.kind() == representability::reject::Kind::Trait
    );
    // A module Rawr code names (`use crate::icon;`) is a module to Rawr,
    // as a trait is, so an import that nothing below it uses resolves, as
    // rustc's does (#1436).
    let named_module = matches!(
        outcome.representability(),
        Representability::Rejected(reason)
            if reason.kind() == representability::reject::Kind::Module
    );
    let left_out = !named_trait
        && !named_module
        && matches!(
            outcome.representability(),
            Representability::Excluded(_) | Representability::Rejected(_)
        );
    if left_out {
        return Ok(ops);
    }
    let relative = path(outcome.export().path());
    if named_trait {
        if let Some(definition) = outcome.identity().definition() {
            ops.push(Op::NamedTrait {
                path: copy(&relative)?,
                identity: *definition.as_bytes(),
                outputs: outcome.outputs().cloned(),
            });
        }
        // The methods of the trait's impls for `&str`, each a
        // function whose first input is Rawr's string
        // (`rawr_import_vocabulary::surface::text`).
        for associated in outcome
            .implementations()
            .flat_map(crate::classify::ImplementationOutcome::associated)
            .filter(|associated| {
                rawr_import_vocabulary::surface::text::is_member(associated.representability())
            })
        {
            let path = rawr_import_vocabulary::surface::text::path(&relative, associated.name());
            let Some(mut item) = item(&path, associated, converted)? else {
                continue;
            };
            // A method that borrows the `&str` itself takes the string
            // all the same: the runner lends the borrow.
            if !matches!(
                item.body.kind,
                ItemKind::OwnedMethod | ItemKind::SharedMethod | ItemKind::MutableMethod
            ) {
                continue;
            }
            let body = item.made_mut();
            // One that borrows it mutably may make it another string: it
            // takes the program's string `&mut`, copied in and back out.
            let mutable = matches!(body.kind, ItemKind::MutableMethod);
            body.kind = ItemKind::Function;
            let mut inputs = Vec::new();
            inputs
                .try_reserve_exact(body.signature.inputs.len() + 1)
                .map_err(|_| crate::surface::Error::Allocation)?;
            // The impl's `&str`, as rustc's `<&str as Trait>::
            // method(text)` takes it, apart from a `String` (#706).
            inputs.push(Type::Reference {
                mutable,
                target: Box::new(Type::String),
            });
            inputs.extend(std::mem::take(&mut body.signature.inputs).into_vec());
            body.signature.inputs = inputs.into_boxed_slice();
            ops.push(Op::Item(item));
        }
        // The trait's methods on its object, each a function of the
        // object beside the trait (`rawr_import_vocabulary::surface::object`).
        for associated in outcome
            .implementations()
            .flat_map(crate::classify::ImplementationOutcome::associated)
            .filter(|associated| {
                rawr_import_vocabulary::surface::object::of(associated.representability())
            })
        {
            let path = rawr_import_vocabulary::surface::object::path(&relative, associated.name());
            let Some(mut item) = item(&path, associated, converted)? else {
                continue;
            };
            item.made_mut().kind = ItemKind::Function;
            ops.push(Op::Item(item));
        }
        // The members of the trait's impls for a number, `bool` or
        // `char`, each a function of the scalar beside the trait
        // (`rawr_import_vocabulary::surface::scalar`).
        for associated in outcome
            .implementations()
            .flat_map(crate::classify::ImplementationOutcome::associated)
        {
            let Some(scalar) =
                rawr_import_vocabulary::surface::scalar::of(associated.representability())
            else {
                continue;
            };
            let path =
                rawr_import_vocabulary::surface::scalar::path(&relative, scalar, associated.name());
            let Some(mut item) = item(&path, associated, converted)? else {
                continue;
            };
            item.made_mut().kind = ItemKind::Function;
            ops.push(Op::Item(item));
        }
        // The members a blanket impl's application to slices gives,
        // each a function of the slice's borrow beside the trait
        // (`rawr_import_vocabulary::surface::slice`).
        for associated in outcome
            .implementations()
            .flat_map(crate::classify::ImplementationOutcome::associated)
            .filter(|associated| {
                rawr_import_vocabulary::surface::slice::is_member(associated.representability())
            })
        {
            let path = rawr_import_vocabulary::surface::slice::path(&relative, associated.name());
            let Some(mut item) = item(&path, associated, converted)? else {
                continue;
            };
            item.made_mut().kind = ItemKind::Function;
            ops.push(Op::Item(item));
        }
        // A provided method called on the program's own type is
        // the same function over `Self` in the retained runner
        // facade as it was during demand compilation.
        if let Some(definition) = outcome.identity().definition() {
            for associated in outcome
                .implementations()
                .filter(|implementation| {
                    rawr_import_vocabulary::surface::member::is_members(
                        implementation.identity(),
                        &definition,
                    )
                })
                .flat_map(crate::classify::ImplementationOutcome::associated)
            {
                let path =
                    rawr_import_vocabulary::surface::member::path(&relative, associated.name());
                // The members of the opaque type it gives, as of a
                // function's (`rawr_import_vocabulary::surface::opaque`), as iced's
                // `Widget::explain` gives one whose `boxed` a
                // program calls.
                let owner = rawr_import_vocabulary::surface::opaque::path(&path, 0);
                for member in associated
                    .implementations()
                    .flat_map(crate::classify::ImplementationOutcome::associated)
                {
                    let member_path = format!("{owner}::{}", member.name());
                    if let Some(item) = item(&member_path, member, converted)? {
                        ops.push(Op::Item(item));
                    }
                }
                let Some(mut item) = item(&path, associated, converted)? else {
                    continue;
                };
                item.made_mut().kind = ItemKind::Function;
                ops.push(Op::Item(item));
            }
        }
    }
    if named_trait || named_module {
        ops.push(Op::Trait(relative));
        return Ok(ops);
    }
    // A type alias of a builtin, as iced's `markdown::Uri` is
    // `String`, names the builtin.
    if let Representability::Value(plan) = outcome.representability()
        && plan.parameters().is_empty()
        && let Some(builtin) = builtin_alias(plan.ty())
    {
        ops.push(Op::Builtin(copy(&relative)?, copy(builtin)?));
        return Ok(ops);
    }
    // Any other type alias, as `pub type Result = std::result::Result<
    // (), Error>;`, names its target with its own parameters.
    if let Representability::Value(plan) = outcome.representability() {
        let (Some(defaults), Some(target)) = (
            declared(defaults(plan.parameters()))?,
            declared(ty(plan.ty(), plan.parameters()))?,
        ) else {
            return Ok(ops);
        };
        let alias = TypeAlias {
            path: copy(&relative)?,
            parameters: parameters(plan.parameters())?,
            defaults,
            target,
        };
        ops.push(Op::TypeAlias(alias));
        // An alias that passes its parameters on to a type has that
        // type's members (`classify`), as `widget::Text::new`: those its
        // type's own crate writes, as another crate's impl lives in that
        // crate's table (D1209.1).
        for associated in outcome
            .implementations()
            .filter(|implementation| implementation.writer().is_none())
            .flat_map(crate::classify::ImplementationOutcome::associated)
        {
            let associated_path = format!("{relative}::{}", associated.name());
            if let Some(item) = item(&associated_path, associated, converted)?.filter(|item| {
                matches!(
                    item.body.kind,
                    ItemKind::AssociatedFunction | ItemKind::AssociatedConstant
                )
            }) {
                ops.push(Op::Item(item));
            }
        }
        return Ok(ops);
    }
    // A re-exported variant, as `pub use Alignment::Center;`, is its
    // enum's variant.
    if let Some(variant) = outcome.variant() {
        if let Some(definition) = outcome.identity().definition() {
            ops.push(Op::Variant {
                path: relative,
                identity: *definition.as_bytes(),
                variant: copy(variant)?,
            });
        }
        return Ok(ops);
    }
    if let Some(ty) = type_definition(&relative, outcome)? {
        ops.push(Op::Type(ty));
    }
    if let Some(item) = item(&relative, outcome, converted)? {
        ops.push(Op::Item(item));
    }
    // The names of the type's associated items so far, by which an
    // opaque type a method gives is apart from its namesakes'.
    let mut seen = Vec::new();
    for implementation in outcome.implementations() {
        // A trait impl another crate writes lives in that crate's table,
        // under its own segment, never at the type's path (D1209.1-2).
        if let Some(writer) = implementation.writer() {
            moved(outcome, implementation, writer, converted, &mut ops)?;
            continue;
        }
        for associated in implementation.associated() {
            own_member(
                outcome, associated, &relative, &mut seen, converted, &mut ops,
            )?;
        }
    }
    Ok(ops)
}

/// The items of `implementation`, a trait impl `writer` writes for
/// `outcome`'s type, at the impl's own segment of that crate's table,
/// which extends the type (D1209.2).
fn moved(
    outcome: crate::classify::Outcome<'_>,
    implementation: crate::classify::ImplementationOutcome<'_>,
    writer: &str,
    converted: &mut super::converted::Converted,
    ops: &mut Vec<Op>,
) -> Result<(), crate::surface::Error> {
    let Some(extends) = outcome.identity().definition() else {
        return Ok(());
    };
    let extends = *extends.as_bytes();
    let segment = segment(
        implementation.identity().as_bytes(),
        &extends,
        implementation.role(),
    );
    for associated in implementation.associated() {
        if !extends_type(associated, &extends) {
            continue;
        }
        let path = format!("{segment}::{}", associated.name());
        if let Some(item) = item(&path, associated, converted)? {
            ops.try_reserve(1)
                .map_err(|_| crate::surface::Error::Allocation)?;
            ops.push(Op::Moved {
                writer: copy(writer)?,
                segment: copy(&segment)?,
                extends,
                role: implementation.role(),
                item,
            });
        }
    }
    Ok(())
}

/// Whether `associated`, an item of an impl relevant to the type
/// `extends`, is that type's: an impl that fixes some of its type's
/// arguments is relevant to each type it names, and only the type it is
/// for extends (D1209.2).
pub(crate) fn extends_type(associated: crate::classify::Outcome<'_>, extends: &[u8; 32]) -> bool {
    !matches!(
        associated.representability(),
        Representability::Invocation(plan)
            if matches!(
                plan.signature().instance(),
                Some(representability::convert::Type::Nominal { definition, .. })
                    if definition.as_bytes() != extends
            )
    )
}

/// The segment a table holds an impl's items under, which extends the
/// type `extends` in the role `role` (D1209.2). An impl's items for its
/// self type are held once, under a segment keyed by the impl alone
/// (D1210.2). Those for a type its trait's arguments name are keyed by
/// the type too, as long as such filings hold items and not references
/// to the impl's one home.
#[must_use]
pub fn segment(
    implementation: &[u8; 32],
    extends: &[u8; 32],
    role: rawr_import_vocabulary::surface::Role,
) -> String {
    use std::fmt::Write as _;
    let mut segment = String::from(SEGMENT);
    let (bytes, argument) = match role {
        rawr_import_vocabulary::surface::Role::SelfType => (&implementation[..16], &[][..]),
        rawr_import_vocabulary::surface::Role::Argument => (&implementation[..12], &extends[..4]),
    };
    for byte in bytes.iter().chain(argument) {
        let _ = write!(segment, "{byte:02x}");
    }
    segment
}

/// The start of an impl's segment in its writing crate's table.
pub const SEGMENT: &str = "__rawr_impl_";

/// One member of the type's own impls, at `relative`, and the members of
/// the opaque type it gives: `seen` holds the names of the type's
/// associated items so far.
fn own_member<'c>(
    outcome: crate::classify::Outcome<'c>,
    associated: crate::classify::Outcome<'c>,
    relative: &str,
    seen: &mut Vec<&'c str>,
    converted: &mut super::converted::Converted,
    ops: &mut Vec<Op>,
) -> Result<(), crate::surface::Error> {
    let sibling = seen
        .iter()
        .filter(|name| **name == associated.name())
        .count();
    seen.try_reserve(1)
        .map_err(|_| crate::surface::Error::Allocation)?;
    seen.push(associated.name());
    // An impl that fixes some of its type's arguments is
    // relevant to each type it names: iced's `impl TextEditor<
    // 'a, PlainText, ..>` is `TextEditor`'s, not `PlainText`'s.
    if let Representability::Invocation(plan) = associated.representability()
        && let Some(representability::convert::Type::Nominal { definition, .. }) =
            plan.signature().instance()
        && outcome.identity().definition() != Some(*definition)
    {
        return Ok(());
    }
    // A function's members are those of the opaque type it
    // gives (`rawr_import_vocabulary::surface::opaque`).
    let owner = if matches!(
        outcome.representability(),
        Representability::Function(_)
            | Representability::FunctionItem(_)
            | Representability::Invocation(_)
    ) {
        rawr_import_vocabulary::surface::opaque::path(relative, 0)
    } else {
        relative.to_string()
    };
    let associated_path = format!("{owner}::{}", associated.name());
    if let Some(item) = item(&associated_path, associated, converted)? {
        ops.push(Op::Item(item));
    }
    // The members of the opaque type an inherent method gives,
    // in its owner's module, as Rawr declares them, each impl's
    // apart (`opaque::inherent_owner`).
    let opaque = rawr_import_vocabulary::surface::opaque::path(
        &rawr_import_vocabulary::surface::opaque::inherent_owner(
            &owner,
            associated.name(),
            sibling,
        ),
        0,
    );
    for member in associated
        .implementations()
        .flat_map(crate::classify::ImplementationOutcome::associated)
    {
        let member_path = format!("{opaque}::{}", member.name());
        if let Some(item) = item(&member_path, member, converted)? {
            ops.push(Op::Item(item));
        }
    }
    Ok(())
}

/// One root's facade while each outcome's contribution is applied: lists
/// that grow, sealed once every outcome is in.
pub(super) struct Building {
    pub(super) root: Box<str>,
    types: Vec<TypeDefinition>,
    items: Vec<Item>,
    traits: Vec<Box<str>>,
    builtins: Vec<(Box<str>, Box<str>)>,
    type_aliases: Vec<TypeAlias>,
    extensions: Vec<super::Extension>,
    /// The paths of the items held under the extensions' segments.
    extended: std::collections::HashSet<Box<str>>,
    /// The types declared at a path into a crate another table holds
    /// (`Facade::foreign`).
    foreign: std::collections::BTreeSet<[u8; 32]>,
    /// The types of a crate no table holds (`Facade::shared`).
    shared: std::collections::BTreeSet<[u8; 32]>,
}

/// A re-exported variant: its root, its path, its enum and its name.
pub(super) type Variant = (Box<str>, Box<str>, [u8; 32], Box<str>);

/// A trait Rawr code names: its root, its path, its identity and its
/// methods' opaque outputs.
pub(super) type NamedTrait = (
    Box<str>,
    Box<str>,
    [u8; 32],
    Option<representability::signature::Outputs>,
);

impl Building {
    pub(super) fn new(root: Box<str>) -> Self {
        Self {
            root,
            types: Vec::new(),
            items: Vec::new(),
            traits: Vec::new(),
            builtins: Vec::new(),
            type_aliases: Vec::new(),
            extensions: Vec::new(),
            extended: std::collections::HashSet::new(),
            foreign: std::collections::BTreeSet::new(),
            shared: std::collections::BTreeSet::new(),
        }
    }

    /// Mark the types `contribution` declares as declared at a path into a
    /// crate another table holds, as a crate's `pub use other::Thing;`
    /// declares `Thing` (`Facade::foreign`).
    pub(super) fn foreign(&mut self, contribution: &Contribution) {
        for op in &contribution.ops {
            if let Op::Type(ty) = op {
                self.foreign.insert(ty.body.identity);
            }
        }
    }

    /// Mark the types `contribution` declares as those of a crate no table
    /// holds, the sysroot's (`Facade::shared`).
    pub(super) fn shared(&mut self, contribution: &Contribution) {
        for op in &contribution.ops {
            if let Op::Type(ty) = op {
                self.shared.insert(ty.body.identity);
            }
        }
    }

    /// Hold `item`, of a trait impl this root's crate writes, under the
    /// impl's segment, which extends a type in a role (`extension`,
    /// D1209.2, D1210.2): once, whatever paths read the type.
    pub(super) fn extend(
        &mut self,
        extension: super::Extension,
        item: Item,
    ) -> Result<(), crate::surface::Error> {
        let allocation = |_| crate::surface::Error::Allocation;
        if self.extended.contains(&item.path) {
            return Ok(());
        }
        self.extended.try_reserve(1).map_err(allocation)?;
        self.extended.insert(item.path.clone());
        if let Err(position) = self
            .extensions
            .binary_search_by(|(held, ..)| held.cmp(&extension.0))
        {
            self.extensions.try_reserve(1).map_err(allocation)?;
            self.extensions.insert(position, extension);
        }
        self.items.try_reserve(1).map_err(allocation)?;
        self.items.push(item);
        Ok(())
    }

    /// Apply `contribution`, an outcome's of this root: a trait, builtin or
    /// type alias already in keeps its place.
    pub(super) fn apply(
        &mut self,
        contribution: &Contribution,
        variants: &mut Vec<Variant>,
        named_traits: &mut Vec<NamedTrait>,
        moved: &mut Vec<Moved>,
    ) -> Result<(), crate::surface::Error> {
        let allocation = |_| crate::surface::Error::Allocation;
        for op in &contribution.ops {
            match op {
                Op::Item(item) => {
                    self.items.try_reserve(1).map_err(allocation)?;
                    self.items.push(item.clone());
                }
                Op::Type(ty) => {
                    self.types.try_reserve(1).map_err(allocation)?;
                    self.types.push(ty.clone());
                }
                Op::Trait(path) => {
                    if let Err(position) = self.traits.binary_search(path) {
                        self.traits.try_reserve(1).map_err(allocation)?;
                        self.traits.insert(position, path.clone());
                    }
                }
                Op::Builtin(path, builtin) => {
                    if let Err(position) = self
                        .builtins
                        .binary_search_by(|(known, _)| known.as_ref().cmp(path.as_ref()))
                    {
                        self.builtins.try_reserve(1).map_err(allocation)?;
                        self.builtins
                            .insert(position, (path.clone(), builtin.clone()));
                    }
                }
                Op::TypeAlias(alias) => {
                    if let Err(position) = self
                        .type_aliases
                        .binary_search_by(|known| known.path.as_ref().cmp(alias.path.as_ref()))
                    {
                        self.type_aliases.try_reserve(1).map_err(allocation)?;
                        self.type_aliases.insert(position, alias.clone());
                    }
                }
                Op::NamedTrait {
                    path,
                    identity,
                    outputs,
                } => {
                    named_traits.try_reserve(1).map_err(allocation)?;
                    named_traits.push((
                        copy(&self.root)?,
                        path.clone(),
                        *identity,
                        outputs.clone(),
                    ));
                }
                Op::Variant {
                    path,
                    identity,
                    variant,
                } => {
                    variants.try_reserve(1).map_err(allocation)?;
                    variants.push((copy(&self.root)?, path.clone(), *identity, variant.clone()));
                }
                Op::Moved {
                    writer,
                    segment,
                    extends,
                    role,
                    item,
                } => {
                    moved.try_reserve(1).map_err(allocation)?;
                    moved.push((
                        writer.clone(),
                        (segment.clone(), *extends, *role),
                        item.clone(),
                    ));
                }
            }
        }
        Ok(())
    }

    /// The facade every outcome's contribution built.
    pub(super) fn into_facade(self) -> Facade {
        Facade {
            root: self.root,
            types: self.types.into_boxed_slice(),
            items: self.items.into_boxed_slice(),
            traits: self.traits.into_boxed_slice(),
            builtins: self.builtins.into_boxed_slice(),
            variants: Box::default(),
            type_aliases: self.type_aliases.into_boxed_slice(),
            macros: Box::default(),
            derives: Box::default(),
            trait_headers: Box::default(),
            impls: Box::default(),
            std_reexports: Box::default(),
            reexports: Box::default(),
            extensions: self.extensions.into_boxed_slice(),
            foreign: self.foreign.into_iter().collect(),
            shared: self.shared.into_iter().collect(),
            package: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::classify::Policy;

    /// A plan of a graph that names more paths than one before it, as a
    /// later demand round's does, takes each path the other plan had from
    /// its contribution, generates only the new ones, and is the plan of
    /// the grown graph alone.
    #[test]
    fn a_grown_graphs_plan_generates_only_its_new_paths_to_the_same_bytes() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let mut written = super::Written::default();
        for fixture in [
            crate::test_fixture::iced_profile(),
            crate::test_fixture::graph(),
            crate::test_fixture::native_shapes(),
            crate::test_fixture::opaque_left_out_functions(),
        ] {
            let exports = fixture.exports().len();
            let full = crate::test_fixture::with_exports(&fixture, |_| true);
            let contract = full
                .classify(&Policy::standard(), &limits)
                .expect("the grown graph classifies");
            let alone = super::super::Plan::encode(&contract).expect("the grown plan encodes");
            let resolved = contract
                .resolved()
                .expect("the grown graph's outcomes digest");
            // A plan of the same graph from its own takes every header
            // unit and every path's sites (#2222).
            let (_, own) = super::super::Plan::encode_outcomes(
                contract.raw_graph(),
                contract.outcomes(),
                Some((&[], &resolved)),
            )
            .expect("the grown plan encodes");
            let own = own.expect("a plan asked to keep its contributions keeps them");
            written.headers += own.written().headers;
            written.sites += own.written().sites;
            let (again, taken) = super::super::Plan::encode_outcomes(
                contract.raw_graph(),
                contract.outcomes(),
                Some((&[&own], &resolved)),
            )
            .expect("the grown plan encodes from its own");
            assert_eq!(alone, again);
            let taken = taken.expect("a plan asked to keep its contributions keeps them");
            assert_eq!(taken.fresh(), 0);
            assert_eq!(taken.written(), super::Written::default());
            for dropped in 0..exports {
                let smaller = crate::test_fixture::with_exports(&fixture, |index| index != dropped)
                    .classify(&Policy::standard(), &limits)
                    .expect("the smaller graph classifies");
                let smaller_resolved = smaller
                    .resolved()
                    .expect("the smaller graph's outcomes digest");
                let (_, kept) = super::super::Plan::encode_outcomes(
                    smaller.raw_graph(),
                    smaller.outcomes(),
                    Some((&[], &smaller_resolved)),
                )
                .expect("the smaller plan encodes");
                let kept = kept.expect("a plan asked to keep its contributions keeps them");
                let (grown, generated) = super::super::Plan::encode_outcomes(
                    contract.raw_graph(),
                    contract.outcomes(),
                    Some((&[&kept], &resolved)),
                )
                .expect("the grown plan encodes from the smaller plan's contributions");
                assert_eq!(alone, grown, "export {dropped} dropped");
                let generated =
                    generated.expect("a plan asked to keep its contributions keeps them");
                assert!(
                    generated.fresh() < exports || exports == 1,
                    "the paths both plans name are taken: {} of {exports}",
                    generated.fresh()
                );
                assert!(
                    generated.written().sites <= 1,
                    "only the new path's sites are written: {:?}",
                    generated.written()
                );
            }
        }
        assert!(
            written.headers > 0 && written.sites > 0,
            "the fixtures have headers and sites: {written:?}"
        );
    }

    /// A layer of a crate's facade keeps every graph's contributions that
    /// reached it, and a read for one graph keeps only those of its own
    /// items, by the definition each path reaches or the path that reaches
    /// none; joined with a later layer, the later's come first, each moved
    /// in, up to [`super::CANDIDATES`] per owner (#2698).
    #[test]
    fn a_layer_read_for_a_graph_keeps_its_own_contributions_alone() {
        use serde::de::DeserializeSeed as _;
        let definition = |byte: u8| -> rawr_identity::Definition {
            serde_json::from_str(&format!("\"{}\"", format!("{byte:02x}").repeat(32)))
                .expect("a definition reads from its hex")
        };
        let kept = |target: Option<u8>, unnamed: Option<&str>, _: usize| super::Kept {
            contribution: std::sync::Arc::new(super::Contribution {
                ops: Box::default(),
            }),
            target: target.map(definition),
            unnamed: unnamed.map(Box::from),
            fresh: false,
        };
        let mut layer = super::Contributions::default();
        layer
            .by_digest
            .insert(super::Digest([1; 32]), kept(Some(1), None, 1));
        layer
            .by_digest
            .insert(super::Digest([2; 32]), kept(Some(2), None, 2));
        layer
            .by_digest
            .insert(super::Digest([3; 32]), kept(None, Some("ours::path"), 3));
        layer
            .by_digest
            .insert(super::Digest([4; 32]), kept(None, Some("theirs::path"), 4));
        let text = serde_json::to_string(&layer).expect("the layer writes");
        let ours = definition(1);
        let read = super::Read(
            |target: Option<&rawr_identity::Definition>, unnamed: Option<&str>| {
                target == Some(&ours) || unnamed == Some("ours::path")
            },
        )
        .deserialize(&mut serde_json::Deserializer::from_str(&text))
        .expect("the layer reads");
        assert_eq!(
            read.by_digest.keys().copied().collect::<Vec<_>>(),
            [super::Digest([1; 32]), super::Digest([3; 32])]
        );
        {
            let mut later = super::Contributions::default();
            later
                .by_digest
                .insert(super::Digest([9; 32]), kept(Some(1), None, 9));
            let joined = read.with(later);
            assert_eq!(
                joined.by_digest.keys().copied().collect::<Vec<_>>(),
                [
                    super::Digest([1; 32]),
                    super::Digest([3; 32]),
                    super::Digest([9; 32])
                ]
            );
        }
    }

    /// An impl's segment for its self type is keyed by the impl alone, so
    /// one impl is held once whatever type reads it; a segment for a type
    /// its trait's arguments name stays apart from it (D1210.2).
    #[test]
    fn an_impls_segment_for_its_self_type_is_keyed_by_the_impl_alone() {
        use rawr_import_vocabulary::surface::Role;
        let implementation = [0xab; 32];
        let slot = super::segment(&implementation, &[0x01; 32], Role::SelfType);
        assert_eq!(
            slot,
            super::segment(&implementation, &[0x02; 32], Role::SelfType)
        );
        assert_eq!(slot, format!("{}{}", super::SEGMENT, "ab".repeat(16)));
        let pill = super::segment(&implementation, &[0x01; 32], Role::Argument);
        assert_ne!(slot, pill);
        assert_ne!(
            pill,
            super::segment(&implementation, &[0x02; 32], Role::Argument)
        );
    }
}
