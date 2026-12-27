//! Exact private code-generation plans retained by sealed demand.

use std::mem;

use serde::{Deserialize, Serialize};

use rawr_identity::ownership;
use rawr_import_vocabulary::api::{identity as api, model};
use rawr_import_vocabulary::classify::representability::{self, convert, signature};

use super::Error;
use rawr_import_vocabulary::surface::identity;

/// One exact demanded operation, complete enough to generate a rooted thunk.
#[derive(Deserialize, Serialize)]
pub struct Plan {
    identity: EntryIdentity,
    #[serde(with = "rawr_import_vocabulary::hex::option")]
    selector: Option<[u8; 32]>,
    /// The definition the selector selects in, which every export alias
    /// of it shares: a field's or variant's type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    definition: Option<rawr_identity::Definition>,
    export: api::Export,
    name: Box<str>,
    origin: representability::origin::Set,
    operation: Operation,
    /// The script's impls that cross with the instance's script types
    /// (D594).
    #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
    impls: Box<[rawr_import_vocabulary::surface::instance::ScriptImpl]>,
    /// The proof-backed application this method adapter calls through its
    /// isolated helper, in place of the ordinary method expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    application: Option<Box<rawr_import_vocabulary::surface::application::Invocation>>,
    /// Where the table that holds the item is, when a trait impl another
    /// crate than its type's writes it (D1209.2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    moved: Option<Moved>,
}

/// The table of the crate that writes an item's trait impl for another
/// crate's type: its root alias, and the impl's segment there, below which
/// the item is at its name (D1209.2).
#[derive(Deserialize, Serialize)]
pub struct Moved {
    root: Box<str>,
    segment: Box<str>,
}

impl Moved {
    /// The root alias of the writing crate's table.
    pub fn root(&self) -> &str {
        &self.root
    }

    /// The impl's segment in that table.
    pub fn segment(&self) -> &str {
        &self.segment
    }
}

/// Stable private identity for one generated table entry.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct EntryIdentity(#[serde(with = "rawr_import_vocabulary::hex")] [u8; 32]);

/// The closed Phase-3 operation payload after selecting one structural member.
#[derive(Deserialize, Serialize)]
pub enum Operation {
    Declaration {
        kind: Declaration,
        parameters: Box<[signature::Parameter]>,
    },
    StructConstructor {
        parameters: Box<[signature::Parameter]>,
        form: model::FieldForm,
        fields: Box<[Field]>,
        /// The types a generic struct is made at, when its use infers other
        /// than its defaults, as iced's `Size<Length>`.
        #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
        instance: Box<[convert::Type]>,
        /// The literal names a field its crate keeps private: only its
        /// crate's body writes it, and the runner builds it in native
        /// storage at rustc's recorded layout (D1197.3), as iced_core's
        /// `Tag(TypeId)`. `fields` holds every field.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        private: bool,
    },
    StructField {
        parameters: Box<[signature::Parameter]>,
        field: Field,
        #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
        instance: Box<[convert::Type]>,
        /// The crate implements `Drop` for the struct: the field never
        /// moves out of it (E0509).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        drops: bool,
        /// The field is private, one its shape places (D1193.1): the
        /// runner can't name it, and each operation on it reaches its place
        /// at the offset rustc recorded for the instance, or fails with an
        /// error that names it where the runner can't name its types
        /// (D1197.3, D1197.4).
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        private: bool,
    },
    EnumVariant {
        parameters: Box<[signature::Parameter]>,
        name: Box<str>,
        form: model::FieldForm,
        fields: Box<[Field]>,
        /// The types a generic enum's value is matched at, as iced's
        /// `Key<&str>`.
        #[serde(default, skip_serializing_if = "<[_]>::is_empty")]
        instance: Box<[convert::Type]>,
    },
    Function {
        signature: signature::Signature,
        substitutions: Box<[convert::Type]>,
        constants: Box<[convert::Constant]>,
        functions: Box<[FunctionItem]>,
        mappers: Box<[EventMapper]>,
        container_parameters: usize,
        associated: bool,
        /// The callable parameter a script closure fills, with its inputs
        /// and output (D513.7 b).
        #[serde(default)]
        call: Option<rawr_import_vocabulary::classify::representability::callable::Call>,
        /// The script functions that fill callable parameters as slots,
        /// and what each parameter takes and gives (D594).
        #[serde(default)]
        slots: Box<[rawr_import_vocabulary::surface::instance::Slot]>,
        #[serde(default)]
        crossings: Box<[rawr_import_vocabulary::classify::representability::callable::Call]>,
    },
    Method {
        receiver: ownership::Receiver,
        signature: signature::Signature,
        substitutions: Box<[convert::Type]>,
        constants: Box<[convert::Constant]>,
        /// Crate functions filling callable parameters, as
        /// `.style(container::rounded_box)` takes one.
        #[serde(default)]
        functions: Box<[FunctionItem]>,
        container_parameters: usize,
        /// The callable parameter a script closure fills, as Freya's
        /// `on_press` takes (D551.6).
        #[serde(default)]
        call: Option<rawr_import_vocabulary::classify::representability::callable::Call>,
        /// The script functions that fill callable parameters as slots,
        /// and what each parameter takes and gives (D594).
        #[serde(default)]
        slots: Box<[rawr_import_vocabulary::surface::instance::Slot]>,
        #[serde(default)]
        crossings: Box<[rawr_import_vocabulary::classify::representability::callable::Call]>,
    },
    Constant {
        ty: convert::Type,
        value: Option<convert::Constant>,
        associated: bool,
        /// A `static` of a crate value, read where it is (#1442).
        #[serde(default)]
        lasting: bool,
    },
    Builder {
        steps: Box<[BuilderStep]>,
    },
}

/// One fully resolved native call inside a single-invocation builder replay.
#[derive(Deserialize, Serialize)]
pub struct BuilderStep {
    plan: Plan,
    rawr: super::Origin,
    arguments: Box<[u32]>,
    construct: bool,
}

/// One compile-time imported function item rooted inside its containing call.
#[derive(Deserialize, Serialize)]
pub struct FunctionItem {
    position: u32,
    plan: Box<Plan>,
}

/// One non-authoritative profile event mapper selected at an exact formal.
#[derive(Clone, Copy, Deserialize, Serialize)]
pub struct EventMapper {
    position: u32,
    seal: [u8; 16],
    projection: rawr_import_vocabulary::surface::instance::EventProjection,
}

/// The exact declaration family for a type-only demanded entry.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub enum Declaration {
    Struct,
    Enum,
}

/// One selected structural field without the rest of its parent declaration.
#[derive(Deserialize, Serialize)]
pub struct Field {
    name: Box<str>,
    index: u32,
    ty: convert::Type,
    span: model::Span,
}

impl Plan {
    pub(super) fn retained_builder_bytes(
        contract: &crate::contract::Contract<crate::contract::Classified>,
        builder: &super::builder::Plan,
    ) -> Result<Option<usize>, Error> {
        let mut retained = mem::size_of::<Self>();
        for step in builder.steps() {
            let outcome = contract.admitted(step.entry().identity());
            let nested = Self::retained_bytes(contract, outcome, step.entry().identity())?.ok_or(
                Error::Limit {
                    resource: "builder adapter retained bytes",
                    limit: usize::MAX,
                    actual: usize::MAX,
                },
            )?;
            retained = retained
                .checked_add(mem::size_of::<BuilderStep>())
                .and_then(|bytes| bytes.checked_add(nested))
                .and_then(|bytes| bytes.checked_add(step.entry().origin().source().len()))
                .and_then(|bytes| {
                    bytes.checked_add(step.arguments().len().checked_mul(mem::size_of::<u32>())?)
                })
                .ok_or(Error::Limit {
                    resource: "builder adapter retained bytes",
                    limit: usize::MAX,
                    actual: usize::MAX,
                })?;
        }
        Ok(Some(retained))
    }

    pub(super) fn try_builder(
        contract: &crate::contract::Contract<crate::contract::Classified>,
        builder: &super::builder::Plan,
    ) -> Result<Self, Error> {
        let mut steps = Vec::new();
        steps
            .try_reserve_exact(builder.steps().len())
            .map_err(|_| Error::Allocation)?;
        for step in builder.steps() {
            let outcome = contract.admitted(step.entry().identity());
            let nested = Self::try_new(contract, outcome, step.entry().identity())?;
            let arity = match nested.operation() {
                Operation::StructConstructor { fields, .. } => fields.len(),
                Operation::Function {
                    signature,
                    functions,
                    mappers,
                    associated: true,
                    ..
                } => signature
                    .inputs()
                    .len()
                    .checked_sub(functions.len())
                    .and_then(|arity| arity.checked_sub(mappers.len()))
                    .ok_or(Error::BuilderShape)?,
                Operation::Method {
                    signature,
                    functions,
                    ..
                } => signature
                    .inputs()
                    .len()
                    .checked_sub(functions.len())
                    .ok_or(Error::BuilderShape)?,
                _ => return Err(Error::BuilderShape),
            };
            if arity != step.arguments().len()
                || (step.is_construct()
                    && !matches!(
                        nested.operation(),
                        Operation::StructConstructor { .. }
                            | Operation::Function {
                                associated: true,
                                ..
                            }
                    ))
                || (!step.is_construct()
                    && !matches!(
                        nested.operation(),
                        Operation::Method {
                            receiver: ownership::Receiver::Owned,
                            ..
                        }
                    ))
            {
                return Err(Error::BuilderShape);
            }
            let mut arguments = Vec::new();
            arguments
                .try_reserve_exact(step.arguments().len())
                .map_err(|_| Error::Allocation)?;
            arguments.extend(step.arguments().iter().map(|value| value.position()));
            steps.push(BuilderStep {
                plan: nested,
                rawr: step.entry().origin().clone(),
                arguments: arguments.into_boxed_slice(),
                construct: step.is_construct(),
            });
        }
        let last = steps.last().ok_or(Error::BuilderShape)?;
        Ok(Self {
            identity: EntryIdentity(*builder.as_bytes()),
            selector: None,
            definition: None,
            export: clone_export(last.plan.export())?,
            name: clone_str(last.plan.name())?,
            origin: clone_origin(SelectedOrigin {
                source: last.plan.origin().source(),
                declaration: last.plan.origin().declaration(),
            })?,
            operation: Operation::Builder {
                steps: steps.into_boxed_slice(),
            },
            impls: Box::default(),
            application: None,
            moved: None,
        })
    }

    /// Measure all retained ownership before any plan allocation begins.
    pub(crate) fn retained_bytes(
        contract: &crate::contract::Contract<crate::contract::Classified>,
        outcome: crate::classify::Outcome<'_>,
        selected: &identity::Identity,
    ) -> Result<Option<usize>, Error> {
        if selected.types().is_empty() {
            reject_unresolved_structural_parameters(outcome.representability())?;
        }
        let origin = selected_origin(outcome, selected.selector())?;
        let form = selected_form(outcome.representability(), selected);
        let operation = operation_bytes(contract, &form, selected)?;
        let Some(export) = outcome.export().retained_bytes() else {
            return Ok(None);
        };
        let Some(operation) = operation else {
            return Ok(None);
        };
        let moved = contract.moved(selected).map_or(0, |(root, segment)| {
            root.len().saturating_add(segment.len())
        });
        Ok(mem::size_of::<Self>()
            .checked_add(export)
            .and_then(|bytes| bytes.checked_add(moved))
            .and_then(|bytes| bytes.checked_add(outcome.name().len()))
            .and_then(|bytes| bytes.checked_add(origin.source().retained_bytes()))
            .and_then(|bytes| bytes.checked_add(origin.declaration().retained_bytes()))
            .and_then(|bytes| bytes.checked_add(operation)))
    }

    /// Fallibly retain one already-charged exact adapter plan.
    pub(super) fn try_new(
        contract: &crate::contract::Contract<crate::contract::Classified>,
        outcome: crate::classify::Outcome<'_>,
        selected: &identity::Identity,
    ) -> Result<Self, Error> {
        if selected.types().is_empty() {
            reject_unresolved_structural_parameters(outcome.representability())?;
        }
        let origin = selected_origin(outcome, selected.selector())?;
        Ok(Self {
            identity: EntryIdentity(*selected.as_bytes()),
            selector: Some(selected.selector().fingerprint()),
            definition: selected.definition(),
            export: clone_export(outcome.export())?,
            name: clone_str(outcome.name())?,
            origin: clone_origin(origin)?,
            operation: clone_operation(
                contract,
                &selected_form(outcome.representability(), selected),
                selected,
            )?,
            impls: selected.impls().into(),
            application: None,
            moved: contract
                .moved(selected)
                .map(|(root, segment)| {
                    Ok::<_, Error>(Moved {
                        root: clone_str(root)?,
                        segment: clone_str(&segment)?,
                    })
                })
                .transpose()?,
        })
    }

    /// The adapter of one proof-backed application: a method adapter with
    /// no classified selector, called through its isolated helper.
    pub(super) fn application(
        invocation: &rawr_import_vocabulary::surface::application::Invocation,
    ) -> Self {
        Self {
            identity: EntryIdentity(*invocation.identity()),
            selector: None,
            definition: None,
            export: invocation.export().clone(),
            name: invocation.call().name.clone(),
            origin: invocation.origin().clone(),
            operation: Operation::Method {
                receiver: invocation.ownership(),
                signature: invocation.signature().clone(),
                substitutions: Box::default(),
                constants: Box::default(),
                functions: Box::default(),
                container_parameters: 0,
                call: None,
                slots: Box::default(),
                crossings: Box::default(),
            },
            impls: Box::default(),
            application: Some(Box::new(invocation.clone())),
            moved: None,
        }
    }

    pub fn application_invocation(
        &self,
    ) -> Option<&rawr_import_vocabulary::surface::application::Invocation> {
        self.application.as_deref()
    }

    /// The script's impls that cross with the instance's script types
    /// (D594).
    pub fn impls(&self) -> &[rawr_import_vocabulary::surface::instance::ScriptImpl] {
        &self.impls
    }

    pub const fn identity(&self) -> EntryIdentity {
        self.identity
    }

    pub const fn selector(&self) -> Option<&[u8; 32]> {
        self.selector.as_ref()
    }

    /// The definition the selector selects in, at any of its paths.
    pub const fn definition(&self) -> Option<rawr_identity::Definition> {
        self.definition
    }

    pub const fn export(&self) -> &api::Export {
        &self.export
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    /// Where another crate's table holds the item, when that crate's trait
    /// impl for the item's type moved it there (D1209.2).
    pub fn moved(&self) -> Option<&Moved> {
        self.moved.as_ref()
    }

    pub const fn origin(&self) -> &representability::origin::Set {
        &self.origin
    }

    pub const fn operation(&self) -> &Operation {
        &self.operation
    }

    pub fn structural_instance(&self) -> &[convert::Type] {
        match &self.operation {
            Operation::StructConstructor { instance, .. }
            | Operation::StructField { instance, .. }
            | Operation::EnumVariant { instance, .. } => instance,
            _ => &[],
        }
    }

    pub fn builder_steps(&self) -> Option<&[BuilderStep]> {
        match &self.operation {
            Operation::Builder { steps } => Some(steps),
            _ => None,
        }
    }
}

fn reject_unresolved_structural_parameters(
    plan: &representability::Representability,
) -> Result<(), Error> {
    if super::has_unresolved_structural_parameters(plan) {
        return Err(Error::AdapterPlan {
            reason: "generic structural adapter requires concrete substitution proof",
        });
    }
    Ok(())
}

impl EntryIdentity {
    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl Field {
    pub fn name(&self) -> &str {
        &self.name
    }

    #[cfg(test)]
    pub(crate) const fn index(&self) -> u32 {
        self.index
    }

    pub const fn ty(&self) -> &convert::Type {
        &self.ty
    }

    #[cfg(test)]
    pub(crate) const fn span(&self) -> &model::Span {
        &self.span
    }
}

impl BuilderStep {
    pub const fn plan(&self) -> &Plan {
        &self.plan
    }

    pub const fn rawr(&self) -> &super::Origin {
        &self.rawr
    }

    pub const fn arguments(&self) -> &[u32] {
        &self.arguments
    }

    pub const fn is_construct(&self) -> bool {
        self.construct
    }
}

impl FunctionItem {
    pub const fn position(&self) -> u32 {
        self.position
    }

    pub const fn plan(&self) -> &Plan {
        &self.plan
    }
}

impl EventMapper {
    pub const fn position(&self) -> u32 {
        self.position
    }

    pub const fn seal(&self) -> &[u8; 16] {
        &self.seal
    }

    pub const fn projection(&self) -> &rawr_import_vocabulary::surface::instance::EventProjection {
        &self.projection
    }
}

fn selected_origin<'a>(
    outcome: crate::classify::Outcome<'a>,
    selector: &rawr_identity::Selector,
) -> Result<SelectedOrigin<'a>, Error> {
    let origin = outcome.origin().ok_or(Error::AdapterPlan {
        reason: "demanded outcome has no Rust origin",
    })?;
    let declaration = match (outcome.representability(), selector) {
        (representability::Representability::Struct(_), rawr_identity::Selector::Declaration)
        | (
            representability::Representability::Struct(_),
            rawr_identity::Selector::StructConstructor(_),
        )
        | (representability::Representability::Enum(_), rawr_identity::Selector::Declaration)
        | (
            representability::Representability::Function(_),
            rawr_identity::Selector::Function { .. }
            | rawr_identity::Selector::AssociatedFunction { .. },
        )
        | (representability::Representability::Method(_), rawr_identity::Selector::Method { .. })
        | (
            representability::Representability::FunctionItem(_),
            rawr_identity::Selector::Function { .. }
            | rawr_identity::Selector::AssociatedFunction { .. }
            | rawr_identity::Selector::Method { .. },
        )
        | (
            representability::Representability::Invocation(_),
            rawr_identity::Selector::AssociatedFunction { .. }
            | rawr_identity::Selector::Method { .. },
        )
        | (
            representability::Representability::Constant(_),
            rawr_identity::Selector::Constant { .. }
            | rawr_identity::Selector::AssociatedConstant { .. },
        ) => origin.declaration(),
        (representability::Representability::Struct(plan), selector) => {
            plan.field_span(selector).ok_or(Error::AdapterPlan {
                reason: "struct selector is absent from its exact plan",
            })?
        }
        (representability::Representability::Enum(plan), selector) => plan
            .variants()
            .iter()
            .find(|variant| variant.selector() == selector)
            .map(representability::enumeration::Variant::span)
            .ok_or(Error::AdapterPlan {
                reason: "enum selector is absent from its exact plan",
            })?,
        (
            representability::Representability::Value(_)
            | representability::Representability::Excluded(_)
            | representability::Representability::Rejected(_),
            _,
        )
        | (representability::Representability::Function(_), _)
        | (representability::Representability::FunctionItem(_), _)
        | (representability::Representability::Invocation(_), _)
        | (representability::Representability::Method(_), _)
        | (representability::Representability::Constant(_), _) => {
            return Err(Error::AdapterPlan {
                reason: "selector and representability plan disagree",
            });
        }
    };
    Ok(SelectedOrigin {
        source: origin.source(),
        declaration,
    })
}

struct SelectedOrigin<'a> {
    source: &'a model::Span,
    declaration: &'a model::Span,
}

impl SelectedOrigin<'_> {
    const fn source(&self) -> &model::Span {
        self.source
    }

    const fn declaration(&self) -> &model::Span {
        self.declaration
    }
}

/// The plan of the form `selected` takes (`identity::Identity::form`): a
/// generic item's form that a value fills, as its own plan, or `plan`.
fn selected_form<'plan>(
    plan: &'plan representability::Representability,
    selected: &identity::Identity,
) -> std::borrow::Cow<'plan, representability::Representability> {
    use std::borrow::Cow;
    let Some(form) = selected.form(plan) else {
        return Cow::Borrowed(plan);
    };
    match plan {
        representability::Representability::FunctionItem(item) if !std::ptr::eq(item, form) => {
            Cow::Owned(representability::Representability::FunctionItem(
                form.clone(),
            ))
        }
        representability::Representability::Invocation(invocation)
            if !std::ptr::eq(invocation.item(), form) =>
        {
            Cow::Owned(representability::Representability::Invocation(
                representability::callable::Invocation::new(
                    form.clone(),
                    invocation.container_parameters(),
                ),
            ))
        }
        _ => Cow::Borrowed(plan),
    }
}

fn operation_bytes(
    contract: &crate::contract::Contract<crate::contract::Classified>,
    plan: &representability::Representability,
    selected: &identity::Identity,
) -> Result<Option<usize>, Error> {
    let selector = selected.selector();
    Ok(match (plan, selector) {
        (
            representability::Representability::Struct(plan),
            rawr_identity::Selector::Declaration,
        ) => parameter_slice_bytes(plan.parameters()),
        (
            representability::Representability::Struct(plan),
            constructor @ rawr_identity::Selector::StructConstructor(_),
        ) if plan.constructor() == Some(constructor) => {
            let bytes = parameter_slice_bytes(plan.parameters())
                .and_then(|bytes| bytes.checked_add(field_slice_bytes(plan.fields())?))
                .and_then(|bytes| bytes.checked_add(type_slice_bytes(selected.types())?));
            bytes.and_then(|bytes| {
                plan.fields().iter().try_fold(bytes, |bytes, field| {
                    bytes.checked_add(substitution_bytes(
                        field.ty(),
                        plan.parameters(),
                        selected.types(),
                    )?)
                })
            })
        }
        (
            representability::Representability::Struct(plan),
            constructor @ rawr_identity::Selector::StructConstructor(_),
        ) if plan.private_constructor(constructor).is_some() => {
            let fields = plan.private_constructor(constructor).unwrap_or_default();
            let bytes = parameter_slice_bytes(plan.parameters())
                .and_then(|bytes| bytes.checked_add(field_slice_bytes(&fields)?))
                .and_then(|bytes| bytes.checked_add(type_slice_bytes(selected.types())?));
            bytes.and_then(|bytes| {
                fields.iter().try_fold(bytes, |bytes, field| {
                    bytes.checked_add(substitution_bytes(
                        field.ty(),
                        plan.parameters(),
                        selected.types(),
                    )?)
                })
            })
        }
        (representability::Representability::Struct(plan), selector) => {
            let field = plan.field(selector).ok_or(Error::AdapterPlan {
                reason: "struct selector is absent from its exact plan",
            })?;
            let field = &*field;
            parameter_slice_bytes(plan.parameters())
                .and_then(|bytes| bytes.checked_add(field_dynamic_bytes(field)?))
                .and_then(|bytes| bytes.checked_add(type_slice_bytes(selected.types())?))
                .and_then(|bytes| {
                    bytes.checked_add(substitution_bytes(
                        field.ty(),
                        plan.parameters(),
                        selected.types(),
                    )?)
                })
        }
        (representability::Representability::Enum(plan), rawr_identity::Selector::Declaration) => {
            parameter_slice_bytes(plan.parameters())
        }
        (representability::Representability::Enum(plan), selector) => {
            let variant = plan
                .variants()
                .iter()
                .find(|variant| variant.selector() == selector)
                .ok_or(Error::AdapterPlan {
                    reason: "enum selector is absent from its exact plan",
                })?;
            parameter_slice_bytes(plan.parameters())
                .and_then(|bytes| bytes.checked_add(variant.name().len()))
                .and_then(|bytes| bytes.checked_add(field_slice_bytes(variant.fields())?))
        }
        (
            representability::Representability::Function(plan),
            rawr_identity::Selector::Function { .. }
            | rawr_identity::Selector::AssociatedFunction { .. },
        ) => signature_dynamic_bytes(plan.signature())
            .and_then(|bytes| bytes.checked_add(function_items_bytes(contract, selected)?))
            .and_then(|bytes| bytes.checked_add(event_mappers_bytes(selected)?)),
        (
            representability::Representability::Method(plan),
            rawr_identity::Selector::Method { .. },
        ) => signature_dynamic_bytes(plan.signature()),
        (
            representability::Representability::FunctionItem(plan),
            rawr_identity::Selector::Function { .. }
            | rawr_identity::Selector::AssociatedFunction { .. }
            | rawr_identity::Selector::Method { .. },
        ) => signature_dynamic_bytes(plan.signature())
            .and_then(|bytes| bytes.checked_add(type_slice_bytes(selected.types())?))
            .and_then(|bytes| bytes.checked_add(constant_slice_bytes(selected.constants())?))
            .and_then(|bytes| bytes.checked_add(function_items_bytes(contract, selected)?))
            .and_then(|bytes| bytes.checked_add(event_mappers_bytes(selected)?)),
        (
            representability::Representability::Invocation(plan),
            rawr_identity::Selector::AssociatedFunction { .. }
            | rawr_identity::Selector::Method { .. },
        ) => signature_dynamic_bytes(plan.signature())
            .and_then(|bytes| bytes.checked_add(type_slice_bytes(selected.types())?))
            .and_then(|bytes| bytes.checked_add(constant_slice_bytes(selected.constants())?))
            .and_then(|bytes| bytes.checked_add(function_items_bytes(contract, selected)?))
            .and_then(|bytes| bytes.checked_add(event_mappers_bytes(selected)?)),
        (
            representability::Representability::Constant(plan),
            rawr_identity::Selector::Constant { .. }
            | rawr_identity::Selector::AssociatedConstant { .. },
        ) => type_dynamic_bytes(plan.ty()).and_then(|bytes| {
            plan.value().map_or(Some(bytes), |value| {
                bytes
                    .checked_add(value.ty().len())?
                    .checked_add(value.value().len())
            })
        }),
        (
            representability::Representability::Value(_)
            | representability::Representability::Excluded(_)
            | representability::Representability::Rejected(_),
            _,
        )
        | (representability::Representability::Function(_), _)
        | (representability::Representability::FunctionItem(_), _)
        | (representability::Representability::Invocation(_), _)
        | (representability::Representability::Method(_), _)
        | (representability::Representability::Constant(_), _) => {
            return Err(Error::AdapterPlan {
                reason: "selector and representability plan disagree",
            });
        }
    })
}

fn clone_operation(
    contract: &crate::contract::Contract<crate::contract::Classified>,
    plan: &representability::Representability,
    selected: &identity::Identity,
) -> Result<Operation, Error> {
    let selector = selected.selector();
    match (plan, selector) {
        (
            representability::Representability::Struct(plan),
            rawr_identity::Selector::Declaration,
        ) => Ok(Operation::Declaration {
            kind: Declaration::Struct,
            parameters: clone_parameters(plan.parameters())?,
        }),
        (
            representability::Representability::Struct(plan),
            constructor @ rawr_identity::Selector::StructConstructor(_),
        ) if plan.constructor() == Some(constructor) => {
            let instance = clone_types(selected.types())?;
            // Its fields at the instance's types, or at the defaults.
            let at = parameters_at(plan.parameters(), &instance);
            Ok(Operation::StructConstructor {
                parameters: clone_parameters(plan.parameters())?,
                form: plan.form(),
                fields: defaulted_fields(clone_fields(plan.fields())?, &at),
                instance,
                private: false,
            })
        }
        (
            representability::Representability::Struct(plan),
            constructor @ rawr_identity::Selector::StructConstructor(_),
        ) if plan.private_constructor(constructor).is_some() => {
            let fields = plan.private_constructor(constructor).unwrap_or_default();
            let instance = clone_types(selected.types())?;
            let at = parameters_at(plan.parameters(), &instance);
            Ok(Operation::StructConstructor {
                parameters: clone_parameters(plan.parameters())?,
                form: plan.form(),
                fields: defaulted_fields(clone_fields(&fields)?, &at),
                instance,
                private: true,
            })
        }
        (representability::Representability::Struct(plan), selector) => {
            // A public field as its API has it, or a private one as its
            // shape places it (D1193.1).
            let field = plan.field(selector).ok_or(Error::AdapterPlan {
                reason: "struct selector is absent from its exact plan",
            })?;
            // A field the plan gives owned is a private one its shape
            // places.
            let private = matches!(field, std::borrow::Cow::Owned(_));
            let field = clone_field(&field)?;
            let instance = clone_types(selected.types())?;
            let at = parameters_at(plan.parameters(), &instance);
            let field = defaulted_fields(Box::from([field]), &at)
                .into_vec()
                .pop()
                .ok_or(Error::AdapterPlan {
                    reason: "struct selector is absent from its exact plan",
                })?;
            Ok(Operation::StructField {
                parameters: clone_parameters(plan.parameters())?,
                field,
                instance,
                drops: plan.drops(),
                private,
            })
        }
        (representability::Representability::Enum(plan), rawr_identity::Selector::Declaration) => {
            Ok(Operation::Declaration {
                kind: Declaration::Enum,
                parameters: clone_parameters(plan.parameters())?,
            })
        }
        (representability::Representability::Enum(plan), selector) => {
            let variant = plan
                .variants()
                .iter()
                .find(|variant| variant.selector() == selector)
                .ok_or(Error::AdapterPlan {
                    reason: "enum selector is absent from its exact plan",
                })?;
            let instance = clone_types(selected.types())?;
            let at = parameters_at(plan.parameters(), &instance);
            Ok(Operation::EnumVariant {
                parameters: clone_parameters(plan.parameters())?,
                name: clone_str(variant.name())?,
                form: variant.form(),
                fields: defaulted_fields(clone_fields(variant.fields())?, &at),
                instance,
            })
        }
        (
            representability::Representability::Function(plan),
            selector @ (rawr_identity::Selector::Function { .. }
            | rawr_identity::Selector::AssociatedFunction { .. }),
        ) => Ok(Operation::Function {
            signature: clone_signature(plan.signature())?,
            substitutions: Box::default(),
            constants: Box::default(),
            functions: clone_function_items(contract, selected)?,
            mappers: clone_event_mappers(selected)?,
            container_parameters: 0,
            associated: matches!(selector, rawr_identity::Selector::AssociatedFunction { .. }),
            call: None,
            slots: Box::default(),
            crossings: Box::default(),
        }),
        (
            representability::Representability::Method(plan),
            rawr_identity::Selector::Method { .. },
        ) => Ok(Operation::Method {
            receiver: plan.receiver(),
            signature: clone_signature(plan.signature())?,
            substitutions: Box::default(),
            constants: Box::default(),
            functions: Box::default(),
            container_parameters: 0,
            call: None,
            slots: Box::default(),
            crossings: Box::default(),
        }),
        (
            representability::Representability::FunctionItem(plan),
            selector @ (rawr_identity::Selector::Function { .. }
            | rawr_identity::Selector::AssociatedFunction { .. }),
        ) => Ok(Operation::Function {
            signature: clone_signature_at(plan.signature(), selected.constants())?,
            substitutions: clone_types(selected.types())?,
            constants: clone_constants(selected.constants())?,
            functions: clone_function_items(contract, selected)?,
            mappers: clone_event_mappers(selected)?,
            container_parameters: 0,
            associated: matches!(selector, rawr_identity::Selector::AssociatedFunction { .. }),
            call: plan.call().cloned(),
            slots: selected.slots().into(),
            crossings: plan.crossings().into(),
        }),
        (
            representability::Representability::Invocation(plan),
            rawr_identity::Selector::AssociatedFunction { .. },
        ) => Ok(Operation::Function {
            signature: clone_signature_at(plan.signature(), selected.constants())?,
            substitutions: clone_types(selected.types())?,
            constants: clone_constants(selected.constants())?,
            functions: clone_function_items(contract, selected)?,
            mappers: clone_event_mappers(selected)?,
            container_parameters: plan.container_parameters(),
            associated: true,
            call: plan.call().cloned(),
            slots: selected.slots().into(),
            crossings: plan.crossings().into(),
        }),
        (
            representability::Representability::FunctionItem(plan),
            rawr_identity::Selector::Method { .. },
        ) => Ok(Operation::Method {
            receiver: plan.receiver().ok_or(Error::AdapterPlan {
                reason: "generic method has no receiver proof",
            })?,
            signature: clone_signature_at(plan.signature(), selected.constants())?,
            substitutions: clone_types(selected.types())?,
            constants: clone_constants(selected.constants())?,
            functions: clone_function_items(contract, selected)?,
            container_parameters: instance_parameters(plan.signature()),
            call: plan.call().cloned(),
            slots: selected.slots().into(),
            crossings: plan.crossings().into(),
        }),
        (
            representability::Representability::Invocation(plan),
            rawr_identity::Selector::Method { .. },
        ) => Ok(Operation::Method {
            receiver: plan.receiver().ok_or(Error::AdapterPlan {
                reason: "generic invocation method has no receiver proof",
            })?,
            signature: clone_signature_at(plan.signature(), selected.constants())?,
            substitutions: clone_types(selected.types())?,
            constants: clone_constants(selected.constants())?,
            functions: clone_function_items(contract, selected)?,
            container_parameters: plan.container_parameters(),
            call: plan.call().cloned(),
            slots: selected.slots().into(),
            crossings: plan.crossings().into(),
        }),
        (
            representability::Representability::Constant(plan),
            selector @ (rawr_identity::Selector::Constant { .. }
            | rawr_identity::Selector::AssociatedConstant { .. }),
        ) => Ok(Operation::Constant {
            ty: clone_type(plan.ty())?,
            value: plan.value().map(clone_constant).transpose()?,
            associated: matches!(selector, rawr_identity::Selector::AssociatedConstant { .. }),
            lasting: plan.is_lasting(),
        }),
        (
            representability::Representability::Value(_)
            | representability::Representability::Excluded(_)
            | representability::Representability::Rejected(_),
            _,
        )
        | (representability::Representability::Function(_), _)
        | (representability::Representability::FunctionItem(_), _)
        | (representability::Representability::Invocation(_), _)
        | (representability::Representability::Method(_), _)
        | (representability::Representability::Constant(_), _) => Err(Error::AdapterPlan {
            reason: "selector and representability plan disagree",
        }),
    }
}

fn function_items_bytes(
    contract: &crate::contract::Contract<crate::contract::Classified>,
    selected: &identity::Identity,
) -> Option<usize> {
    selected.function_items().iter().try_fold(
        selected
            .function_items()
            .len()
            .checked_mul(mem::size_of::<FunctionItem>())?,
        |bytes, function| {
            let outcome = contract.outcome(function.identity())?;
            bytes.checked_add(Plan::retained_bytes(contract, outcome, function.identity()).ok()??)
        },
    )
}

fn event_mappers_bytes(selected: &identity::Identity) -> Option<usize> {
    selected
        .event_mappers()
        .len()
        .checked_mul(mem::size_of::<EventMapper>())
}

/// How many of a method's leading type parameters its receiver's instance
/// names: those of the function whose opaque `impl Trait` type the method is
/// a member of, which the receiver's value fixes, as `iced(..)`'s value
/// fixes `Widget::_boxed`'s. A turbofish names only the ones after them.
fn instance_parameters(signature: &signature::Signature) -> usize {
    fn names(ty: &convert::Type, index: u32) -> bool {
        match ty {
            convert::Type::Parameter(parameter) => *parameter == index,
            convert::Type::Nominal { arguments, .. } | convert::Type::Tuple(arguments) => {
                arguments.iter().any(|argument| names(argument, index))
            }
            _ => false,
        }
    }
    let Some(instance) = signature.instance() else {
        return 0;
    };
    signature
        .parameters()
        .iter()
        .take_while(|parameter| names(instance, parameter.index()))
        .count()
}

fn clone_function_items(
    contract: &crate::contract::Contract<crate::contract::Classified>,
    selected: &identity::Identity,
) -> Result<Box<[FunctionItem]>, Error> {
    let mut functions = Vec::new();
    functions
        .try_reserve_exact(selected.function_items().len())
        .map_err(|_| Error::Allocation)?;
    for function in selected.function_items() {
        let outcome = contract.admitted(function.identity());
        let plan = Plan::try_new(contract, outcome, function.identity())?;
        // A generic function is reached at its instance's types, as
        // `window::close::<Message>` is.
        if !matches!(
            plan.operation(),
            Operation::Function { functions, .. } if functions.is_empty()
        ) {
            return Err(Error::InstanceMismatch);
        }
        functions.push(FunctionItem {
            position: function.position(),
            plan: Box::new(plan),
        });
    }
    Ok(functions.into_boxed_slice())
}

fn parameters_at(
    parameters: &[signature::Parameter],
    instance: &[convert::Type],
) -> Vec<signature::Parameter> {
    if instance.is_empty() {
        return parameters.to_vec();
    }
    let mut types = instance.iter();
    parameters
        .iter()
        .map(|parameter| {
            if parameter.kind() == signature::Kind::Type {
                parameter.clone().with_default(types.next().cloned())
            } else {
                parameter.clone()
            }
        })
        .collect()
}

fn clone_event_mappers(selected: &identity::Identity) -> Result<Box<[EventMapper]>, Error> {
    selected
        .event_mappers()
        .iter()
        .map(|mapper| {
            Ok(EventMapper {
                position: mapper.position(),
                seal: *mapper.seal(),
                projection: *mapper.projection().ok_or(Error::InstanceMismatch)?,
            })
        })
        .collect()
}

fn clone_export(export: &api::Export) -> Result<api::Export, Error> {
    let mut path = Vec::new();
    path.try_reserve_exact(export.path().len())
        .map_err(|_| Error::Allocation)?;
    for segment in export.path() {
        path.push(clone_str(segment)?);
    }
    Ok(api::Export::new(
        clone_str(export.root_alias())?,
        path.into_boxed_slice(),
        export.namespace(),
    ))
}

fn clone_origin(origin: SelectedOrigin<'_>) -> Result<representability::origin::Set, Error> {
    Ok(representability::origin::Set::new(
        clone_span(origin.source())?,
        clone_span(origin.declaration())?,
    ))
}

fn clone_span(span: &model::Span) -> Result<model::Span, Error> {
    let ((line_start, column_start), (line_end, column_end)) = span.positions();
    let range = span.byte_range();
    Ok(model::Span::new(
        clone_str(span.file())?,
        range.start,
        range.end,
        line_start,
        column_start,
        line_end,
        column_end,
    ))
}

fn clone_fields(fields: &[representability::structure::Field]) -> Result<Box<[Field]>, Error> {
    let mut retained = Vec::new();
    retained
        .try_reserve_exact(fields.len())
        .map_err(|_| Error::Allocation)?;
    for field in fields {
        retained.push(clone_field(field)?);
    }
    Ok(retained.into_boxed_slice())
}

fn clone_field(field: &representability::structure::Field) -> Result<Field, Error> {
    Ok(Field {
        name: clone_str(field.name())?,
        index: field.index(),
        ty: clone_type(field.ty())?,
        span: clone_span(field.span())?,
    })
}

/// A generic struct's fields at the defaults in `parameters`, which an
/// explicit instance replaces with its arguments (`parameters_at`).
fn defaulted_fields(fields: Box<[Field]>, parameters: &[signature::Parameter]) -> Box<[Field]> {
    if parameters.is_empty() {
        return fields;
    }
    fields
        .into_vec()
        .into_iter()
        .map(|field| match defaulted(&field.ty, parameters) {
            Some(ty) => Field { ty, ..field },
            None => field,
        })
        .collect()
}

/// `ty` with each type parameter replaced by its default.
fn defaulted(ty: &convert::Type, parameters: &[signature::Parameter]) -> Option<convert::Type> {
    let all = |types: &[convert::Type]| {
        types
            .iter()
            .map(|ty| defaulted(ty, parameters))
            .collect::<Option<Box<[_]>>>()
    };
    let one = |ty: &convert::Type| defaulted(ty, parameters).map(Box::new);
    Some(match ty {
        convert::Type::Parameter(index) => parameters
            .iter()
            .find(|parameter| parameter.index() == *index)?
            .default()?
            .clone(),
        convert::Type::Nominal {
            definition,
            arguments,
        } => convert::Type::Nominal {
            definition: *definition,
            arguments: all(arguments)?,
        },
        convert::Type::Option(element) => convert::Type::Option(one(element)?),
        convert::Type::Borrowed { mutable, ty } => convert::Type::Borrowed {
            mutable: *mutable,
            ty: one(ty)?,
        },
        convert::Type::Range(element) => convert::Type::Range(one(element)?),
        convert::Type::Result(ok, err) => convert::Type::Result(one(ok)?, one(err)?),
        convert::Type::Sequence {
            element,
            owned,
            length,
        } => convert::Type::Sequence {
            element: one(element)?,
            owned: *owned,
            length: *length,
        },
        convert::Type::ConstArray { element, parameter } => convert::Type::ConstArray {
            element: one(element)?,
            parameter: *parameter,
        },
        convert::Type::Tuple(members) => convert::Type::Tuple(all(members)?),
        convert::Type::Script {
            path,
            arguments,
            holder,
        } => convert::Type::Script {
            path: path.clone(),
            arguments: all(arguments)?,
            holder: holder.clone(),
        },
        convert::Type::FunctionItem { input, output } => convert::Type::FunctionItem {
            input: one(input)?,
            output: one(output)?,
        },
        convert::Type::ProfileMessage { mapper, payload } => convert::Type::ProfileMessage {
            mapper: *mapper,
            payload: one(payload)?,
        },
        convert::Type::Inferred => convert::Type::Inferred,
        convert::Type::Unit
        | convert::Type::Never
        | convert::Type::Builtin(_)
        | convert::Type::Constant(_) => ty.clone(),
        convert::Type::Object(object) => convert::Type::Object(Box::new(
            object
                .try_map(|ty| defaulted(ty, parameters).ok_or(()))
                .ok()?,
        )),
        convert::Type::Projection {
            base,
            principal,
            name,
        } => convert::Type::Projection {
            base: one(base)?,
            principal: *principal,
            name: name.clone(),
        },
    })
}

fn clone_signature(source: &signature::Signature) -> Result<signature::Signature, Error> {
    clone_signature_at(source, &[])
}

/// `source` at an instance's `constants`: each input `[T; N]` of a const
/// parameter `N` is the array of the length the constant gives `N`, as the
/// call's argument has it (#1330), and `N` among a type's arguments, as
/// `&Buf<N>` takes it, is the constant's value.
fn clone_signature_at(
    source: &signature::Signature,
    constants: &[convert::Constant],
) -> Result<signature::Signature, Error> {
    let lengths = source
        .parameters()
        .iter()
        .filter(|parameter| parameter.kind() == signature::Kind::Constant)
        .map(signature::Parameter::index)
        .zip(constants)
        .collect::<Vec<_>>();
    let inputs = if lengths.is_empty() {
        clone_types(source.inputs())?
    } else {
        source
            .inputs()
            .iter()
            .map(|input| at_lengths(input, &lengths))
            .collect::<Result<_, _>>()?
    };
    let output = if lengths.is_empty() {
        clone_type(source.output())?
    } else {
        at_lengths(source.output(), &lengths)?
    };
    Ok(
        signature::Signature::new(clone_parameters(source.parameters())?, inputs, output)
            .with_guard(source.guard())
            .with_scope(source.scope())
            .with_instance(source.instance().map(clone_type).transpose()?)
            .with_through(source.through().map(clone_type).transpose()?)
            .with_through_std(source.through_std().map(Into::into))
            // The trait object an opaque output that borrows its call's values is
            // held as (`Opaque::principal`), and which inputs it borrows.
            .with_opaques(source.opaques().into())
            .with_lends(source.lends().into())
            .with_statics(source.statics().into())
            .with_static_lent(source.static_lent().into())
            .with_lasting(source.lasting().into())
            .with_regional(source.regional().into())
            .with_keep_receiver(source.keep_receiver().into())
            .with_lends_receiver(source.lends_receiver())
            .with_lent_output(source.lent_output())
            .with_lasting_receiver(source.lasting_receiver())
            .with_detached_future(source.detached_future())
            .with_assigns(source.assigns())
            .with_pinned_receiver(source.pinned_receiver()),
    )
}

fn clone_parameters(source: &[signature::Parameter]) -> Result<Box<[signature::Parameter]>, Error> {
    let mut parameters = Vec::new();
    parameters
        .try_reserve_exact(source.len())
        .map_err(|_| Error::Allocation)?;
    for parameter in source {
        // One a `&str` fills only at `'static` keeps its mark, so the call
        // gets the program's string for as long as the program runs.
        let cloned = signature::Parameter::new(
            parameter.index(),
            clone_str(parameter.name())?,
            parameter.kind(),
        )
        .with_static_str(parameter.static_str())
        .with_shown(parameter.renamed().map(clone_str).transpose()?);
        // An argument's `impl Trait` keeps its mark, so no turbofish names
        // it (E0632).
        parameters.push(if parameter.is_argument_impl() {
            cloned.into_argument_impl()
        } else {
            cloned
        });
    }
    Ok(parameters.into_boxed_slice())
}

fn clone_types(source: &[convert::Type]) -> Result<Box<[convert::Type]>, Error> {
    let mut types = Vec::new();
    types
        .try_reserve_exact(source.len())
        .map_err(|_| Error::Allocation)?;
    for ty in source {
        types.push(clone_type(ty)?);
    }
    Ok(types.into_boxed_slice())
}

fn clone_type(source: &convert::Type) -> Result<convert::Type, Error> {
    Ok(match source {
        convert::Type::Inferred => convert::Type::Inferred,
        convert::Type::Constant(constant) => convert::Type::Constant(constant.clone()),
        convert::Type::Unit => convert::Type::Unit,
        convert::Type::Never => convert::Type::Never,
        convert::Type::Builtin(builtin) => convert::Type::Builtin(*builtin),
        convert::Type::Nominal {
            definition,
            arguments,
        } => convert::Type::Nominal {
            definition: *definition,
            arguments: clone_types(arguments)?,
        },
        convert::Type::FunctionItem { input, output } => convert::Type::FunctionItem {
            input: Box::new(clone_type(input)?),
            output: Box::new(clone_type(output)?),
        },
        convert::Type::ProfileMessage { mapper, payload } => convert::Type::ProfileMessage {
            mapper: *mapper,
            payload: Box::new(clone_type(payload)?),
        },
        convert::Type::Option(element) => convert::Type::Option(Box::new(clone_type(element)?)),
        convert::Type::Borrowed { mutable, ty } => convert::Type::Borrowed {
            mutable: *mutable,
            ty: Box::new(clone_type(ty)?),
        },
        convert::Type::Range(element) => convert::Type::Range(Box::new(clone_type(element)?)),
        convert::Type::Result(ok, err) => {
            convert::Type::Result(Box::new(clone_type(ok)?), Box::new(clone_type(err)?))
        }
        convert::Type::Sequence {
            element,
            owned,
            length,
        } => convert::Type::Sequence {
            element: Box::new(clone_type(element)?),
            owned: *owned,
            length: *length,
        },
        convert::Type::ConstArray { element, parameter } => convert::Type::ConstArray {
            element: Box::new(clone_type(element)?),
            parameter: *parameter,
        },
        convert::Type::Tuple(members) => convert::Type::Tuple(clone_types(members)?),
        convert::Type::Script {
            path,
            arguments,
            holder,
        } => convert::Type::Script {
            path: clone_str(path)?,
            arguments: clone_types(arguments)?,
            holder: clone_holder(holder)?,
        },
        convert::Type::Parameter(index) => convert::Type::Parameter(*index),
        convert::Type::Object(object) => {
            convert::Type::Object(Box::new(object.try_map(clone_type)?))
        }
        convert::Type::Projection {
            base,
            principal,
            name,
        } => convert::Type::Projection {
            base: Box::new(clone_type(base)?),
            principal: *principal,
            name: clone_str(name)?,
        },
    })
}

fn clone_constant(source: &convert::Constant) -> Result<convert::Constant, Error> {
    Ok(convert::Constant::literal(
        clone_str(source.ty())?,
        clone_str(source.value())?,
    ))
}

/// `ty` with each `[T; N]` of a const parameter at the length `lengths`
/// gives the parameter, by its index.
fn at_lengths(
    ty: &convert::Type,
    lengths: &[(u32, &convert::Constant)],
) -> Result<convert::Type, Error> {
    let unlengthed = Error::AdapterPlan {
        reason: "an array's const parameter has no length in its instance",
    };
    Ok(match ty {
        convert::Type::ConstArray { element, parameter } => {
            let (_, constant) = lengths
                .iter()
                .find(|(index, _)| index == parameter)
                .ok_or(unlengthed)?;
            let length = constant
                .value()
                .trim_end_matches("usize")
                .trim_end_matches('_')
                .parse()
                .map_err(|_| Error::AdapterPlan {
                    reason: "an array's length is not a number",
                })?;
            convert::Type::Sequence {
                element: Box::new(clone_type(element)?),
                owned: true,
                length: Some(length),
            }
        }
        convert::Type::Borrowed { mutable, ty } => convert::Type::Borrowed {
            mutable: *mutable,
            ty: Box::new(at_lengths(ty, lengths)?),
        },
        convert::Type::Parameter(parameter) => {
            match lengths.iter().find(|(index, _)| index == parameter) {
                Some((_, constant)) => convert::Type::Constant(clone_str(constant.value())?),
                None => clone_type(ty)?,
            }
        }
        convert::Type::Nominal {
            definition,
            arguments,
        } => {
            let mut converted = Vec::new();
            converted
                .try_reserve_exact(arguments.len())
                .map_err(|_| Error::Allocation)?;
            for argument in arguments {
                converted.push(at_lengths(argument, lengths)?);
            }
            convert::Type::Nominal {
                definition: *definition,
                arguments: converted.into_boxed_slice(),
            }
        }
        ty => clone_type(ty)?,
    })
}

fn clone_constants(source: &[convert::Constant]) -> Result<Box<[convert::Constant]>, Error> {
    let mut constants = Vec::new();
    constants
        .try_reserve_exact(source.len())
        .map_err(|_| Error::Allocation)?;
    for constant in source {
        constants.push(clone_constant(constant)?);
    }
    Ok(constants.into_boxed_slice())
}

fn clone_holder(source: &convert::Holder) -> Result<convert::Holder, Error> {
    Ok(match source {
        convert::Holder::Proxy => convert::Holder::Proxy,
        convert::Holder::Mirror => convert::Holder::Mirror,
    })
}

fn clone_str(source: &str) -> Result<Box<str>, Error> {
    let mut retained = String::new();
    retained
        .try_reserve_exact(source.len())
        .map_err(|_| Error::Allocation)?;
    retained.push_str(source);
    Ok(retained.into_boxed_str())
}

fn parameter_slice_bytes(parameters: &[signature::Parameter]) -> Option<usize> {
    parameters
        .len()
        .checked_mul(mem::size_of::<signature::Parameter>())?
        .checked_add(parameters.iter().try_fold(0_usize, |bytes, parameter| {
            bytes
                .checked_add(parameter.name().len())?
                .checked_add(parameter.renamed().map_or(0, str::len))
        })?)
}

fn field_slice_bytes(fields: &[representability::structure::Field]) -> Option<usize> {
    fields
        .len()
        .checked_mul(mem::size_of::<Field>())?
        .checked_add(fields.iter().try_fold(0_usize, |bytes, field| {
            bytes.checked_add(field_dynamic_bytes(field)?)
        })?)
}

fn field_dynamic_bytes(field: &representability::structure::Field) -> Option<usize> {
    field
        .name()
        .len()
        .checked_add(type_dynamic_bytes(field.ty())?)?
        .checked_add(field.span().retained_bytes())
}

fn signature_dynamic_bytes(signature: &signature::Signature) -> Option<usize> {
    parameter_slice_bytes(signature.parameters())?
        .checked_add(type_slice_bytes(signature.inputs())?)?
        .checked_add(type_dynamic_bytes(signature.output())?)
}

fn type_slice_bytes(types: &[convert::Type]) -> Option<usize> {
    types
        .len()
        .checked_mul(mem::size_of::<convert::Type>())?
        .checked_add(types.iter().try_fold(0_usize, |bytes, ty| {
            bytes.checked_add(type_dynamic_bytes(ty)?)
        })?)
}

fn constant_slice_bytes(constants: &[convert::Constant]) -> Option<usize> {
    constants.iter().try_fold(
        constants
            .len()
            .checked_mul(mem::size_of::<convert::Constant>())?,
        |bytes, constant| {
            bytes
                .checked_add(constant.ty().len())?
                .checked_add(constant.value().len())
        },
    )
}

fn type_dynamic_bytes(ty: &convert::Type) -> Option<usize> {
    match ty {
        convert::Type::Nominal { arguments, .. } => type_slice_bytes(arguments),
        convert::Type::FunctionItem { input, output } => type_dynamic_bytes(input)?
            .checked_add(type_dynamic_bytes(output)?)
            .and_then(|bytes| bytes.checked_add(2 * mem::size_of::<convert::Type>())),
        convert::Type::ProfileMessage { payload, .. } => type_dynamic_bytes(payload)?
            .checked_add(mem::size_of::<convert::Type>())
            .and_then(|bytes| bytes.checked_add(16)),
        convert::Type::Option(element)
        | convert::Type::Borrowed { ty: element, .. }
        | convert::Type::Range(element)
        | convert::Type::Sequence { element, .. }
        | convert::Type::ConstArray { element, .. } => {
            type_dynamic_bytes(element)?.checked_add(mem::size_of::<convert::Type>())
        }
        convert::Type::Result(ok, err) => type_dynamic_bytes(ok)?
            .checked_add(type_dynamic_bytes(err)?)?
            .checked_add(mem::size_of::<convert::Type>().checked_mul(2)?),
        convert::Type::Tuple(members) => type_slice_bytes(members),
        convert::Type::Script {
            path, arguments, ..
        } => type_slice_bytes(arguments)?.checked_add(path.len()),
        convert::Type::Inferred => Some(0),
        convert::Type::Constant(value) => Some(value.len()),
        convert::Type::Projection { base, name, .. } => type_dynamic_bytes(base)?
            .checked_add(mem::size_of::<convert::Type>())?
            .checked_add(name.len()),
        convert::Type::Unit
        | convert::Type::Never
        | convert::Type::Builtin(_)
        | convert::Type::Parameter(_) => Some(0),
        convert::Type::Object(object) => object.types().try_fold(
            mem::size_of::<rawr_import_vocabulary::classify::representability::object::Object>(),
            |bytes, ty| {
                bytes
                    .checked_add(mem::size_of::<convert::Type>())?
                    .checked_add(type_dynamic_bytes(ty)?)
            },
        ),
    }
}

/// The additional ownership replacing each parameter occurrence retains.
/// The surrounding type shape is already charged by `type_dynamic_bytes`.
fn substitution_bytes(
    ty: &convert::Type,
    parameters: &[signature::Parameter],
    instance: &[convert::Type],
) -> Option<usize> {
    let one = |ty: &convert::Type| substitution_bytes(ty, parameters, instance);
    let all = |types: &[convert::Type]| {
        types
            .iter()
            .try_fold(0_usize, |bytes, ty| bytes.checked_add(one(ty)?))
    };
    match ty {
        convert::Type::Parameter(index) => {
            let Some((position, parameter)) = parameters
                .iter()
                .filter(|parameter| parameter.kind() == signature::Kind::Type)
                .enumerate()
                .find(|(_, parameter)| parameter.index() == *index)
            else {
                return Some(0);
            };
            instance
                .get(position)
                .or_else(|| parameter.default())
                .map_or(Some(0), type_dynamic_bytes)
        }
        convert::Type::Nominal { arguments, .. } | convert::Type::Script { arguments, .. } => {
            all(arguments)
        }
        convert::Type::Tuple(members) => all(members),
        convert::Type::FunctionItem { input, output } | convert::Type::Result(input, output) => {
            one(input)?.checked_add(one(output)?)
        }
        convert::Type::Option(inner)
        | convert::Type::Borrowed { ty: inner, .. }
        | convert::Type::Range(inner)
        | convert::Type::Sequence { element: inner, .. }
        | convert::Type::ProfileMessage { payload: inner, .. } => one(inner),
        _ => Some(0),
    }
}
