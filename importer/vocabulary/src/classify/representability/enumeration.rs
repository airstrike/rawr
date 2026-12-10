//! Truthful imported enum shape.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Variant {
    selector: rawr_identity::Selector,
    name: Box<str>,
    form: crate::api::model::FieldForm,
    fields: Box<[super::structure::Field]>,
    constructible: bool,
    span: crate::api::model::Span,
    /// The first public field rawr can't hold.
    #[serde(default, skip_serializing_if = "crate::written::none")]
    unsupported: Option<super::structure::Unsupported>,
}

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Plan {
    parameters: Box<[super::signature::Parameter]>,
    variants: Box<[Variant]>,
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
    /// parameters: `.await` on a value of it gives that.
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
    /// The enum is `#[non_exhaustive]`: outside its crate a pattern covers
    /// it only with a wildcard, as rustc's exhaustiveness check has it.
    #[serde(default, skip_serializing_if = "crate::written::unset")]
    non_exhaustive: bool,
}

impl Variant {
    pub const fn new(
        selector: rawr_identity::Selector,
        name: Box<str>,
        form: crate::api::model::FieldForm,
        fields: Box<[super::structure::Field]>,
        constructible: bool,
        span: crate::api::model::Span,
    ) -> Self {
        Self {
            selector,
            name,
            form,
            fields,
            constructible,
            span,
            unsupported: None,
        }
    }

    /// The variant, with `unsupported` as the first public field rawr
    /// can't hold.
    pub fn with_unsupported(mut self, unsupported: Option<super::structure::Unsupported>) -> Self {
        self.unsupported = unsupported;
        self
    }

    /// The first public field rawr can't hold.
    #[must_use]
    pub const fn unsupported(&self) -> Option<&super::structure::Unsupported> {
        self.unsupported.as_ref()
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
    pub const fn fields(&self) -> &[super::structure::Field] {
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
    pub const fn span(&self) -> &crate::api::model::Span {
        &self.span
    }
}

impl Plan {
    #[allow(clippy::too_many_arguments)]
    pub const fn new(
        parameters: Box<[super::signature::Parameter]>,
        variants: Box<[Variant]>,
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
            parameters,
            variants,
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
            non_exhaustive: false,
        }
    }

    #[must_use]
    pub const fn parameters(&self) -> &[super::signature::Parameter] {
        &self.parameters
    }

    #[must_use]
    pub const fn variants(&self) -> &[Variant] {
        &self.variants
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

    /// The plan, with whether the enum is `#[non_exhaustive]`.
    pub const fn with_non_exhaustive(mut self, non_exhaustive: bool) -> Self {
        self.non_exhaustive = non_exhaustive;
        self
    }

    /// Whether the enum is `#[non_exhaustive]`.
    #[must_use]
    pub const fn non_exhaustive(&self) -> bool {
        self.non_exhaustive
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

    /// Drop the variant fields `keep` refuses. A variant that lost one cannot
    /// be built, as with a private field, and `written` names the first one
    /// it lost. The position of each field any lost, counted across the
    /// variants in order.
    pub fn retain_fields(
        &mut self,
        mut keep: impl FnMut(&super::structure::Field) -> bool,
        mut written: impl FnMut(&super::structure::Field) -> super::structure::Unsupported,
    ) -> Vec<u32> {
        let mut dropped = Vec::new();
        let mut position = 0;
        for variant in &mut self.variants {
            let before = dropped.len();
            let mut fields = std::mem::take(&mut variant.fields).into_vec();
            let mut unsupported = variant.unsupported.take();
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
            variant.unsupported = unsupported;
            if dropped.len() != before {
                variant.constructible = false;
            }
            variant.fields = fields.into_boxed_slice();
        }
        dropped
    }
}
