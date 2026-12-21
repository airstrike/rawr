//! Generated Rust structure: the rows a runner's adapter tables list, and
//! the private executable proofs authenticated from them.
// Generated structural adapters are only admitted by the Rust importer; without
// `rust-import` the definitions stay empty but remain part of runtime tables.
#![cfg_attr(not(feature = "rust-import"), allow(dead_code))]

use crate::{host, Dynamic, EvalAltResult, ImmutableString, RawrResult, Span};

/// Exact generated structural operation family.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Kind {
    /// A struct's constructor.
    Constructor,
    /// A struct's field, read.
    Field {
        /// The read copies the field and leaves the struct whole.
        copy: bool,
    },
    /// An enum's variant, constructed.
    Variant,
    /// A variant's fields when the value is that variant, else `None`.
    Match,
    /// `Some(())` when the value is the variant, else `None`: a pattern's
    /// test, which reads no field.
    Test,
    /// The fields of a value of the variant, moved out of it, as a
    /// by-value pattern binds them.
    Take,
    /// The fields of a value of the variant, lent for the rest of the
    /// scope that binds them, as a pattern through `&T` binds them.
    Lend,
    /// The fields of a value of the variant, lent mutably for the rest of
    /// the scope that binds them, as a pattern through `&mut T` or a `ref
    /// mut` binding binds them; or, under a field's selector, that field of
    /// a struct, as `&mut value.field` lends it.
    LendMut,
    /// One field of a value of the variant, copied, as a binding of a
    /// `Copy` field reads it.
    Read {
        /// The field's index in the variant.
        field: u32,
    },
    /// One field of a value of the variant, lent for the rest of the scope
    /// that reads it, as a pattern below the variant's reads it; or, under
    /// a field's selector, that field of a struct, as `&value.field` reads
    /// it.
    Borrow {
        /// The field's index in the variant.
        field: u32,
    },
    /// A field set in place to a value, through the place's handle or a
    /// value native code lends `&mut`.
    Store,
    /// One field of a value of the variant as a place where the variant
    /// holds it, as a `ref mut` binding of a pattern through `&mut` binds
    /// it: a read copies the field and a store sets it, each in place.
    Place {
        /// The field's index in the variant.
        field: u32,
    },
}

impl Kind {
    /// Whether one selector names this adapter beside another of its
    /// family, which `kind` tells apart: a variant's matchers beside its
    /// constructor, and a field's store beside its reader.
    pub(crate) const fn shares_selector(self) -> bool {
        matches!(
            self,
            Self::Match
                | Self::Test
                | Self::Take
                | Self::Lend
                | Self::LendMut
                | Self::Read { .. }
                | Self::Borrow { .. }
                | Self::Store
                | Self::Place { .. }
        )
    }

    /// Whether the adapter lends what it reads: it gives a scope frame,
    /// whose lent values are reached only through their own types'
    /// accessors and whose copies are Rawr's own values.
    pub(crate) const fn lends(self) -> bool {
        matches!(self, Self::Lend | Self::LendMut | Self::Borrow { .. })
    }
}

/// One row of a runner's generated structural adapter table: an adapter's
/// claim of the item it reaches, which proves nothing. The package tier
/// authenticates it against the runner's manifest.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Row {
    root: &'static str,
    /// The owning type's path below the root, `echo::Event`, which tells
    /// two types' variants or fields of one name apart.
    owner: &'static str,
    selector: [u8; 32],
    identity: [u8; 32],
    signature: [u8; 32],
    arguments: u32,
    kind: Kind,
    instance: Option<[u8; 32]>,
}

impl Row {
    /// The row of the adapter of `kind` below the crate `root`, for the
    /// type at `owner` below it: the item's `selector`, the adapter's
    /// `identity` and `signature`, and how many `arguments` it takes.
    #[must_use]
    pub const fn new(
        root: &'static str,
        owner: &'static str,
        selector: [u8; 32],
        identity: [u8; 32],
        signature: [u8; 32],
        arguments: u32,
        kind: Kind,
    ) -> Self {
        Self {
            root,
            owner,
            selector,
            identity,
            signature,
            arguments,
            kind,
            instance: None,
        }
    }

    /// This row for the exact generic instance its adapter is at.
    #[must_use]
    pub const fn with_instance(mut self, instance: [u8; 32]) -> Self {
        self.instance = Some(instance);
        self
    }

    /// The crate root the adapter's item is below.
    #[must_use]
    pub const fn root(&self) -> &'static str {
        self.root
    }

    /// The owning type's path below the root.
    #[must_use]
    pub const fn owner(&self) -> &'static str {
        self.owner
    }

    /// The fingerprint of the constructor, field or variant's selector.
    #[must_use]
    pub const fn selector(&self) -> &[u8; 32] {
        &self.selector
    }

    /// The adapter's identity in the runner's manifest.
    #[must_use]
    pub const fn identity(&self) -> &[u8; 32] {
        &self.identity
    }

    /// The adapter's signature in the runner's manifest.
    #[must_use]
    pub const fn signature(&self) -> &[u8; 32] {
        &self.signature
    }

    /// How many arguments the adapter takes.
    #[must_use]
    pub const fn arguments(&self) -> u32 {
        self.arguments
    }

    /// The adapter's operation family.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// The generic instance the adapter is at, when it is at one.
    #[must_use]
    pub const fn instance(&self) -> Option<[u8; 32]> {
        self.instance
    }
}

/// One generated-adapter admission retained by the compiler and runtime.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Definition {
    owner: host::facade::Dependency,
    path: ImmutableString,
    selector: [u8; 32],
    identity: [u8; 32],
    signature: [u8; 32],
    arguments: u32,
    /// The runner's carrier that holds the adapter; a stored one is the
    /// reading runner's (`stored::carrier`).
    #[cfg_attr(feature = "rust-import", serde(with = "crate::stored::carrier"))]
    manifest: [u8; 32],
    kind: Kind,
    instance: Option<[u8; 32]>,
}

/// One fully instantiated private structural operation.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Proof {
    definition: Definition,
    operands: Box<[Operand]>,
    output: host::runtime::type_ref::Type,
    receiver: Option<crate::receiver::Mode>,
    span: Span,
}

/// One exact structural operand and its observable-use proof.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Operand {
    ty: host::runtime::type_ref::Type,
    span: Span,
    receiver: bool,
}

impl Definition {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        owner: host::facade::Dependency,
        path: ImmutableString,
        selector: [u8; 32],
        identity: [u8; 32],
        signature: [u8; 32],
        arguments: u32,
        manifest: [u8; 32],
        kind: Kind,
    ) -> Self {
        Self {
            owner,
            path,
            selector,
            identity,
            signature,
            arguments,
            manifest,
            kind,
            instance: None,
        }
    }

    pub const fn with_instance(mut self, instance: Option<[u8; 32]>) -> Self {
        self.instance = instance;
        self
    }

    pub(crate) const fn owner(&self) -> &host::facade::Dependency {
        &self.owner
    }

    pub fn path(&self) -> &str {
        self.path.as_str()
    }

    pub(crate) const fn selector(&self) -> &[u8; 32] {
        &self.selector
    }

    pub(crate) const fn identity(&self) -> &[u8; 32] {
        &self.identity
    }

    pub(crate) const fn arguments(&self) -> u32 {
        self.arguments
    }

    pub const fn kind(&self) -> Kind {
        self.kind
    }

    pub(crate) const fn instance(&self) -> Option<[u8; 32]> {
        self.instance
    }

    pub(crate) fn retained_bytes(&self) -> Option<usize> {
        std::mem::size_of::<Self>().checked_add(self.path.len())
    }
}

impl Proof {
    pub fn transform(
        definition: Definition,
        operands: Box<[Operand]>,
        output: host::runtime::type_ref::Type,
        receiver: Option<crate::receiver::Mode>,
        span: Span,
    ) -> Option<Self> {
        let expected = usize::try_from(definition.arguments()).ok()?;
        (expected == operands.len()).then_some(Self {
            definition,
            operands,
            output,
            receiver,
            span,
        })
    }

    pub const fn definition(&self) -> &Definition {
        &self.definition
    }

    pub const fn operands(&self) -> &[Operand] {
        &self.operands
    }

    pub(crate) const fn output(&self) -> &host::runtime::type_ref::Type {
        &self.output
    }

    pub(crate) const fn receiver(&self) -> Option<crate::receiver::Mode> {
        self.receiver
    }

    pub const fn span(&self) -> Span {
        self.span
    }

    pub fn dependencies(&self) -> std::collections::BTreeSet<host::facade::Dependency> {
        let mut dependencies = std::collections::BTreeSet::from([self.definition.owner().clone()]);
        for operand in &self.operands {
            operand.ty.collect_dependencies(&mut dependencies);
        }
        self.output.collect_dependencies(&mut dependencies);
        dependencies
    }

    /// The operation's name among the program's private names: all it is
    /// proven with, each type as what it is (`type_ref::Identified`).
    pub fn symbol_id(&self) -> u64 {
        use host::runtime::type_ref::Identified;
        let operands = self
            .operands
            .iter()
            .map(|operand| (Identified(&operand.ty), operand.span, operand.receiver))
            .collect::<Vec<_>>();
        crate::program::schema::symbol_id(&(
            &self.definition,
            operands,
            Identified(&self.output),
            self.receiver,
            self.span,
        ))
    }

    /// This proof with each program type's schema as `schema` gives it
    /// (`type_ref::Type::renewed`).
    #[cfg(feature = "rust-import")]
    pub fn renewed(
        &self,
        schema: &dyn Fn(&crate::type_def::Identity) -> Option<crate::program::schema::Fingerprint>,
    ) -> Option<Self> {
        Some(Self {
            operands: self
                .operands
                .iter()
                .map(|operand| {
                    Some(Operand {
                        ty: operand.ty.renewed(schema)?,
                        ..operand.clone()
                    })
                })
                .collect::<Option<_>>()?,
            output: self.output.renewed(schema)?,
            ..self.clone()
        })
    }

    /// Whether `value` is the place of a native `&mut` a crate method gave
    /// (`island::place::Place`), which a variant field's place takes
    /// (`Kind::Place`): its adapter downcasts the place's target to the
    /// enum's exact type at each access, so no attestation of the operand
    /// is the type's. Without crate imports no such place exists.
    #[cfg(feature = "rust-import")]
    fn guard_place(kind: Kind, value: &Dynamic) -> bool {
        matches!(kind, Kind::Place { .. }) && value.is::<crate::island::place::Place>()
    }

    #[cfg(not(feature = "rust-import"))]
    fn guard_place(_kind: Kind, _value: &Dynamic) -> bool {
        false
    }

    pub fn invoke_prepared(
        &self,
        runtime: &host::runtime::Registry,
        requirement: &host::runtime::Requirement,
        args: &mut [&mut Dynamic],
        model: &crate::program::model::Model,
    ) -> RawrResult {
        if args.len() != self.operands.len() {
            return Err(EvalAltResult::ErrorRuntime(
                format!(
                    "generated structural adapter for `{}` received {} operand(s), expected {}",
                    self.definition.path(),
                    args.len(),
                    self.operands.len()
                )
                .into(),
                self.span.start(),
            )
            .into());
        }
        for (index, (operand, value)) in self.operands.iter().zip(args.iter()).enumerate() {
            if Self::guard_place(self.definition.kind, value) {
                continue;
            }
            if let Err(error) = operand.ty.validate(value, model, runtime) {
                assert!(
                    !error.is_invariant(),
                    "internal error: `{}` was given operand {index} as a native value that is not its `{}`: {error}. This is a rawr bug",
                    self.definition.path(),
                    operand.ty
                );
                return Err(EvalAltResult::ErrorRuntime(
                    format!(
                        "generated structural adapter for `{}` received invalid operand {index}, expected `{}`: {error}",
                        self.definition.path(), operand.ty
                    )
                    .into(),
                    operand.span.start(),
                )
                .into());
            }
        }

        // A field a pattern borrows is lent to the call alone, but a lender
        // of its own fields projects through it.
        let result = if self.definition.kind().lends() {
            runtime.invoke(requirement, args, None, None, None)
        } else {
            crate::scope::opened(args, &mut |args| {
                runtime.invoke(requirement, args, None, None, None)
            })
        };

        for (index, (operand, value)) in self.operands.iter().zip(args.iter()).enumerate() {
            let observable = operand.receiver
                && !matches!(self.receiver, Some(crate::receiver::Mode::Owned))
                && !Self::guard_place(self.definition.kind, value);
            if observable && let Err(error) = operand.ty.validate(value, model, runtime) {
                return Err(EvalAltResult::ErrorRuntime(
                        format!(
                            "generated structural adapter for `{}` left observable operand {index} outside exact `{}`: {error}",
                            self.definition.path(), operand.ty
                        )
                        .into(),
                        operand.span.start(),
                    )
                    .into());
            }
        }

        let result = result?;
        // A scope frame a variant's lender made: the fields it lends are
        // reached only through their own types' accessors, and the copies
        // it makes are Rawr's own values. So is a field borrowed of a value
        // native code lent, which the lend reaches at each use, as `&
        // tree.children` of a lent `&Tree` borrows it.
        if self.definition.kind().lends()
            && (crate::scope::is_opening(&result) || result.is::<crate::scope::Projected>())
        {
            return Ok(result);
        }
        // A variant field's place: each read gives the field at its own
        // type, as the adapter's give converts it from the field itself.
        if Self::guard_place(self.definition.kind, &result) {
            return Ok(result);
        }
        if let Err(error) = self.output.validate(&result, model, runtime) {
            return Err(EvalAltResult::ErrorRuntime(
                format!(
                    "generated structural adapter for `{}` returned `{}`, expected `{}`: {error}",
                    self.definition.path(),
                    result.type_name(),
                    self.output
                )
                .into(),
                self.span.start(),
            )
            .into());
        }
        Ok(result)
    }
}

impl Operand {
    pub const fn new(ty: host::runtime::type_ref::Type, span: Span, receiver: bool) -> Self {
        Self { ty, span, receiver }
    }

    pub const fn ty(&self) -> &host::runtime::type_ref::Type {
        &self.ty
    }
}
