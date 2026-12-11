//! Truthful imported struct shape.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Field {
    selector: rawr_identity::Selector,
    name: Box<str>,
    index: u32,
    ty: super::convert::Type,
    span: crate::api::model::Span,
}

/// One field of a struct's shape (D1144.1, D1193.2), public or private:
/// its name, its position, its visibility as rustc has it, its type as
/// rawr holds it when it can, and its type as the crate writes it. A field
/// is reached only as a place in its owning module, so a private one is
/// here for that place and for the E0616 its visibility gives a reader
/// outside, never for API classification (D1144.2).
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Declared {
    name: Box<str>,
    index: u32,
    visibility: crate::api::model::Visibility,
    /// `None` when rawr holds no value of the type, or no import names it.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    ty: Option<super::convert::Type>,
    written: Box<str>,
    span: crate::api::model::Span,
}

impl Declared {
    pub const fn new(
        name: Box<str>,
        index: u32,
        visibility: crate::api::model::Visibility,
        ty: Option<super::convert::Type>,
        written: Box<str>,
        span: crate::api::model::Span,
    ) -> Self {
        Self {
            name,
            index,
            visibility,
            ty,
            written,
            span,
        }
    }

    /// The field's name, or its index in a tuple struct.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The field's position among the struct's fields, as rustc counts
    /// them.
    #[must_use]
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// The field's visibility: `Restricted` names the module it is
    /// visible in.
    #[must_use]
    pub const fn visibility(&self) -> &crate::api::model::Visibility {
        &self.visibility
    }

    /// Whether code outside the field's crate may name it.
    #[must_use]
    pub const fn public(&self) -> bool {
        matches!(self.visibility, crate::api::model::Visibility::Public)
    }

    /// The field's type as rawr holds it: `None` when rawr holds no value
    /// of it or no import names it.
    #[must_use]
    pub const fn ty(&self) -> Option<&super::convert::Type> {
        self.ty.as_ref()
    }

    /// The field's type as the crate writes it, lifetimes elided.
    #[must_use]
    pub fn written(&self) -> &str {
        &self.written
    }

    /// Where the crate declares the field.
    #[must_use]
    pub const fn span(&self) -> &crate::api::model::Span {
        &self.span
    }

    /// The field as a place's operations name it (D1193.1): its selector,
    /// the one an API field of its position and name has, and the type
    /// rawr holds it as. `None` when rawr holds no value of its type.
    #[must_use]
    pub fn placed(&self) -> Option<Field> {
        Some(Field::new(
            rawr_identity::Selector::StructField(rawr_identity::Field::new(
                self.index,
                self.name.clone(),
            )),
            self.name.clone(),
            self.index,
            self.ty.clone()?,
            self.span.clone(),
        ))
    }

    /// The family the field's place is lent under (D1193.4).
    #[must_use]
    pub fn family(&self) -> Family {
        Family::of_written(&self.written)
    }
}

/// The family a field's place is lent under (D1193.4): its own value, or a
/// pointer whose referent is a place of its own, reached as rustc reaches
/// `(*(*self).bus)`.
#[derive(
    Clone, Copy, Debug, Default, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize,
)]
pub enum Family {
    /// A value held in the field itself.
    #[default]
    Fixed,
    /// `&T`: the slot, and a referent read through it.
    Ref,
    /// `&mut T`: the slot, and a referent written through it.
    Mut,
    /// `Box<T>`: the slot, and the referent it owns.
    Boxed,
}

impl Family {
    /// The family of a field whose type its crate writes `written`: a
    /// reference's or a `Box`'s, else its own value's.
    #[must_use]
    pub fn of_written(written: &str) -> Self {
        let written = written.trim();
        if let Some(referent) = written.strip_prefix('&') {
            // Past a lifetime, as `&'a mut Bus<M>`.
            let referent = referent.trim_start();
            let referent = match referent.strip_prefix('\'') {
                Some(lifetime) => lifetime
                    .trim_start_matches(|c: char| c.is_alphanumeric() || c == '_')
                    .trim_start(),
                None => referent,
            };
            let mutable = referent
                .strip_prefix("mut")
                .is_some_and(|rest| rest.starts_with(char::is_whitespace));
            return if mutable { Self::Mut } else { Self::Ref };
        }
        let path = written.trim_start_matches("::");
        let path = path
            .strip_prefix("std::boxed::")
            .or_else(|| path.strip_prefix("alloc::boxed::"))
            .unwrap_or(path);
        if path.starts_with("Box<") {
            Self::Boxed
        } else {
            Self::Fixed
        }
    }

    /// Whether it is the default, which a record leaves out.
    #[must_use]
    pub const fn is_fixed(&self) -> bool {
        matches!(self, Self::Fixed)
    }
}

/// The first public field of a struct or variant whose type rawr can't
/// hold, as Rust writes it: the reason a literal can't build the type,
/// which a message names at the literal (D664).
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Unsupported {
    field: Box<str>,
    ty: Box<str>,
}

impl Unsupported {
    pub const fn new(field: Box<str>, ty: Box<str>) -> Self {
        Self { field, ty }
    }

    /// The field's name, or its index in a tuple struct.
    #[must_use]
    pub fn field(&self) -> &str {
        &self.field
    }

    /// The field's type, as the crate writes it.
    #[must_use]
    pub fn ty(&self) -> &str {
        &self.ty
    }
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Plan {
    constructor: Option<rawr_identity::Selector>,
    parameters: Box<[super::signature::Parameter]>,
    form: crate::api::model::FieldForm,
    fields: Box<[Field]>,
    constructible: bool,
    declaration_only: bool,
    copy: bool,
    default: bool,
    debug: bool,
    clone: bool,
    partial_eq: bool,
    eq: bool,
    hash: bool,
    /// How many lifetime parameters the type declares, before its type
    /// parameters: a value of it may borrow, and lives in a scope frame's
    /// region when it does (D558 tier 1).
    #[serde(default, skip_serializing_if = "crate::written::zero")]
    lifetimes: u32,
    /// Whether the type is covariant (or bivariant) in each of its
    /// lifetimes, as rustc's variance says: its value at `'static` is one
    /// at a scope frame region's shorter lifetime.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    covariant: bool,
    /// The positions, among its type parameters, of those a field's boxed
    /// callable gives, as `view: Box<dyn Fn(&D) -> W>` of iced's `Lazy<'a,
    /// W, D>` gives `W`: a script closure gives them at `'static`.
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    given: Vec<u32>,
    /// The names of the type's public inherent items, read with its shape
    /// though no level read an item of one (D1127.2).
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    inherent: Vec<Box<str>>,
    /// The traits its own crate implements for it, when the crate's impls
    /// that name it were read whole; `None` when they may not all have
    /// been (D1190).
    #[serde(default, skip_serializing_if = "crate::written::none")]
    implemented: Option<super::implemented::Implemented>,
    /// The crate implements `Iterator` for the type: a `for` loop walks it
    /// by its `next` (D558 slice 2).
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    iterator: bool,
    /// The `Output` of the crate's `impl Future` for the type, over its own
    /// parameters, as `Result<T, JoinError>` of tokio's `JoinHandle<T>`:
    /// `.await` on a value of it gives that.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    future: Option<super::convert::Type>,
    /// The crate implements `PartialOrd` for the type.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    partial_ord: bool,
    /// The crate implements `Ord` for the type: a value of it keys a
    /// B-tree map or set.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    ord: bool,
    /// The crate implements `std::error::Error` for the type: a value of
    /// it boxes as a `Box<dyn Error>` (#1451).
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    error: bool,
    /// The first public field rawr can't hold.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    unsupported: Option<Unsupported>,
    /// rustc's layout of the type, for a cycle of body statics (D865).
    #[serde(default, skip_serializing_if = "crate::written::none")]
    layout: Option<crate::api::model::Layout>,
    /// How many defaulted parameters the alias that names the type
    /// declares and the type names none of, as iced's `canvas::Geometry<
    /// Renderer = crate::Renderer>`: Rust code writes the type with none
    /// or with them all (`classify::dropped_parameters`).
    #[serde(default, skip_serializing_if = "crate::written::zero")]
    dropped: u32,
    /// rustc's `type_name` of the type an alias that is its only name
    /// names, as `events::widgets::fallback::Renderer<events::widgets::
    /// backend::Gpu, events::widgets::backend::Soft>` of `widgets::
    /// Renderer`: the type is the alias's own to rawr, but rustc spells it
    /// by its definition and arguments.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    spelled: Option<Box<str>>,
    /// The crate implements `Drop` for the type: no field moves out of a
    /// value of it (E0509).
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    drops: bool,
    /// Every field of the type in declared order, private ones too: the
    /// shape its places project (D1144.1, D1193.2).
    #[serde(default, skip_serializing_if = "crate::written::empty")]
    shape: Vec<Declared>,
}

impl Field {
    pub const fn new(
        selector: rawr_identity::Selector,
        name: Box<str>,
        index: u32,
        ty: super::convert::Type,
        span: crate::api::model::Span,
    ) -> Self {
        Self {
            selector,
            name,
            index,
            ty,
            span,
        }
    }

    #[must_use]
    pub const fn selector(&self) -> &rawr_identity::Selector {
        &self.selector
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub const fn index(&self) -> u32 {
        self.index
    }

    #[must_use]
    pub const fn ty(&self) -> &super::convert::Type {
        &self.ty
    }

    #[must_use]
    pub const fn span(&self) -> &crate::api::model::Span {
        &self.span
    }
}

impl Plan {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        constructor: Option<rawr_identity::Selector>,
        parameters: Box<[super::signature::Parameter]>,
        form: crate::api::model::FieldForm,
        fields: Box<[Field]>,
        constructible: bool,
        declaration_only: bool,
        copy: bool,
        default: bool,
        debug: bool,
        clone: bool,
        partial_eq: bool,
        eq: bool,
        hash: bool,
    ) -> Self {
        Self {
            constructor,
            parameters,
            form,
            fields,
            constructible,
            declaration_only,
            copy,
            default,
            debug,
            clone,
            partial_eq,
            eq,
            hash,
            lifetimes: 0,
            covariant: false,
            given: Vec::new(),
            inherent: Vec::new(),
            implemented: None,
            iterator: false,
            future: None,
            partial_ord: false,
            ord: false,
            error: false,
            unsupported: None,
            layout: None,
            dropped: 0,
            spelled: None,
            drops: false,
            shape: Vec::new(),
        }
    }

    pub fn with_shape(mut self, shape: Vec<Declared>) -> Self {
        self.shape = shape;
        self
    }

    /// Every field of the type in declared order, public and private,
    /// each with its visibility (D1144.1).
    #[must_use]
    pub fn shape(&self) -> &[Declared] {
        &self.shape
    }

    /// The field `selector` names, public or private (D1193.1): a public
    /// one as the API has it, and a private one as its shape places it
    /// ([`Self::private_field`]).
    #[must_use]
    pub fn field(&self, selector: &rawr_identity::Selector) -> Option<std::borrow::Cow<'_, Field>> {
        self.fields
            .iter()
            .find(|field| field.selector() == selector)
            .map(std::borrow::Cow::Borrowed)
            .or_else(|| self.private_field(selector).map(std::borrow::Cow::Owned))
    }

    /// Where the crate declares the field `selector` names, public or
    /// private.
    #[must_use]
    pub fn field_span(
        &self,
        selector: &rawr_identity::Selector,
    ) -> Option<&crate::api::model::Span> {
        if let Some(field) = self
            .fields
            .iter()
            .find(|field| field.selector() == selector)
        {
            return Some(field.span());
        }
        let rawr_identity::Selector::StructField(named) = selector else {
            return None;
        };
        self.shape
            .iter()
            .find(|declared| declared.index == named.index() && *declared.name == *named.name())
            .map(Declared::span)
    }

    /// The private field of the shape that `selector` names, as a place's
    /// operations take it (D1193.1): one rawr holds a value of, which is
    /// never an API item (D1144.2).
    #[must_use]
    pub fn private_field(&self, selector: &rawr_identity::Selector) -> Option<Field> {
        let rawr_identity::Selector::StructField(named) = selector else {
            return None;
        };
        self.shape
            .iter()
            .find(|declared| {
                !declared.public()
                    && declared.index == named.index()
                    && *declared.name == *named.name()
            })
            .and_then(Declared::placed)
    }

    /// Each field of the struct's literal `selector` names, in declaration
    /// order, where its crate keeps a field private: a literal only its
    /// crate's body writes, which the runner builds in native storage at
    /// rustc's recorded layout, as iced_core's `Tag(TypeId)` (D1197.3). `None`
    /// for the public constructor, another form, or a field whose type rawr
    /// holds no value of.
    #[must_use]
    pub fn private_constructor(&self, selector: &rawr_identity::Selector) -> Option<Box<[Field]>> {
        let rawr_identity::Selector::StructConstructor(form) = selector else {
            return None;
        };
        if self.constructor.as_ref() == Some(selector) || self.shape.iter().all(Declared::public) {
            return None;
        }
        let fields = self
            .shape
            .iter()
            .map(Declared::placed)
            .collect::<Option<Box<[_]>>>()?;
        let declared = crate::surface::identity::form(
            self.form,
            self.shape
                .iter()
                .map(|declared| rawr_identity::Field::new(declared.index, declared.name.clone()))
                .collect::<Vec<_>>()
                .into_iter(),
        )
        .ok()?;
        (declared == *form).then_some(fields)
    }

    /// Forget the held type of each field of the shape whose type `keep`
    /// refuses, as no import names it; the field stays in the shape.
    pub fn retain_shape_types(&mut self, mut keep: impl FnMut(&super::convert::Type) -> bool) {
        for declared in &mut self.shape {
            if declared.ty.as_ref().is_some_and(|ty| !keep(ty)) {
                declared.ty = None;
            }
        }
    }

    /// The plan, with whether the crate implements `Drop` for the type.
    pub const fn with_drops(mut self, drops: bool) -> Self {
        self.drops = drops;
        self
    }

    /// Whether the crate implements `Drop` for the type.
    #[must_use]
    pub const fn drops(&self) -> bool {
        self.drops
    }

    /// The plan, with the alias's `dropped` parameters.
    pub const fn with_dropped(mut self, dropped: u32) -> Self {
        self.dropped = dropped;
        self
    }

    /// How many defaulted parameters the alias that names the type
    /// declares and the type names none of.
    #[must_use]
    pub const fn dropped(&self) -> u32 {
        self.dropped
    }

    /// The plan, with rustc's `type_name` of the type an alias that is its
    /// only name names.
    #[must_use]
    pub fn with_spelled(mut self, spelled: Option<Box<str>>) -> Self {
        self.spelled = spelled;
        self
    }

    /// rustc's `type_name` of the type, where rawr names it by an alias.
    pub fn spelled(&self) -> Option<&str> {
        self.spelled.as_deref()
    }

    /// The plan, with rustc's layout of the type.
    pub fn with_layout(mut self, layout: Option<crate::api::model::Layout>) -> Self {
        self.layout = layout;
        self
    }

    /// rustc's layout of the type, when it has one without generics but
    /// lifetimes.
    #[must_use]
    pub const fn layout(&self) -> Option<&crate::api::model::Layout> {
        self.layout.as_ref()
    }

    /// The plan, with `unsupported` as the first public field rawr can't
    /// hold.
    pub fn with_unsupported(mut self, unsupported: Option<Unsupported>) -> Self {
        self.unsupported = unsupported;
        self
    }

    /// The first public field rawr can't hold.
    #[must_use]
    pub const fn unsupported(&self) -> Option<&Unsupported> {
        self.unsupported.as_ref()
    }

    #[must_use]
    pub const fn constructor(&self) -> Option<&rawr_identity::Selector> {
        self.constructor.as_ref()
    }

    #[must_use]
    pub const fn parameters(&self) -> &[super::signature::Parameter] {
        &self.parameters
    }

    #[must_use]
    pub const fn fields(&self) -> &[Field] {
        &self.fields
    }

    #[must_use]
    pub const fn form(&self) -> crate::api::model::FieldForm {
        self.form
    }

    #[must_use]
    pub const fn constructible(&self) -> bool {
        self.constructible
    }

    #[must_use]
    pub const fn declaration_only(&self) -> bool {
        self.declaration_only
    }

    #[must_use]
    pub const fn copy(&self) -> bool {
        self.copy
    }

    /// Whether the crate implements `Default` for the type.
    #[must_use]
    pub const fn default(&self) -> bool {
        self.default
    }

    /// Whether the crate implements `Debug` for the type.
    #[must_use]
    pub const fn debug(&self) -> bool {
        self.debug
    }

    /// Whether the crate implements `Clone` for the type.
    #[must_use]
    pub const fn cloneable(&self) -> bool {
        self.clone
    }

    /// Whether the crate implements `PartialEq` for the type.
    #[must_use]
    pub const fn partial_eq(&self) -> bool {
        self.partial_eq
    }

    /// Whether the crate implements `Eq` for the type.
    #[must_use]
    pub const fn eq(&self) -> bool {
        self.eq
    }

    /// Whether the crate implements `Hash` for the type.
    #[must_use]
    pub const fn hash(&self) -> bool {
        self.hash
    }

    /// The plan, with the crate's `PartialOrd` and `Ord` for the type.
    pub const fn with_order(mut self, partial_ord: bool, ord: bool) -> Self {
        self.partial_ord = partial_ord;
        self.ord = ord;
        self
    }

    pub const fn with_error(mut self, error: bool) -> Self {
        self.error = error;
        self
    }

    /// Whether the crate implements `std::error::Error` for the type.
    #[must_use]
    pub const fn error(&self) -> bool {
        self.error
    }

    /// Whether the crate implements `PartialOrd` for the type.
    #[must_use]
    pub const fn partial_ord(&self) -> bool {
        self.partial_ord
    }

    /// Whether the crate implements `Ord` for the type.
    #[must_use]
    pub const fn ord(&self) -> bool {
        self.ord
    }

    pub const fn with_borrowing(mut self, lifetimes: u32, covariant: bool, iterator: bool) -> Self {
        self.lifetimes = lifetimes;
        self.covariant = covariant;
        self.iterator = iterator;
        self
    }

    /// How many lifetime parameters the type declares.
    #[must_use]
    pub const fn lifetimes(&self) -> u32 {
        self.lifetimes
    }

    /// Whether the type is covariant in each of its lifetimes.
    #[must_use]
    pub const fn covariant(&self) -> bool {
        self.covariant
    }

    /// The plan, with the names of its type's public inherent items.
    pub fn with_inherent(mut self, inherent: &[Box<str>]) -> Self {
        self.inherent = inherent.to_vec();
        self
    }

    /// The names of the type's public inherent items.
    #[must_use]
    pub fn inherent(&self) -> &[Box<str>] {
        &self.inherent
    }

    /// The plan, with the traits its type's own crate implements for it,
    /// when its impls were read whole.
    #[must_use]
    pub fn with_implemented(
        mut self,
        implemented: Option<super::implemented::Implemented>,
    ) -> Self {
        self.implemented = implemented;
        self
    }

    /// The traits the type's own crate implements for it, or `None` when
    /// its crate's impls of it may not all have been read (D1190).
    #[must_use]
    pub const fn implemented(&self) -> Option<&super::implemented::Implemented> {
        self.implemented.as_ref()
    }

    /// The plan, with the positions of the type parameters a field's boxed
    /// callable gives.
    pub fn with_given(mut self, given: Vec<u32>) -> Self {
        self.given = given;
        self
    }

    /// The positions, among its type parameters, of those a field's boxed
    /// callable gives.
    #[must_use]
    pub fn given(&self) -> &[u32] {
        &self.given
    }

    /// Whether the crate implements `Iterator` for the type.
    #[must_use]
    pub const fn iterator(&self) -> bool {
        self.iterator
    }

    /// The plan, with the `Output` of the crate's `impl Future` for the
    /// type.
    pub fn with_future(mut self, future: Option<super::convert::Type>) -> Self {
        self.future = future;
        self
    }

    /// The `Output` of the crate's `impl Future` for the type, over its own
    /// parameters, when it is a future.
    #[must_use]
    pub const fn future(&self) -> Option<&super::convert::Type> {
        self.future.as_ref()
    }

    /// Drop the public fields `keep` refuses. A struct that lost one has no
    /// constructor, as with a private field, and `written` names the first
    /// one it lost. The position of each field it lost.
    pub fn retain_fields(
        &mut self,
        mut keep: impl FnMut(&Field) -> bool,
        mut written: impl FnMut(&Field) -> Unsupported,
    ) -> Vec<u32> {
        let mut fields = std::mem::take(&mut self.fields).into_vec();
        let mut unsupported = self.unsupported.take();
        let mut dropped = Vec::new();
        let mut position = 0;
        fields.retain(|field| {
            let kept = keep(field);
            if !kept {
                dropped.push(position);
                if unsupported.is_none() {
                    unsupported = Some(written(field));
                }
            }
            position += 1;
            kept
        });
        self.unsupported = unsupported;
        if !dropped.is_empty() {
            self.constructible = false;
            self.constructor = None;
        }
        self.fields = fields.into_boxed_slice();
        dropped
    }
}

#[cfg(test)]
mod tests {
    use super::{Declared, Family, Field, Plan};
    use crate::api::model;
    use crate::classify::representability::convert::{Builtin, Type};

    fn span(start: u32) -> model::Span {
        model::Span::new(
            "lib.rs".into(),
            start,
            start + 1,
            1,
            start + 1,
            1,
            start + 2,
        )
    }

    /// A visibility restricted to the fixture crate's root.
    fn restricted() -> model::Visibility {
        let unit = crate::api::identity::Unit::new(
            crate::api::identity::Authority::Cargo(crate::api::identity::Package::new(
                "path#fixture@0.1.0".into(),
                "fixture".into(),
                "0.1.0".into(),
                "path".into(),
            )),
            "target".into(),
            "lib".into(),
            "fixture".into(),
            crate::api::identity::Compilation::Target,
            Box::default(),
            "0000000000000001".into(),
        );
        model::Visibility::Restricted(crate::api::identity::Definition::new(
            unit,
            "01".into(),
            crate::api::identity::Namespace::Type,
        ))
    }

    fn selector(index: u32, name: &str) -> rawr_identity::Selector {
        rawr_identity::Selector::StructField(rawr_identity::Field::new(index, name.into()))
    }

    /// A struct plan resolves a selector of a private field its shape holds
    /// a type of as it resolves a public one (D1193.1): its field, owned,
    /// at the span the crate declares it, and its selector is the plan's.
    /// A private field rawr holds no value of names no field.
    #[test]
    fn a_private_fields_selector_names_its_place() {
        let public = Field::new(
            selector(0, "count"),
            "count".into(),
            0,
            Type::Builtin(Builtin::U32),
            span(0),
        );
        let plan = Plan::new(
            None,
            Box::default(),
            model::FieldForm::Record,
            Box::from([public]),
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
        )
        .with_shape(vec![
            Declared::new(
                "count".into(),
                0,
                model::Visibility::Public,
                Some(Type::Builtin(Builtin::U32)),
                "u32".into(),
                span(0),
            ),
            Declared::new(
                "status".into(),
                1,
                restricted(),
                Some(Type::Builtin(Builtin::U8)),
                "u8".into(),
                span(4),
            ),
            Declared::new(
                "secret".into(),
                2,
                restricted(),
                None,
                "Secret".into(),
                span(8),
            ),
        ]);
        let count = plan.field(&selector(0, "count")).expect("a public field");
        assert!(matches!(count, std::borrow::Cow::Borrowed(_)));
        let status = plan.field(&selector(1, "status")).expect("a private field");
        assert!(matches!(status, std::borrow::Cow::Owned(_)));
        assert_eq!(
            (
                status.selector(),
                status.name(),
                status.index(),
                status.ty()
            ),
            (
                &selector(1, "status"),
                "status",
                1,
                &Type::Builtin(Builtin::U8)
            )
        );
        assert_eq!(plan.field_span(&selector(1, "status")), Some(&span(4)));
        assert!(plan.field(&selector(2, "secret")).is_none());
        assert!(plan.field(&selector(1, "secret")).is_none());
        assert!(plan.private_field(&selector(0, "count")).is_none());
    }

    /// The literal of a tuple struct its crate keeps a field of private,
    /// as iced_core's `Tag(TypeId)`, is its every field, at the selector of
    /// its whole form; another arity names none (D1197.3).
    #[test]
    fn a_private_literal_names_every_field() {
        let plan = Plan::new(
            None,
            Box::default(),
            model::FieldForm::Tuple,
            Box::default(),
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
            false,
        )
        .with_shape(vec![Declared::new(
            "0".into(),
            0,
            restricted(),
            Some(Type::Builtin(Builtin::U64)),
            "u64".into(),
            span(0),
        )]);
        let literal = |arity| {
            rawr_identity::Selector::StructConstructor(rawr_identity::Form::Tuple { arity })
        };
        let fields = plan
            .private_constructor(&literal(1))
            .expect("the literal of the whole form");
        assert_eq!(fields.len(), 1);
        assert_eq!(fields[0].selector(), &selector(0, "0"));
        assert!(plan.private_constructor(&literal(2)).is_none());
        assert!(plan.private_constructor(&selector(0, "0")).is_none());
    }

    /// A field's family is read from its written type: a reference's
    /// mutability past its lifetime, and a `Box` by any of its paths.
    #[test]
    fn a_fields_family_is_its_written_pointer() {
        for (written, family) in [
            ("&'a mut Bus<M>", Family::Mut),
            ("& mut u8", Family::Mut),
            ("&mut u8", Family::Mut),
            ("&'a dyn Window", Family::Ref),
            ("&'a mutex::Guard", Family::Ref),
            ("&u8", Family::Ref),
            ("Box<Inner<'a>>", Family::Boxed),
            ("std::boxed::Box<u8>", Family::Boxed),
            ("::alloc::boxed::Box<u8>", Family::Boxed),
            ("Option<&'a u8>", Family::Fixed),
            ("BoxLike<u8>", Family::Fixed),
            ("u32", Family::Fixed),
        ] {
            assert_eq!(Family::of_written(written), family, "{written}");
        }
    }
}
