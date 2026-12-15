//! Bounded native inventory metadata projected from checked generation inputs.
//!
//! This is not executable authority. A caller must separately own the admitted
//! live generation whose exact carrier supplies this inventory.

use std::fmt;
use std::io::{self, Write};

use serde::ser::SerializeSeq as _;
use serde::{Serialize, Serializer};
use sha2::{Digest as _, Sha256};

use crate::surface::adapter;
use rawr_import_vocabulary::classify::representability::convert;
use rawr_import_vocabulary::surface::identity;

const VERSION: u32 = 6;

/// Borrowed compiler facts for one use, without diagnostic source locations.
/// A selector that names its item is the use's identity: the path, which
/// differs between the compiler's facade path and the generator's export
/// for an item of a dependency crate (`iced_widget::Column` and
/// `iced::__rawr_crate_iced_widget_..::Column`), is compared only for a
/// selector that names no item.
#[derive(Clone, Copy)]
pub struct Use<'a, P = &'a str> {
    /// Canonical imported path, including the imported root.
    pub path: P,
    /// The definition of the type a use of its structure or declaration
    /// names, by which a row is found, whatever path reached the type: a
    /// re-export's, as iced_widget's `core::mouse::Interaction`, finds the
    /// row iced_core's own path holds (#2810). `None` for a use that names
    /// an item, or a type with no definition, which its path tells apart.
    pub definition: Option<&'a [u8; 32]>,
    /// Exact selected operation or structural member.
    pub selector: &'a rawr_identity::Selector,
    /// Exact support-only operation site, when this is an endpoint.
    pub endpoint: Option<&'a [u8; 32]>,
    /// Ordered concrete substitutions inferred by executable lowering.
    pub types: &'a [convert::Type],
    /// Its const parameters' values, in declared order, as an array's
    /// length gives `N` (#1536).
    pub constants: &'a [convert::Constant],
    /// The script functions that fill its callable parameters (D594): two
    /// uses that differ only in them are two instances, as two Rust
    /// function items are two types.
    pub slots: &'a [rawr_import_vocabulary::surface::instance::Slot],
    /// The script's impls that cross with its script types (D594): a save
    /// that changes one's shape, as a function it adds or a signature it
    /// changes, needs a runner that writes the new shape (#326).
    pub impls: &'a [rawr_import_vocabulary::surface::instance::ScriptImpl],
}

/// Borrowed exact static function operand at one formal position, its path
/// compared as a [`Use`]'s is.
#[derive(Clone, Copy)]
pub struct Function<'a, P = &'a str> {
    /// Position in the original native signature, including static operands.
    pub position: u32,
    /// Canonical imported function path.
    pub path: P,
    /// Exact imported function selector.
    pub selector: &'a rawr_identity::Selector,
}

/// Borrowed script mapper identity at one original formal position.
#[derive(Clone, Copy, Serialize)]
pub struct Mapper<'a> {
    /// Position in the original native signature.
    pub position: u32,
    /// Compiler-derived mapper identity, without its diagnostic range.
    pub seal: &'a [u8; 16],
}

/// One exact metadata match tied to its carrier, not to a live process.
pub struct Matched<'a> {
    carrier: &'a super::Carrier,
    binding: Binding<'a>,
    digest: [u8; 32],
}

/// Exact generated profile endpoint metadata, borrowed from the carrier.
#[derive(Clone, Copy)]
pub struct Endpoint<'a> {
    profile: &'a [u8; 32],
    selector: &'a [u8; 32],
    site: &'a [u8; 32],
    projection: &'a [u8; 32],
    linked: &'a [u8; 32],
}

enum Binding<'a> {
    Adapter(&'a super::Entry),
    Endpoint(Endpoint<'a>),
}

pub struct Inventory {
    bytes: Box<[u8]>,
    rows: usize,
    digest: [u8; 32],
    /// Each row by its facts, read once when the inventory is kept, so a
    /// use finds the rows it matches by one search (#1604). `None` when
    /// the inventory doesn't read, which covers no use.
    index: Option<Box<[Row]>>,
}

/// One inventory row: where its facts lie in the inventory's bytes, and
/// what it binds.
struct Row {
    facts: std::ops::Range<usize>,
    binding: Bound,
}

/// What one inventory row binds.
#[derive(Clone, Copy)]
enum Bound {
    /// A generated adapter, by its index among the carrier's entries.
    Adapter(usize),
    /// A profile endpoint, by where its digests begin in the inventory.
    Endpoint(usize),
}

#[derive(Serialize)]
#[serde(bound(serialize = "U: Serialize, Sequence<F>: Serialize, Sequence<M>: Serialize"))]
struct Facts<U, F, M> {
    used: U,
    functions: Sequence<F>,
    mappers: Sequence<M>,
}

struct Sequence<I>(I);

#[derive(Clone, Copy)]
enum Path<'a> {
    Native(&'a adapter::Plan),
    Endpoint(&'a crate::profile::contract::OperationEndpoint),
}

struct Projection<'a> {
    demand: &'a [crate::surface::Entry],
    plans: &'a [adapter::Plan],
    entries: &'a [super::Entry],
    profile: &'a crate::profile::Proof,
}

struct Selected<'a> {
    identity: &'a identity::Identity,
    plan: &'a adapter::Plan,
    functions: &'a [adapter::FunctionItem],
}

struct Measured {
    bytes: usize,
    limit: usize,
    overflow: Option<usize>,
}

impl<I> Serialize for Sequence<I>
where
    I: Clone + ExactSizeIterator,
    I::Item: Serialize,
{
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut sequence = serializer.serialize_seq(Some(self.0.len()))?;
        for item in self.0.clone() {
            sequence.serialize_element(&item)?;
        }
        sequence.end()
    }
}

impl<P: Serialize> Serialize for Use<'_, P> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let mut fields = serializer.serialize_struct("Use", 8)?;
        let unnamed = unnamed(self.selector);
        let definition = self.definition.filter(|_| unnamed).map(|definition| {
            definition
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        });
        fields.serialize_field(
            "path",
            &unnamed
                .then_some(&self.path)
                .filter(|_| definition.is_none()),
        )?;
        fields.serialize_field("definition", &definition)?;
        fields.serialize_field("selector", self.selector)?;
        fields.serialize_field("endpoint", &self.endpoint)?;
        fields.serialize_field("types", &Classed(self.types))?;
        fields.serialize_field("constants", self.constants)?;
        fields.serialize_field("slots", self.slots)?;
        fields.serialize_field("impls", self.impls)?;
        fields.end()
    }
}

/// Types as coverage keys them: each program type the runner holds by its
/// proxy as the runner's one class (D1125.1), so an entry built at one
/// program type answers a use at another.
struct Classed<'a>(&'a [convert::Type]);

impl Serialize for Classed<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if !self.0.iter().any(names_class) {
            return self.0.serialize(serializer);
        }
        self.0
            .iter()
            .map(classed)
            .collect::<Vec<_>>()
            .serialize(serializer)
    }
}

/// Whether `ty` names a program type the runner holds as its class.
fn names_class(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Script {
            holder, arguments, ..
        } => holder.is_proxy() || arguments.iter().any(names_class),
        convert::Type::Nominal { arguments, .. } | convert::Type::Tuple(arguments) => {
            arguments.iter().any(names_class)
        }
        convert::Type::Option(element)
        | convert::Type::Range(element)
        | convert::Type::Borrowed { ty: element, .. }
        | convert::Type::Sequence { element, .. }
        | convert::Type::ConstArray { element, .. }
        | convert::Type::ProfileMessage {
            payload: element, ..
        }
        | convert::Type::Projection { base: element, .. } => names_class(element),
        convert::Type::Result(ok, err)
        | convert::Type::FunctionItem {
            input: ok,
            output: err,
        } => names_class(ok) || names_class(err),
        // A trait object's types are its own key (`crossing::Object`).
        convert::Type::Object(_)
        | convert::Type::Unit
        | convert::Type::Never
        | convert::Type::Builtin(_)
        | convert::Type::Parameter(_)
        | convert::Type::Constant(_)
        | convert::Type::Inferred => false,
    }
}

/// `ty` with each program type the runner holds as its class written as
/// the class: a script type of no path and no arguments.
fn classed(ty: &convert::Type) -> convert::Type {
    let all = |types: &[convert::Type]| types.iter().map(classed).collect();
    let boxed = |ty: &convert::Type| Box::new(classed(ty));
    match ty {
        convert::Type::Script {
            holder: convert::Holder::Proxy,
            ..
        } => convert::Type::Script {
            path: Box::default(),
            arguments: Box::default(),
            holder: convert::Holder::Proxy,
        },
        convert::Type::Script {
            path,
            arguments,
            holder,
        } => convert::Type::Script {
            path: path.clone(),
            arguments: all(arguments),
            holder: holder.clone(),
        },
        convert::Type::Nominal {
            definition,
            arguments,
        } => convert::Type::Nominal {
            definition: *definition,
            arguments: all(arguments),
        },
        convert::Type::Tuple(members) => convert::Type::Tuple(all(members)),
        convert::Type::Option(element) => convert::Type::Option(boxed(element)),
        convert::Type::Range(element) => convert::Type::Range(boxed(element)),
        convert::Type::Borrowed { mutable, ty } => convert::Type::Borrowed {
            mutable: *mutable,
            ty: boxed(ty),
        },
        convert::Type::Sequence {
            element,
            owned,
            length,
        } => convert::Type::Sequence {
            element: boxed(element),
            owned: *owned,
            length: *length,
        },
        convert::Type::ConstArray { element, parameter } => convert::Type::ConstArray {
            element: boxed(element),
            parameter: *parameter,
        },
        convert::Type::ProfileMessage { mapper, payload } => convert::Type::ProfileMessage {
            mapper: *mapper,
            payload: boxed(payload),
        },
        convert::Type::Result(ok, err) => convert::Type::Result(boxed(ok), boxed(err)),
        convert::Type::FunctionItem { input, output } => convert::Type::FunctionItem {
            input: boxed(input),
            output: boxed(output),
        },
        ty => ty.clone(),
    }
}

impl<P: Serialize> Serialize for Function<'_, P> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeStruct as _;
        let mut fields = serializer.serialize_struct("Function", 3)?;
        fields.serialize_field("position", &self.position)?;
        fields.serialize_field("path", &unnamed(self.selector).then_some(&self.path))?;
        fields.serialize_field("selector", self.selector)?;
        fields.end()
    }
}

/// The crate a hidden crate segment names (`segment::named`).
fn hidden_crate(segment: &str) -> Option<&str> {
    rawr_import_vocabulary::api::segment::named(segment).map(|named| named.name)
}

/// Whether `selector` names no item, so that a use's path tells it apart.
fn unnamed(selector: &rawr_identity::Selector) -> bool {
    !matches!(
        selector,
        rawr_identity::Selector::Function { .. }
            | rawr_identity::Selector::Constant { .. }
            | rawr_identity::Selector::Method { .. }
            | rawr_identity::Selector::AssociatedFunction { .. }
            | rawr_identity::Selector::AssociatedConstant { .. }
    )
}

impl Serialize for Path<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl fmt::Display for Path<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Native(plan) => {
                // An item of a dependency crate is named from that crate's
                // root, as the compiler names it:
                // `iced::__rawr_crate_iced_widget_<id>::Column` is
                // `iced_widget::Column`.
                let mut segments = plan.export().path().peekable();
                match segments.peek().copied().and_then(hidden_crate) {
                    Some(name) => {
                        formatter.write_str(name)?;
                        segments.next();
                    }
                    None => formatter.write_str(plan.export().root_alias())?,
                }
                for segment in segments {
                    write!(formatter, "::{segment}")?;
                }
                if matches!(
                    plan.operation(),
                    adapter::Operation::Method { .. }
                        | adapter::Operation::Function {
                            associated: true,
                            ..
                        }
                        | adapter::Operation::Constant {
                            associated: true,
                            ..
                        }
                ) {
                    write!(formatter, "::{}", plan.name())?;
                }
                Ok(())
            }
            Self::Endpoint(endpoint) => {
                write!(
                    formatter,
                    "{}::{}",
                    endpoint.site().root(),
                    endpoint.site().path()
                )
            }
        }
    }
}

impl Inventory {
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn empty() -> Self {
        Self::covering(&[])
    }

    /// An inventory whose rows are `covered`: each use, which passes no
    /// static function and no mapper, bound to the adapter at its index
    /// among the carrier's entries. Its facts are written as [`cover`]
    /// writes a use's, so that use finds its row.
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) fn covering(covered: &[(usize, Use<'_>)]) -> Self {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&VERSION.to_le_bytes());
        bytes.extend_from_slice(&(covered.len() as u64).to_le_bytes());
        for (index, used) in covered {
            let facts = serde_json::to_vec(&Facts {
                used: *used,
                functions: Sequence(std::iter::empty::<Function<'_>>()),
                mappers: Sequence(std::iter::empty::<Mapper<'_>>()),
            })
            .expect("a use's facts serialize");
            bytes.extend_from_slice(&(*index as u64).to_le_bytes());
            bytes.extend_from_slice(&(facts.len() as u64).to_le_bytes());
            bytes.extend_from_slice(&facts);
        }
        bytes.extend_from_slice(&0_u64.to_le_bytes());
        Self::retain(bytes.into_boxed_slice(), covered.len())
    }

    /// Project the resident inventory. `retained_target` is an accounting
    /// target (the generation's JSON target): crossing it is recorded on the
    /// caller's bridge `account` and the projection continues. The
    /// encoded inventory is physically bounded by the IPC diagnostic frame,
    /// `protocol::DIAGNOSTIC_BYTES`, which still refuses.
    pub fn project<B>(
        request: &mut crate::surface::Request<B>,
        entries: &[super::Entry],
        profile: &crate::profile::Proof,
    ) -> Result<Self, crate::surface::Error> {
        let projection = Projection {
            demand: &request.entries,
            plans: &request.plans,
            entries,
            profile,
        };
        let (item_limit, _) = request.allocation.limits();
        let mut measured = Measured {
            bytes: 0,
            limit: crate::protocol::DIAGNOSTIC_BYTES,
            overflow: None,
        };
        let result = projection.write(&mut measured);
        if let Some(actual) = measured.overflow {
            return Err(crate::surface::Error::Limit {
                resource: "resident inventory bytes",
                limit: measured.limit,
                actual,
            });
        }
        let rows = result?;
        let items = rows.checked_add(1).ok_or(crate::surface::Error::Limit {
            resource: "resident inventory items",
            limit: item_limit,
            actual: usize::MAX,
        })?;
        request.allocation.retain_checked(
            Some(items),
            measured.bytes.checked_add(std::mem::size_of::<Self>()),
        )?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(measured.bytes)
            .map_err(|_| crate::surface::Error::Allocation)?;
        if projection.write(&mut bytes)? != rows || bytes.len() != measured.bytes {
            return Err(crate::surface::Error::Encoding);
        }
        Ok(Self::retain(bytes.into_boxed_slice(), rows))
    }

    /// Decode a carried inventory. The encoded inventory is physically bound
    /// by the IPC diagnostic frame, `protocol::DIAGNOSTIC_BYTES`, and its
    /// counts by checked arithmetic; both refuse. The standard item and JSON
    /// targets are accounting: the producer never refused on them, so a
    /// carrier above them is recorded on a runner account, never rejected.
    pub(crate) fn decode(bytes: &[u8], entries: &[super::Entry]) -> Result<Self, super::Error> {
        if bytes.len() > crate::protocol::DIAGNOSTIC_BYTES {
            return Err(super::Error::Carrier);
        }
        let rows = scan(bytes, entries)?;
        let mut retained = Vec::new();
        retained
            .try_reserve_exact(bytes.len())
            .map_err(|_| super::Error::Carrier)?;
        retained.extend_from_slice(bytes);
        Ok(Self::retain(retained.into_boxed_slice(), rows))
    }

    fn retain(bytes: Box<[u8]>, rows: usize) -> Self {
        let mut digest = Sha256::new();
        digest.update(b"rawr.import.native-inventory/v1");
        digest.update(&bytes);
        let index = index(&bytes);
        Self {
            bytes,
            rows,
            digest: digest.finalize().into(),
            index,
        }
    }

    /// The rows whose facts are exactly `facts`, in inventory order: every
    /// adapter before every endpoint. `None` when the inventory doesn't
    /// read.
    fn rows<'a>(&'a self, facts: &'a [u8]) -> Option<impl Iterator<Item = Bound> + 'a> {
        let index = self.index.as_deref()?;
        let at = |row: &Row| &self.bytes[row.facts.clone()];
        let first = index.partition_point(|row| at(row) < facts);
        Some(
            index[first..]
                .iter()
                .take_while(move |row| at(row) == facts)
                .map(|row| row.binding),
        )
    }

    /// The rows of the item `used` names, whatever the instance: those
    /// whose facts start as `used`'s do, with its path, its definition and
    /// its selector. The index sorts them together, so they are found by a
    /// search, never by reading the inventory's other rows. `None` when
    /// `used`'s facts can't be written.
    fn item(&self, used: Use<'_>) -> Option<&[Row]> {
        let facts = Facts {
            used: Use {
                types: &[],
                constants: &[],
                slots: &[],
                impls: &[],
                ..used
            },
            functions: Sequence(std::iter::empty::<Function<'_>>()),
            mappers: Sequence(std::iter::empty::<Mapper<'_>>()),
        };
        let encoded = serde_json::to_vec(&facts).ok()?;
        let end = encoded
            .windows(ENDPOINT.len())
            .position(|window| window == ENDPOINT)?;
        let prefix = &encoded[..end];
        let index = self.index.as_deref().unwrap_or_default();
        let at = |row: &Row| &self.bytes[row.facts.clone()];
        let rows = &index[index.partition_point(|row| at(row) < prefix)..];
        Some(&rows[..rows.partition_point(|row| at(row).starts_with(prefix))])
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub(crate) const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }

    #[cfg(test)]
    pub(crate) fn retained_usage(&self) -> (usize, usize) {
        (
            self.rows + 1,
            std::mem::size_of::<Self>() + self.bytes.len(),
        )
    }

    pub(crate) fn validate(&self, entries: &[super::Entry]) -> Result<(), super::Error> {
        if scan(&self.bytes, entries)? != self.rows {
            return Err(super::Error::Carrier);
        }
        Ok(())
    }
}

impl Projection<'_> {
    fn selected<'a>(&'a self, plan: &'a adapter::Plan) -> Option<Selected<'a>> {
        let identity = self
            .demand
            .iter()
            .map(crate::surface::Entry::identity)
            .find(|identity| identity.as_bytes() == plan.identity().as_bytes())?;
        // The executable collector exposes type substitutions and direct
        // static operands. A closure's class and the lifetimes it is
        // generic over are the item's own, as canvas's `Cache::draw` and
        // `Path::new` take theirs, so they follow from the rest: the
        // adapter calls whichever closure the use passes (#1000). Two
        // instances that differ only in them both match, which covers
        // neither. Its const values are the use's own, as an array's length
        // gives `N` (#1536). Other instance dimensions cannot be guessed.
        if !identity.types().iter().all(|ty| concrete(ty, 0)) {
            return None;
        }
        let (types, constants, functions, mappers) = match plan.operation() {
            adapter::Operation::Function {
                substitutions,
                constants,
                functions,
                mappers,
                ..
            } => (&**substitutions, &**constants, &**functions, &**mappers),
            // A method takes crate functions by name as a function does, as
            // `.style(theme::text::base)` takes one (#1534).
            adapter::Operation::Method {
                substitutions,
                constants,
                functions,
                ..
            } => (&**substitutions, &**constants, &**functions, &[][..]),
            // A builder replay is no use the compiler reports: a chain such as
            // a tooltip's `.gap(..).style(container::rounded_box)` is its
            // calls' own uses, each covered above (#1029).
            adapter::Operation::Builder { .. } => return None,
            // A generic type's variant or field is bound at the instance its
            // use infers, as `Key<&str>::Named` is: its types are the
            // identity's own.
            adapter::Operation::EnumVariant { .. }
            | adapter::Operation::StructConstructor { .. }
            | adapter::Operation::StructField { .. } => {
                (identity.types(), &[][..], &[][..], &[][..])
            }
            _ => (&[][..], &[][..], &[][..], &[][..]),
        };
        if types != identity.types()
            || constants != identity.constants()
            || functions.len() != identity.function_items().len()
            || mappers.len() != identity.event_mappers().len()
            || functions
                .iter()
                .zip(identity.function_items())
                .any(|(plan, selected)| {
                    plan.position() != selected.position()
                        || plan.plan().identity().as_bytes() != selected.identity().as_bytes()
                })
            || mappers
                .iter()
                .zip(identity.event_mappers())
                .any(|(plan, selected)| {
                    plan.position() != selected.position() || plan.seal() != selected.seal()
                })
        {
            return None;
        }
        Some(Selected {
            identity,
            plan,
            functions,
        })
    }

    fn write(&self, output: &mut impl Write) -> Result<usize, crate::surface::Error> {
        if self.plans.len() != self.entries.len()
            || self
                .plans
                .iter()
                .zip(self.entries)
                .any(|(plan, entry)| plan.identity().as_bytes() != entry.identity())
        {
            return Err(crate::surface::Error::InstanceMismatch);
        }
        output
            .write_all(&VERSION.to_le_bytes())
            .map_err(|_| crate::surface::Error::Encoding)?;
        let native_count = self
            .plans
            .iter()
            .filter(|plan| self.selected(plan).is_some())
            .count();
        length(output, native_count)?;
        for (index, plan) in self.plans.iter().enumerate() {
            let Some(selected) = self.selected(plan) else {
                continue;
            };
            length(output, index)?;
            let mut measured = Measured {
                bytes: 0,
                limit: usize::MAX,
                overflow: None,
            };
            selected.write(&mut measured)?;
            length(output, measured.bytes)?;
            selected.write(output)?;
        }
        let endpoints = self.profile.operation_endpoints();
        length(output, endpoints.len())?;
        for endpoint in endpoints {
            for digest in [
                self.profile.owner_fingerprint(),
                endpoint.selector(),
                endpoint.site().selector(),
                endpoint.projection_selector(),
                endpoint.linked(),
            ] {
                output
                    .write_all(digest)
                    .map_err(|_| crate::surface::Error::Encoding)?;
            }
            let mut measured = Measured {
                bytes: 0,
                limit: usize::MAX,
                overflow: None,
            };
            endpoint_facts(endpoint, &mut measured)?;
            length(output, measured.bytes)?;
            endpoint_facts(endpoint, output)?;
        }
        native_count
            .checked_add(endpoints.len())
            .ok_or(crate::surface::Error::Encoding)
    }
}

impl Selected<'_> {
    fn write(&self, output: &mut impl Write) -> Result<(), crate::surface::Error> {
        let definition = self.plan.definition();
        let facts = Facts {
            used: Use {
                path: Path::Native(self.plan),
                definition: definition.as_ref().map(|definition| definition.as_bytes()),
                selector: self.identity.selector(),
                endpoint: None,
                types: self.identity.types(),
                constants: self.identity.constants(),
                slots: self.identity.slots(),
                impls: self.identity.impls(),
            },
            functions: Sequence(
                self.functions
                    .iter()
                    .zip(self.identity.function_items())
                    .map(|(plan, selected)| Function {
                        position: selected.position(),
                        path: Path::Native(plan.plan()),
                        selector: selected.identity().selector(),
                    }),
            ),
            mappers: Sequence(self.identity.event_mappers().iter().map(|mapper| Mapper {
                position: mapper.position(),
                seal: mapper.seal(),
            })),
        };
        serde_json::to_writer(output, &facts).map_err(|_| crate::surface::Error::Encoding)
    }
}

impl<'a> Matched<'a> {
    /// Borrow the exact carrier to which this non-authoritative match belongs.
    #[must_use]
    pub const fn carrier_identity(&self) -> &[u8; 32] {
        self.carrier.identity()
    }

    /// Borrow the exact generated adapter entry, absent for an endpoint.
    #[must_use]
    pub const fn entry(&self) -> Option<&'a super::Entry> {
        match self.binding {
            Binding::Adapter(entry) => Some(entry),
            Binding::Endpoint(_) => None,
        }
    }

    /// Borrow the exact generated profile endpoint lane, absent for an adapter.
    #[must_use]
    pub const fn endpoint(&self) -> Option<Endpoint<'a>> {
        match self.binding {
            Binding::Endpoint(endpoint) => Some(endpoint),
            Binding::Adapter(_) => None,
        }
    }

    /// Source-location-independent matched facts, bound to this exact carrier.
    #[must_use]
    pub const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

impl Endpoint<'_> {
    /// Borrow the generated profile-owner fingerprint.
    pub const fn profile(&self) -> &[u8; 32] {
        self.profile
    }
    /// Borrow the profile endpoint selector.
    pub const fn selector(&self) -> &[u8; 32] {
        self.selector
    }
    /// Borrow the authenticated compiler operation-site selector.
    pub const fn site(&self) -> &[u8; 32] {
        self.site
    }
    /// Borrow the required generated projection selector.
    pub const fn projection(&self) -> &[u8; 32] {
        self.projection
    }
    /// Borrow the linked endpoint implementation fingerprint.
    pub const fn linked(&self) -> &[u8; 32] {
        self.linked
    }
}

pub(super) fn cover<'c, 'u, F, M>(
    carrier: &'c super::Carrier,
    used: Use<'u>,
    functions: F,
    mappers: M,
) -> Option<Matched<'c>>
where
    F: ExactSizeIterator<Item = Function<'u>> + Clone,
    M: ExactSizeIterator<Item = Mapper<'u>> + Clone,
{
    let facts = Facts {
        used,
        functions: Sequence(functions),
        mappers: Sequence(mappers),
    };
    if !facts.used.types.iter().all(|ty| concrete(ty, 0)) {
        return None;
    }
    // The facts the inventory holds for this use, written once: a row
    // matches when its facts are these bytes.
    let encoded = serde_json::to_vec(&facts).ok()?;
    let mut found = None;
    for row in carrier.coverage.rows(&encoded)? {
        match row {
            // Two adapters with the same facts are one item at the same
            // types, slots, functions and mappers: they differ only in the
            // path the program named the item by (`canvas::Stroke` and
            // `canvas::stroke::Stroke`) or in the closure class the item's
            // signature gives, and either serves the use (#1000). Two calls
            // that pass different script functions differ in their slots.
            Bound::Adapter(index) => {
                if found.is_none() {
                    found = Some(Binding::Adapter(carrier.entries.get(index)?));
                }
            }
            Bound::Endpoint(at) => {
                if found.is_some() {
                    return None;
                }
                let mut digests = carrier.coverage.bytes().get(at..)?;
                found = Some(Binding::Endpoint(endpoint(&mut digests).ok()?));
            }
        }
    }
    let binding = found?;
    let mut digest = Sha256::new();
    digest.update(b"rawr.import.resident-coverage-match/v1");
    digest.update(carrier.identity());
    digest.update(&encoded);
    match &binding {
        Binding::Adapter(entry) => {
            digest.update([0]);
            digest.update(entry.identity());
        }
        Binding::Endpoint(endpoint) => {
            digest.update([1]);
            digest.update(endpoint.selector);
        }
    }
    Some(Matched {
        carrier,
        binding,
        digest: digest.finalize().into(),
    })
}

/// The positions of `used`'s types at which `carrier` holds the item it
/// names at a trait's stand-in where `used` gives a type of its own, the
/// same use at every other fact, as the floor holds `Widget::boxed` at
/// `Widget`'s stand-in beside the program's `boxed` of a `Text` (D1156.3).
/// A save's value of a type that runs from source crosses there as the
/// stand-in (D1156.2), so a use of it needs no source of its own. `None`
/// when no row holds it so.
pub(super) fn stands_in<'u, F, M>(
    carrier: &super::Carrier,
    used: Use<'u>,
    functions: F,
    mappers: M,
) -> Option<Box<[usize]>>
where
    F: ExactSizeIterator<Item = Function<'u>> + Clone,
    M: ExactSizeIterator<Item = Mapper<'u>> + Clone,
{
    let facts = Facts {
        used,
        functions: Sequence(functions),
        mappers: Sequence(mappers),
    };
    // A row at a stand-in is one of the item's own rows: it names the item
    // as the use does, and differs only in its types.
    let rows = carrier.coverage.item(used)?;
    let wanted = serde_json::to_value(&facts).ok()?;
    rows.iter().find_map(|row| {
        let bytes = carrier.coverage.bytes.get(row.facts.clone())?;
        if !matches!(row.binding, Bound::Adapter(_))
            || !bytes
                .windows(STAND_IN.len())
                .any(|window| window == STAND_IN)
        {
            return None;
        }
        let held = serde_json::from_slice::<serde_json::Value>(bytes).ok()?;
        standing(held, &wanted)
    })
}

/// Whether `carrier` holds the row its stand-in `stand_in` holds a native
/// value of `hidden` by (D1200.2), at any stand-in where `stand_in` is
/// `None`: as the generator reads its rows (`object::rows`), an adapter of
/// an item at the stand-in beside one of the same item at `hidden` there,
/// its other facts the same.
pub(super) fn holds_row(
    carrier: &super::Carrier,
    stand_in: Option<&convert::Type>,
    hidden: &convert::Type,
) -> bool {
    let Ok(hidden) = serde_json::to_value(classed(hidden)) else {
        return false;
    };
    let stand_in = match stand_in.map(|stand_in| serde_json::to_value(classed(stand_in))) {
        Some(Ok(stand_in)) => Some(stand_in),
        Some(Err(_)) => return false,
        None => None,
    };
    let is_stand_in = |ty: &serde_json::Value| match &stand_in {
        Some(stand_in) => ty == stand_in,
        None => serde_json::to_vec(ty).is_ok_and(|bytes| {
            bytes
                .windows(STAND_IN.len())
                .any(|window| window == STAND_IN)
        }),
    };
    let inventory = &carrier.coverage;
    let Some(index) = inventory.index.as_deref() else {
        return false;
    };
    let at = |row: &Row| inventory.bytes.get(row.facts.clone());
    let adapter = |row: &&Row| matches!(row.binding, Bound::Adapter(_));
    index.iter().filter(adapter).any(|row| {
        let Some(bytes) = at(row).filter(|bytes| {
            bytes
                .windows(STAND_IN.len())
                .any(|window| window == STAND_IN)
        }) else {
            return false;
        };
        let Ok(held) = serde_json::from_slice::<serde_json::Value>(bytes) else {
            return false;
        };
        let Some(types) = held
            .pointer("/used/types")
            .and_then(serde_json::Value::as_array)
        else {
            return false;
        };
        // The rows of the same item, which its facts up to the endpoint
        // name.
        let Some(end) = bytes
            .windows(ENDPOINT.len())
            .position(|window| window == ENDPOINT)
        else {
            return false;
        };
        let prefix = &bytes[..end];
        let first = index.partition_point(|row| at(row).is_some_and(|facts| facts < prefix));
        let same = index[first..]
            .iter()
            .take_while(|row| at(row).is_some_and(|facts| facts.starts_with(prefix)))
            .filter(adapter)
            .filter_map(|row| serde_json::from_slice::<serde_json::Value>(at(row)?).ok())
            .collect::<Vec<_>>();
        types
            .iter()
            .enumerate()
            .filter(|(_, ty)| is_stand_in(ty))
            .any(|(position, _)| {
                let mut wanted = held.clone();
                if let Some(ty) = wanted.pointer_mut(&format!("/used/types/{position}")) {
                    *ty = hidden.clone();
                }
                same.contains(&wanted)
            })
    })
}

/// Whether `carrier` holds the item `selector` names at any instance, at a
/// trait's stand-in included: a row whose facts name it. A build that holds
/// a generic at no instance holds no native code for it, so a use of it at
/// any types runs from source (D1156.4). `None` for a selector that names
/// no item, which only a use's path tells apart.
pub(super) fn holds(carrier: &super::Carrier, selector: &rawr_identity::Selector) -> Option<bool> {
    if unnamed(selector) {
        return None;
    }
    let rows = carrier.coverage.item(Use {
        path: "",
        definition: None,
        selector,
        endpoint: None,
        types: &[],
        constants: &[],
        slots: &[],
        impls: &[],
    })?;
    Some(!rows.is_empty())
}

/// What follows a use's selector in its facts.
const ENDPOINT: &[u8] = b",\"endpoint\":";

/// How a stand-in's pointer is written in a row's facts.
const STAND_IN: &[u8] = b"\"StandIn\"";

/// The positions of the types `held`, a row's facts, takes at a trait's
/// stand-in where `wanted` gives a type of its own, when `held` is
/// `wanted` but for them.
fn standing(mut held: serde_json::Value, wanted: &serde_json::Value) -> Option<Box<[usize]>> {
    let types = |facts: &serde_json::Value| {
        facts
            .pointer("/used/types")
            .and_then(serde_json::Value::as_array)
            .cloned()
    };
    let (held_types, wanted_types) = (types(&held)?, types(wanted)?);
    let stand_in = |ty: &serde_json::Value| {
        ty.pointer("/Object/pointer")
            .is_some_and(|pointer| pointer == "StandIn")
    };
    let mut filled = Vec::new();
    for (position, (held_type, wanted_type)) in held_types.iter().zip(&wanted_types).enumerate() {
        if held_type == wanted_type {
            continue;
        }
        if !stand_in(held_type) || wanted_type.get("Object").is_some() {
            return None;
        }
        filled.push(position);
    }
    if filled.is_empty() || held_types.len() != wanted_types.len() {
        return None;
    }
    if let Some(types) = held.pointer_mut("/used/types") {
        *types = serde_json::Value::Array(wanted_types);
    }
    (held == *wanted).then(|| filled.into_boxed_slice())
}

fn scan(mut bytes: &[u8], entries: &[super::Entry]) -> Result<usize, super::Error> {
    if super::take_u32(&mut bytes)? != VERSION {
        return Err(super::Error::Carrier);
    }
    let count = super::take_length(&mut bytes)?;
    if count > entries.len() {
        return Err(super::Error::Carrier);
    }
    let mut previous = None;
    for _ in 0..count {
        let index = super::take_length(&mut bytes)?;
        if index >= entries.len() || previous.is_some_and(|previous| previous >= index) {
            return Err(super::Error::Carrier);
        }
        previous = Some(index);
        fact_bytes(&mut bytes)?;
    }
    let endpoint_count = super::take_length(&mut bytes)?;
    let rows = count
        .checked_add(endpoint_count)
        .ok_or(super::Error::Carrier)?;
    if rows > rawr_import_vocabulary::limits::Limits::standard().items {
        return Err(super::Error::Carrier);
    }
    let mut previous = None;
    for _ in 0..endpoint_count {
        let endpoint = endpoint(&mut bytes)?;
        if previous.is_some_and(|previous| previous >= endpoint.selector)
            || [
                endpoint.profile,
                endpoint.selector,
                endpoint.site,
                endpoint.projection,
                endpoint.linked,
            ]
            .iter()
            .any(|digest| **digest == [0; 32])
        {
            return Err(super::Error::Carrier);
        }
        previous = Some(endpoint.selector);
        fact_bytes(&mut bytes)?;
    }
    if !bytes.is_empty() {
        return Err(super::Error::Carrier);
    }
    Ok(rows)
}

/// Each row of the inventory `bytes`, sorted by its facts' bytes, rows of
/// equal facts in inventory order. `None` when the inventory doesn't read.
fn index(bytes: &[u8]) -> Option<Box<[Row]>> {
    let mut rest = bytes;
    if super::take_u32(&mut rest).ok()? != VERSION {
        return None;
    }
    let mut rows = Vec::new();
    let native_count = super::take_length(&mut rest).ok()?;
    for _ in 0..native_count {
        let index = super::take_length(&mut rest).ok()?;
        let facts = fact_bytes(&mut rest).ok()?.len();
        let end = bytes.len() - rest.len();
        rows.push(Row {
            facts: end - facts..end,
            binding: Bound::Adapter(index),
        });
    }
    let endpoint_count = super::take_length(&mut rest).ok()?;
    for _ in 0..endpoint_count {
        let at = bytes.len() - rest.len();
        endpoint(&mut rest).ok()?;
        let facts = fact_bytes(&mut rest).ok()?.len();
        let end = bytes.len() - rest.len();
        rows.push(Row {
            facts: end - facts..end,
            binding: Bound::Endpoint(at),
        });
    }
    // A stable sort: rows of equal facts keep their inventory order.
    rows.sort_by(|left, right| bytes[left.facts.clone()].cmp(&bytes[right.facts.clone()]));
    Some(rows.into_boxed_slice())
}

fn endpoint<'a>(bytes: &mut &'a [u8]) -> Result<Endpoint<'a>, super::Error> {
    fn digest<'a>(bytes: &mut &'a [u8]) -> Result<&'a [u8; 32], super::Error> {
        super::take(bytes, 32)?
            .try_into()
            .map_err(|_| super::Error::Carrier)
    }
    Ok(Endpoint {
        profile: digest(bytes)?,
        selector: digest(bytes)?,
        site: digest(bytes)?,
        projection: digest(bytes)?,
        linked: digest(bytes)?,
    })
}

fn fact_bytes<'a>(bytes: &mut &'a [u8]) -> Result<&'a [u8], super::Error> {
    let length = super::take_length(bytes)?;
    if length == 0 {
        return Err(super::Error::Carrier);
    }
    super::take(bytes, length)
}

fn endpoint_facts(
    endpoint: &crate::profile::contract::OperationEndpoint,
    output: &mut impl Write,
) -> Result<(), crate::surface::Error> {
    let facts = Facts {
        used: Use {
            path: Path::Endpoint(endpoint),
            definition: None,
            selector: &rawr_identity::Selector::Unavailable,
            endpoint: Some(endpoint.site().selector()),
            types: &[],
            constants: &[],
            slots: &[],
            impls: &[],
        },
        functions: Sequence(std::iter::empty::<Function<'_>>()),
        mappers: Sequence(std::iter::empty::<Mapper<'_>>()),
    };
    serde_json::to_writer(output, &facts).map_err(|_| crate::surface::Error::Encoding)
}

fn concrete(ty: &convert::Type, depth: usize) -> bool {
    if depth >= rawr_import_vocabulary::limits::Limits::standard().depth {
        return false;
    }
    match ty {
        convert::Type::Parameter(_) => false,
        // A crate's function item, which the use's functions name.
        convert::Type::FunctionItem { input, output } => {
            concrete(input, depth + 1) && concrete(output, depth + 1)
        }
        convert::Type::Nominal { arguments, .. } => {
            arguments.iter().all(|ty| concrete(ty, depth + 1))
        }
        convert::Type::ProfileMessage { mapper, payload } => {
            *mapper != [0; 16] && concrete(payload, depth + 1)
        }
        convert::Type::Option(element)
        | convert::Type::Borrowed { ty: element, .. }
        | convert::Type::Range(element)
        | convert::Type::Sequence { element, .. }
        | convert::Type::Projection { base: element, .. } => concrete(element, depth + 1),
        // Its length is the instance's constant.
        convert::Type::ConstArray { .. } => false,
        convert::Type::Result(ok, err) => concrete(ok, depth + 1) && concrete(err, depth + 1),
        convert::Type::Tuple(members)
        | convert::Type::Script {
            arguments: members, ..
        } => members.iter().all(|ty| concrete(ty, depth + 1)),
        convert::Type::Inferred | convert::Type::Constant(_) => true,
        convert::Type::Unit | convert::Type::Never | convert::Type::Builtin(_) => true,
        convert::Type::Object(object) => object.types().all(|ty| concrete(ty, depth + 1)),
    }
}

fn length(output: &mut impl Write, value: usize) -> Result<(), crate::surface::Error> {
    let value = u64::try_from(value).map_err(|_| crate::surface::Error::Encoding)?;
    output
        .write_all(&value.to_le_bytes())
        .map_err(|_| crate::surface::Error::Encoding)
}

impl Write for Measured {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let actual = self.bytes.saturating_add(bytes.len());
        if actual > self.limit {
            self.overflow = Some(actual);
            return Err(io::Error::other("resident inventory byte limit"));
        }
        self.bytes = actual;
        Ok(bytes.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Facts, Function, Inventory, Mapper, Sequence, Use, VERSION};
    use crate::runner::manifest;
    use crate::surface;
    use rawr_import_vocabulary::classify::representability::convert;
    use rawr_import_vocabulary::surface::{identity, instance};

    fn snapshot() -> surface::Snapshot {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let mut snapshot = surface::Snapshot::builder(&limits);
        snapshot.entry("/fixture/main.rs").unwrap();
        snapshot.file("/fixture/main.rs", b"fixture").unwrap();
        snapshot.seal().unwrap()
    }

    /// One row per plan, as a generator gives them: the inventory reads
    /// only their identities.
    fn entries(request: &surface::Request<()>) -> Box<[manifest::Entry]> {
        request
            .plans()
            .iter()
            .map(|plan| manifest::Entry::new(*plan.identity().as_bytes(), [0; 32], 0))
            .collect()
    }

    fn static_contract() -> crate::Contract<crate::Classified> {
        use crate::api;
        use rawr_import_vocabulary::api::{ledger, model};

        // Reuse the existing complete fixture graph, giving its constant and
        // unsafe function a static consumer and a second compatible callback.
        let graph = crate::test_fixture::graph();
        let target = |name| {
            graph
                .exports()
                .find_map(|export| match export {
                    ledger::Path::Imported(export) if export.key().path().eq([name]) => {
                        Some(export.target().clone())
                    }
                    _ => None,
                })
                .unwrap()
        };
        let callback = target("item_3");
        let alternate = target("item_4");
        let consumer = target("item_2");
        let model::Kind::Function {
            signature,
            generics,
        } = graph
            .definitions()
            .find(|definition| definition.id() == &callback)
            .unwrap()
            .kind()
        else {
            panic!("existing fixture callback is a function");
        };
        let definitions = graph
            .definitions()
            .map(|definition| {
                let kind = if definition.id() == &consumer {
                    model::Kind::Function {
                        signature: model::Signature::new(
                            model::Safety::Safe,
                            false,
                            false,
                            "\"Rust\"".into(),
                            false,
                            Box::default(),
                            model::Receiver::None,
                            Box::from([model::Type::FunctionPointer(Box::new(signature.clone()))]),
                            signature.output().clone(),
                        ),
                        generics: generics.clone(),
                    }
                } else if definition.id() == &alternate {
                    model::Kind::Function {
                        signature: signature.clone(),
                        generics: generics.clone(),
                    }
                } else {
                    return definition.clone();
                };
                model::Definition::new(
                    definition.id().clone(),
                    definition.display_path().map(Box::<str>::from).collect(),
                    definition.owner().clone(),
                    definition.visibility().clone(),
                    kind,
                    definition.span().clone(),
                    definition.origin().clone(),
                )
            })
            .collect();
        let mut allocation = api::Account::new();
        api::Graph::seal(
            &api::Context::fixture(),
            Vec::new(),
            definitions,
            graph.exports().cloned().collect(),
            graph.implementations().cloned().collect(),
            graph.scalar_predicate_proofs().cloned().collect(),
            graph.support().cloned().collect(),
            graph.anonymous_imports().cloned().collect(),
            &mut allocation,
        )
        .unwrap()
        .classify(
            &crate::classify::Policy::standard(),
            &rawr_import_vocabulary::limits::Limits::standard(),
        )
        .unwrap()
    }

    fn projected_carrier(mut request: surface::Request<()>) -> manifest::Carrier {
        use sha2::Digest as _;

        let entries = entries(&request);
        let inventory =
            Inventory::project(&mut request, &entries, &crate::profile::Proof::neutral()).unwrap();
        let generated = manifest::GeneratedManifest::with_coverage(
            crate::bridge::BuildRequestKey::new([3; 32]),
            Box::default(),
            entries,
            inventory,
            Box::default(),
            sha2::Sha256::digest([]).into(),
            crate::generator::Version::new(0, 0),
        );
        generated.validate(&[]).unwrap();
        manifest::Carrier::transform(&generated.carrier().unwrap()).unwrap()
    }

    #[test]
    fn native_inventory_projects_checked_nominal_declarations() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let contract = static_contract();
        let structure = contract
            .outcomes()
            .find(|outcome| outcome.export().path().eq(["item_0"]))
            .unwrap();
        let mut compiler = contract.compiler((), snapshot(), &limits).unwrap();
        compiler
            .require_selected(
                contract
                    .accept(
                        &structure.identity().to_identity(),
                        &rawr_identity::Selector::Declaration,
                    )
                    .unwrap(),
                "/fixture/main.rs",
                0,
                1,
            )
            .unwrap();
        let request = compiler.seal().unwrap().into_request();
        assert!(matches!(
            request.plans[0].operation(),
            surface::adapter::Operation::Declaration { .. }
        ));
        // A declaration's row is found by its type's definition (#2810).
        let definition = *request.plans[0].definition().unwrap().as_bytes();
        let carrier = projected_carrier(request);
        let used = Use {
            path: "fixture::item_0",
            definition: Some(&definition),
            selector: &rawr_identity::Selector::Declaration,
            endpoint: None,
            types: &[],
            constants: &[],
            slots: &[],
            impls: &[],
        };
        let matched = carrier
            .cover(used, std::iter::empty(), std::iter::empty())
            .unwrap();
        assert!(matched.entry().is_some());
        assert!(carrier
            .cover(
                Use {
                    path: "fixture::item_1",
                    definition: Some(&[7; 32]),
                    ..used
                },
                std::iter::empty(),
                std::iter::empty(),
            )
            .is_none());
    }

    #[test]
    fn native_inventory_projects_checked_static_operands_without_rawr_ranges() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let contract = static_contract();
        let outcome = |name| {
            contract
                .outcomes()
                .find(|outcome| outcome.export().path().eq([name]))
                .unwrap()
        };
        let consumer = outcome("item_2");
        let callback = outcome("item_3");
        let alternate = outcome("item_4");
        let compile = |start, selected: &identity::Identity| {
            let function = contract
                .accept(selected, selected.selector())
                .unwrap()
                .into_function_item(0, None);
            let arguments = instance::Arguments::new(
                Box::default(),
                Box::default(),
                Box::default(),
                None,
                &limits,
            )
            .unwrap()
            .with_function_items(Box::from([function]))
            .unwrap();
            let mut compiler = contract.compiler((), snapshot(), &limits).unwrap();
            compiler
                .require_instance(
                    contract
                        .accept(
                            &consumer.identity().to_identity(),
                            &consumer.identity().selector().clone(),
                        )
                        .unwrap(),
                    arguments,
                    "/fixture/main.rs",
                    start,
                    start + 4,
                )
                .unwrap();
            compiler.seal().unwrap().into_request()
        };
        let original = compile(0, &callback.identity().to_identity());
        let moved = compile(100, &callback.identity().to_identity());
        // A moved operand names the same item: the same runner covers it.
        assert_eq!(
            original.entries[0].identity().as_bytes(),
            moved.entries[0].identity().as_bytes()
        );
        let carrier = projected_carrier(original);
        let used = Use {
            path: "fixture::item_2",
            definition: None,
            selector: consumer.identity().selector(),
            endpoint: None,
            types: &[],
            constants: &[],
            slots: &[],
            impls: &[],
        };
        let moved_functions = moved.entries[0]
            .identity()
            .function_items()
            .iter()
            .map(|function| Function {
                position: function.position(),
                path: "fixture::item_3",
                selector: function.identity().selector(),
            });
        let matched = carrier
            .cover(used, moved_functions.clone(), std::iter::empty())
            .unwrap();
        assert!(matched.entry().is_some());
        let digest = *matched.digest();
        assert_eq!(
            *carrier
                .cover(used, moved_functions, std::iter::empty())
                .unwrap()
                .digest(),
            digest
        );

        // The alternate callback is independently accepted by the same real
        // classifier and static-operand checker, but is absent from this native generation.
        let changed = compile(100, &alternate.identity().to_identity());
        let changed_functions =
            changed.entries[0]
                .identity()
                .function_items()
                .iter()
                .map(|function| Function {
                    position: function.position(),
                    path: "fixture::item_4",
                    selector: function.identity().selector(),
                });
        assert!(carrier
            .cover(used, changed_functions, std::iter::empty())
            .is_none());
    }

    #[test]
    fn native_inventory_projects_moved_checked_generic_calls_and_rejects_changed_types() {
        let limits = rawr_import_vocabulary::limits::Limits::standard();
        let contract = crate::test_fixture::representability_families()
            .classify(&crate::classify::Policy::standard(), &limits)
            .unwrap();
        let selected = contract
            .outcomes()
            .find(|outcome| outcome.export().path().eq(["family_2"]))
            .unwrap();
        let compile = |start| {
            let mut compiler = contract.compiler((), snapshot(), &limits).unwrap();
            let arguments = instance::Arguments::new(
                Box::from([convert::Type::Builtin(convert::Builtin::I64)]),
                Box::default(),
                Box::default(),
                None,
                &limits,
            )
            .unwrap();
            compiler
                .require_instance(
                    contract
                        .accept(
                            &selected.identity().to_identity(),
                            &selected.identity().selector().clone(),
                        )
                        .unwrap(),
                    arguments,
                    "/fixture/main.rs",
                    start,
                    start + 1,
                )
                .unwrap();
            compiler.seal().unwrap().into_request()
        };
        let mut original = compile(0);
        let mut moved = compile(20);
        assert_ne!(original.canonical, moved.canonical);
        let rows = entries(&original);
        let moved_rows = entries(&moved);
        let before = original.allocation.retained_usage();
        let coverage =
            Inventory::project(&mut original, &rows, &crate::profile::Proof::neutral()).unwrap();
        let after = original.allocation.retained_usage();
        assert_eq!(after.0 - before.0, coverage.retained_usage().0);
        assert_eq!(after.1 - before.1, coverage.retained_usage().1);
        let relocated =
            Inventory::project(&mut moved, &moved_rows, &crate::profile::Proof::neutral()).unwrap();
        assert_eq!(coverage.bytes(), relocated.bytes());
        let carrier = manifest::Carrier {
            identity: [4; 32],
            entries: rows,
            coverage,
        };
        let types = [convert::Type::Builtin(convert::Builtin::I64)];
        let used = Use {
            path: "fixture::family_2",
            definition: None,
            selector: selected.identity().selector(),
            endpoint: None,
            types: &types,
            constants: &[],
            slots: &[],
            impls: &[],
        };
        let matched = carrier
            .cover(used, std::iter::empty(), std::iter::empty())
            .unwrap();
        assert_eq!(
            matched.entry().unwrap().identity(),
            carrier.entries[0].identity()
        );
        let changed = [convert::Type::Builtin(convert::Builtin::Bool)];
        assert!(carrier
            .cover(
                Use {
                    types: &changed,
                    ..used
                },
                std::iter::empty(),
                std::iter::empty()
            )
            .is_none());
        let unresolved = [convert::Type::Parameter(0)];
        assert!(carrier
            .cover(
                Use {
                    types: &unresolved,
                    ..used
                },
                std::iter::empty(),
                std::iter::empty()
            )
            .is_none());
        // The selector names the item: another path to it, as a
        // dependency crate's item is reached, is the same use.
        assert!(carrier
            .cover(
                Use {
                    path: "other::family_2",
                    ..used
                },
                std::iter::empty(),
                std::iter::empty()
            )
            .is_some());
    }

    /// A dependency crate's segment is that crate's root, as the compiler
    /// writes a path through it.
    #[test]
    fn a_hidden_crate_segment_names_its_crate() {
        assert_eq!(
            super::hidden_crate("__rawr_crate_iced_widget_845f34e290b9c9a5"),
            Some("iced_widget")
        );
        assert_eq!(
            super::hidden_crate("__rawr_crate_iced_widget__0_14_0_845f34e290b9c9a5"),
            Some("iced_widget")
        );
        assert_eq!(super::hidden_crate("__rawr_crate_iced_widget_84"), None);
        assert_eq!(super::hidden_crate("widget"), None);
    }

    fn encoded_carrier(facts: &impl serde::Serialize) -> manifest::Carrier {
        let facts = serde_json::to_vec(facts).unwrap();
        let mut encoded = Vec::new();
        encoded.extend_from_slice(&VERSION.to_le_bytes());
        super::length(&mut encoded, 1).unwrap();
        super::length(&mut encoded, 0).unwrap();
        super::length(&mut encoded, facts.len()).unwrap();
        encoded.extend_from_slice(&facts);
        super::length(&mut encoded, 0).unwrap();
        let entries = Box::from([manifest::Entry::new([5; 32], [7; 32], 1)]);
        let coverage = Inventory::decode(&encoded, &entries).unwrap();
        manifest::Carrier {
            identity: [4; 32],
            entries,
            coverage,
        }
    }

    /// A use of a type's declaration or structure finds its row by the
    /// type's definition, whichever re-export reached the type: iced_widget's
    /// `core::mouse::Interaction` is the row iced_core's path holds, and
    /// another type at that path is not (#2810).
    #[test]
    fn a_structural_use_finds_its_row_by_the_types_definition() {
        let selector = rawr_identity::Selector::Declaration;
        let held = Use {
            path: "iced_core::mouse::Interaction",
            definition: Some(&[9; 32]),
            selector: &selector,
            endpoint: None,
            types: &[],
            constants: &[],
            slots: &[],
            impls: &[],
        };
        let facts = Facts {
            used: held,
            functions: Sequence(std::iter::empty::<Function<'_>>()),
            mappers: Sequence(std::iter::empty::<Mapper<'_>>()),
        };
        let carrier = encoded_carrier(&facts);
        let reexported = Use {
            path: "iced_widget::core::mouse::Interaction",
            ..held
        };
        assert!(carrier
            .cover(reexported, std::iter::empty(), std::iter::empty())
            .is_some());
        let other = Use {
            definition: Some(&[8; 32]),
            ..held
        };
        assert!(carrier
            .cover(other, std::iter::empty(), std::iter::empty())
            .is_none());
    }

    #[test]
    fn native_inventory_static_operands_and_mappers_are_exact_and_carrier_bound() {
        let selector = rawr_identity::Selector::Function {
            item: rawr_identity::Definition::authenticated([1; 32]),
        };
        let function_selector = rawr_identity::Selector::Function {
            item: rawr_identity::Definition::authenticated([2; 32]),
        };
        let functions = [Function {
            position: 1,
            path: "fixture::map",
            selector: &function_selector,
        }];
        let mappers = [Mapper {
            position: 2,
            seal: &[3; 16],
        }];
        let types = [convert::Type::ProfileMessage {
            mapper: [3; 16],
            payload: Box::new(convert::Type::Builtin(convert::Builtin::I64)),
        }];
        let used = Use {
            path: "fixture::call",
            definition: None,
            selector: &selector,
            endpoint: None,
            types: &types,
            constants: &[],
            slots: &[],
            impls: &[],
        };
        let facts = Facts {
            used,
            functions: Sequence(functions.iter().copied()),
            mappers: Sequence(mappers.iter().copied()),
        };
        let carrier = encoded_carrier(&facts);
        let first = carrier
            .cover(used, functions.iter().copied(), mappers.iter().copied())
            .unwrap();
        let first_digest = *first.digest();
        let changed_path = [Function {
            path: "fixture::different",
            ..functions[0]
        }];
        // The function's selector names it, at any path.
        assert!(carrier
            .cover(used, changed_path.iter().copied(), mappers.iter().copied())
            .is_some());
        let changed_selector = [Function {
            selector: &selector,
            ..functions[0]
        }];
        assert!(carrier
            .cover(
                used,
                changed_selector.iter().copied(),
                mappers.iter().copied()
            )
            .is_none());
        let changed_position = [Function {
            position: 0,
            ..functions[0]
        }];
        assert!(carrier
            .cover(
                used,
                changed_position.iter().copied(),
                mappers.iter().copied()
            )
            .is_none());
        let changed_mapper = [Mapper {
            seal: &[9; 16],
            ..mappers[0]
        }];
        assert!(carrier
            .cover(
                used,
                functions.iter().copied(),
                changed_mapper.iter().copied()
            )
            .is_none());
        assert!(carrier
            .cover(used, functions.iter().copied(), std::iter::empty())
            .is_none());
        let mut other_carrier = encoded_carrier(&facts);
        other_carrier.identity = [9; 32];
        assert_ne!(
            *other_carrier
                .cover(used, functions.iter().copied(), mappers.iter().copied())
                .unwrap()
                .digest(),
            first_digest
        );
    }

    #[test]
    fn native_inventory_rejects_truncated_unknown_version_and_foreign_entries() {
        let selector = rawr_identity::Selector::Declaration;
        let facts = Facts {
            used: Use {
                path: "fixture::Type",
                definition: None,
                selector: &selector,
                endpoint: None,
                types: &[],
                constants: &[],
                slots: &[],
                impls: &[],
            },
            functions: Sequence(std::iter::empty::<Function<'_>>()),
            mappers: Sequence(std::iter::empty::<Mapper<'_>>()),
        };
        let carrier = encoded_carrier(&facts);
        let bytes = carrier.coverage.bytes();
        for length in 0..bytes.len() {
            assert!(Inventory::decode(&bytes[..length], &carrier.entries).is_err());
        }
        assert!(Inventory::decode(bytes, &[]).is_err());
        let mut stale = bytes.to_vec();
        stale[..4].copy_from_slice(&0_u32.to_le_bytes());
        assert!(Inventory::decode(&stale, &carrier.entries).is_err());
        let mut trailing = bytes.to_vec();
        trailing.push(0);
        assert!(Inventory::decode(&trailing, &carrier.entries).is_err());
    }
}
