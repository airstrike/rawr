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
    /// The crate implements `Drop` for the type: no field moves out of a
    /// value of it (E0509).
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    drops: bool,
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
            drops: false,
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
