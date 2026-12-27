//! Static host item declarations.

use crate::{host, receiver, ImmutableString};

pub(crate) type ImportedSelector = crate::host::type_def::ImportedSelector;

/// The semantic kind of a static host item.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Kind {
    /// A compile-time value declaration.
    Value,
    /// A compile-time value associated with a host type.
    AssociatedValue,
    /// A free function in a module namespace.
    Function,
    /// A function whose meaning is supplied by the compiler.
    IntrinsicFunction,
    /// A bracketed list-builder macro whose meaning is supplied by the compiler.
    IntrinsicMacro,
    /// A method whose meaning is supplied by the compiler.
    IntrinsicMethod,
    /// A receiver-free function associated with a host type.
    AssociatedFunction,
    /// A function with a typed receiver associated with a host type.
    Method,
    /// A dependency's `macro_rules!` macro, expanded from its source.
    MacroRules,
}

impl Kind {
    /// Whether this kind lives in the macro namespace.
    ///
    /// As in Rust, one path may name a macro and a value independently:
    /// `column![..]` and `column(..)` are two items under one name, and
    /// call syntax picks between them.
    #[must_use]
    pub const fn is_macro(self) -> bool {
        matches!(self, Self::IntrinsicMacro | Self::MacroRules)
    }
}

/// A dependency's `macro_rules!` macro: its definition as the crate's
/// source writes it, and the path `$crate` reads as (the dependency's root
/// and the defining crate's segment). It is parsed into rules once, at its
/// first expansion.
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct MacroRules {
    source: ImmutableString,
    krate: ImmutableString,
    #[cfg_attr(feature = "rust-import", serde(skip))]
    rules: once_cell::sync::OnceCell<Result<crate::macro_rules::Rules, ImmutableString>>,
}

impl MacroRules {
    /// The definition, from `macro_rules!` through the close of its body.
    #[must_use]
    pub fn source(&self) -> &str {
        &self.source
    }

    /// The path `$crate` reads as.
    #[must_use]
    pub fn krate(&self) -> &str {
        &self.krate
    }

    /// The macro's rules, parsed from its source at the first call.
    pub fn rules(&self) -> Result<&crate::macro_rules::Rules, ImmutableString> {
        self.rules
            .get_or_init(|| crate::macro_rules::Rules::parse(&self.source))
            .as_ref()
            .map_err(Clone::clone)
    }

    fn digest(&self) -> [u8; 32] {
        use sha2::Digest as _;
        let mut hasher = sha2::Sha256::new();
        hasher.update(self.krate.as_bytes());
        hasher.update([0]);
        hasher.update(self.source.as_bytes());
        hasher.finalize().into()
    }
}

impl std::fmt::Debug for MacroRules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MacroRules")
            .field("krate", &self.krate)
            .finish_non_exhaustive()
    }
}

impl PartialEq for MacroRules {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source && self.krate == other.krate
    }
}

impl Eq for MacroRules {}

/// One validated static host item declaration.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Definition {
    path: host::path::Path,
    kind: Kind,
    receiver: Option<receiver::Mode>,
    signature: host::signature::Definition,
    outcome: host::usage::Outcome,
    evaluation: host::usage::Evaluation,
    imported: Option<ImportedSelector>,
    guard: Option<Guard>,
    /// The output borrows what the call takes: the call opens a scope
    /// frame the statement it is in runs inside (D558 tier 1).
    opens: Option<Frame>,
    /// The arguments, by bit, that only a borrow at `'static` fills, as
    /// iced's `Font::with_name(&'static str)` and `title(impl
    /// Title<State>)` and `State::new(blocks: &'static [Block])` take: a
    /// borrow of a local passed there is rustc's E0597.
    lent_static: u32,
    /// The arguments, by bit, whose borrows the output keeps for as long
    /// as it lives, as `view<'a>(items: &'a [Item]) -> impl Show + 'a`
    /// keeps `items`.
    lends: u32,
    /// The arguments, by bit, each a `&mut` of a value that keeps the
    /// receiver borrowed for as long as it lives, as `draw<'a>(&'a self,
    /// pass: &mut RenderPass<'a>)` keeps `self` in `pass`.
    keeps_receiver: u32,
    /// The output keeps the receiver borrowed for as long as it lives,
    /// as `controls.view()` of `view(&self) -> impl Widget<..>` keeps
    /// `controls`.
    lends_receiver: bool,
    /// A `macro_rules!` macro's source.
    rules: Option<crate::Shared<MacroRules>>,
    /// The proof-backed application this imported method stands for: its
    /// call reaches the application's own adapter.
    application: Option<[u8; 32]>,
    /// The trait's own method this imported impl member is an instance of,
    /// by its definition identity: each `into` core's blanket `Into` gives
    /// a type through a crate's `From` impls is `Into::into`.
    member: Option<[u8; 32]>,
    /// The trait whose impl this imported item is a member of, by its
    /// definition identity, the one its `ImplHeader` names it by: iced's
    /// `Catalog::default` of `impl Catalog for Theme`.
    trait_of: Option<[u8; 32]>,
    /// That trait's path when std declares it, as `core::default::Default`
    /// beside iced's `Catalog::default`: a call that names std's trait
    /// picks its member by it.
    #[cfg_attr(feature = "rust-import", serde(default))]
    std_trait: Option<ImmutableString>,
    /// The signature's parameters a method's receiver gives, in its type's
    /// argument order, by the impl's names for them, which may not be the
    /// type's: `impl<T> Trait for Wrapper<T>` calls `T` what `struct
    /// Wrapper<B>` calls `B`. Empty, the type's own names are the
    /// signature's.
    receiver_parameters: Box<[ImmutableString]>,
}

/// How an imported method's borrow guard output is reached: Rawr types the
/// call `&T` for a `Deref` guard and `&mut T` for a `DerefMut` one, whose
/// value at runtime is a place each read and store of calls the method
/// again (`crate::island::place`).
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Guard {
    /// Read through `Deref`: the call gives a copy of the target.
    Shared,
    /// Read and stored through `DerefMut`: the call gives a place.
    Mutable,
    /// An `Option<&T>` lent from the receiver: the call gives a copy of
    /// the target in `Some`, or `None`.
    OptionShared,
    /// An `Option<&mut T>` lent from the receiver: the call gives a place
    /// in `Some`, or `None`.
    OptionMutable,
}

/// What the scope frame an imported call opens holds borrowed while its
/// output lives (D558 tier 1).
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub enum Frame {
    /// What the call takes besides its receiver, which it borrows for the
    /// call alone, as `Parser::new(&text)` and jiff's `strftime(&self,
    /// format)` hold their `&str`.
    Inputs,
    /// The receiver, as quick-xml's `BytesStart::name(&self)` holds it.
    Receiver,
}

/// A deterministic proof of a host item's complete callable contract.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Fingerprint {
    path: ImmutableString,
    kind: Kind,
    receiver: Option<receiver::Mode>,
    signature: host::signature::Fingerprint,
    outcome: host::usage::Outcome,
    evaluation: host::usage::Evaluation,
    imported: Option<[u8; 32]>,
    guard: Option<Guard>,
    opens: Option<Frame>,
    lent_static: u32,
    lends: u32,
    keeps_receiver: u32,
    lends_receiver: bool,
    rules: Option<Box<[u8; 32]>>,
    application: Option<Box<[u8; 32]>>,
}

impl Definition {
    #[cfg(feature = "rust-import")]
    pub fn retained_bytes(&self) -> Option<usize> {
        let path = self
            .path
            .retained_bytes()?
            .checked_sub(std::mem::size_of::<host::path::Path>())?;
        let signature = self
            .signature
            .retained_bytes()?
            .checked_sub(std::mem::size_of::<host::signature::Definition>())?;
        let selector = self
            .imported
            .as_ref()
            .map_or(Some(0), ImportedSelector::retained_bytes)?;
        let std_trait = self.std_trait.as_ref().map_or(0, |path| path.len());
        std::mem::size_of::<Self>()
            .checked_add(path)?
            .checked_add(signature)?
            .checked_add(selector)?
            .checked_add(std_trait)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn fingerprint_retained_bytes(&self) -> Option<usize> {
        let signature = self
            .signature
            .fingerprint_retained_bytes()?
            .checked_sub(std::mem::size_of::<host::signature::Fingerprint>())?;
        std::mem::size_of::<Fingerprint>()
            .checked_add(self.path.display_len()?)?
            .checked_add(signature)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn try_clone(&self) -> Result<Self, host::Error> {
        Ok(Self {
            path: self.path.try_clone()?,
            kind: self.kind,
            receiver: self.receiver,
            signature: self.signature.try_clone()?,
            outcome: self.outcome,
            evaluation: self.evaluation,
            imported: self
                .imported
                .as_ref()
                .map(ImportedSelector::try_clone)
                .transpose()?,
            guard: self.guard,
            opens: self.opens,
            lent_static: self.lent_static,
            lends: self.lends,
            keeps_receiver: self.keeps_receiver,
            lends_receiver: self.lends_receiver,
            application: self.application,
            member: self.member,
            trait_of: self.trait_of,
            std_trait: self.std_trait.clone(),
            receiver_parameters: self.receiver_parameters.clone(),
            rules: self.rules.clone(),
        })
    }

    /// Declare a dependency's `macro_rules!` macro at `path`, from its
    /// `source`, its `$crate` reading as `krate`.
    pub fn macro_rules(
        path: impl Into<ImmutableString>,
        source: impl Into<ImmutableString>,
        krate: impl Into<ImmutableString>,
    ) -> Result<Self, host::Error> {
        Ok(Self {
            path: host::path::Path::parse(path)?,
            kind: Kind::MacroRules,
            receiver: None,
            signature: host::signature::Builder::new().finish(),
            outcome: host::usage::Outcome::Conservative,
            evaluation: host::usage::Evaluation::Required,
            imported: None,
            guard: None,
            opens: None,
            lent_static: 0,
            lends: 0,
            keeps_receiver: 0,
            lends_receiver: false,
            application: None,
            member: None,
            trait_of: None,
            std_trait: None,
            receiver_parameters: Box::default(),
            rules: Some(crate::Shared::new(MacroRules {
                source: source.into(),
                krate: krate.into(),
                rules: once_cell::sync::OnceCell::new(),
            })),
        })
    }

    /// A `macro_rules!` macro's source, for a [`Kind::MacroRules`] item.
    #[must_use]
    pub fn macro_rules_source(&self) -> Option<&MacroRules> {
        self.rules.as_deref()
    }

    /// Declare a typed value in a module namespace.
    pub fn value(
        path: impl Into<ImmutableString>,
        ty: host::type_ref::Type,
    ) -> Result<Self, host::Error> {
        let mut signature = host::signature::Builder::new();
        signature.output(ty);
        Ok(Self {
            path: host::path::Path::parse(path)?,
            kind: Kind::Value,
            receiver: None,
            signature: signature.finish(),
            outcome: host::usage::Outcome::Conservative,
            evaluation: host::usage::Evaluation::Required,
            imported: None,
            guard: None,
            opens: None,
            lent_static: 0,
            lends: 0,
            keeps_receiver: 0,
            lends_receiver: false,
            application: None,
            member: None,
            trait_of: None,
            std_trait: None,
            receiver_parameters: Box::default(),
            rules: None,
        })
    }

    /// Declare a typed value associated with a host type.
    pub fn associated_value(
        path: impl Into<ImmutableString>,
        ty: host::type_ref::Type,
    ) -> Result<Self, host::Error> {
        let mut signature = host::signature::Builder::new();
        signature.output(ty);
        Ok(Self {
            path: host::path::Path::parse(path)?,
            kind: Kind::AssociatedValue,
            receiver: None,
            signature: signature.finish(),
            outcome: host::usage::Outcome::Conservative,
            evaluation: host::usage::Evaluation::Required,
            imported: None,
            guard: None,
            opens: None,
            lent_static: 0,
            lends: 0,
            keeps_receiver: 0,
            lends_receiver: false,
            application: None,
            member: None,
            trait_of: None,
            std_trait: None,
            receiver_parameters: Box::default(),
            rules: None,
        })
    }

    /// Declare a free function in a module namespace.
    pub fn function(
        path: impl Into<ImmutableString>,
        signature: host::signature::Definition,
    ) -> Result<Self, host::Error> {
        Ok(Self {
            path: host::path::Path::parse(path)?,
            kind: Kind::Function,
            receiver: None,
            signature,
            outcome: host::usage::Outcome::Conservative,
            evaluation: host::usage::Evaluation::Required,
            imported: None,
            guard: None,
            opens: None,
            lent_static: 0,
            lends: 0,
            keeps_receiver: 0,
            lends_receiver: false,
            application: None,
            member: None,
            trait_of: None,
            std_trait: None,
            receiver_parameters: Box::default(),
            rules: None,
        })
    }

    /// Declare a compiler-provided function in a module namespace.
    pub fn intrinsic_function(
        path: impl Into<ImmutableString>,
        signature: host::signature::Definition,
    ) -> Result<Self, host::Error> {
        Ok(Self {
            path: host::path::Path::parse(path)?,
            kind: Kind::IntrinsicFunction,
            receiver: None,
            signature,
            outcome: host::usage::Outcome::Conservative,
            evaluation: host::usage::Evaluation::Required,
            imported: None,
            guard: None,
            opens: None,
            lent_static: 0,
            lends: 0,
            keeps_receiver: 0,
            lends_receiver: false,
            application: None,
            member: None,
            trait_of: None,
            std_trait: None,
            receiver_parameters: Box::default(),
            rules: None,
        })
    }

    /// Declare a compiler-provided bracketed list-builder macro.
    ///
    /// The signature must declare exactly one positional type. That type is
    /// repeated for every comma-separated element inside `![...]`.
    pub fn intrinsic_macro(
        path: impl Into<ImmutableString>,
        signature: host::signature::Definition,
    ) -> Result<Self, host::Error> {
        Ok(Self {
            path: host::path::Path::parse(path)?,
            kind: Kind::IntrinsicMacro,
            receiver: None,
            signature,
            outcome: host::usage::Outcome::Conservative,
            evaluation: host::usage::Evaluation::Required,
            imported: None,
            guard: None,
            opens: None,
            lent_static: 0,
            lends: 0,
            keeps_receiver: 0,
            lends_receiver: false,
            application: None,
            member: None,
            trait_of: None,
            std_trait: None,
            receiver_parameters: Box::default(),
            rules: None,
        })
    }

    /// Declare a receiver-free function associated with a host type.
    pub fn associated_function(
        path: impl Into<ImmutableString>,
        signature: host::signature::Definition,
    ) -> Result<Self, host::Error> {
        Ok(Self {
            path: host::path::Path::parse(path)?,
            kind: Kind::AssociatedFunction,
            receiver: None,
            signature,
            outcome: host::usage::Outcome::Conservative,
            evaluation: host::usage::Evaluation::Required,
            imported: None,
            guard: None,
            opens: None,
            lent_static: 0,
            lends: 0,
            keeps_receiver: 0,
            lends_receiver: false,
            application: None,
            member: None,
            trait_of: None,
            std_trait: None,
            receiver_parameters: Box::default(),
            rules: None,
        })
    }

    /// Declare a method and its receiver mode.
    pub fn method(
        path: impl Into<ImmutableString>,
        receiver: receiver::Mode,
        signature: host::signature::Definition,
    ) -> Result<Self, host::Error> {
        Ok(Self {
            path: host::path::Path::parse(path)?,
            kind: Kind::Method,
            receiver: Some(receiver),
            signature,
            outcome: host::usage::Outcome::Conservative,
            evaluation: host::usage::Evaluation::Required,
            imported: None,
            guard: None,
            opens: None,
            lent_static: 0,
            lends: 0,
            keeps_receiver: 0,
            lends_receiver: false,
            application: None,
            member: None,
            trait_of: None,
            std_trait: None,
            receiver_parameters: Box::default(),
            rules: None,
        })
    }

    /// Declare a compiler-provided method and its receiver mode.
    pub fn intrinsic_method(
        path: impl Into<ImmutableString>,
        receiver: receiver::Mode,
        signature: host::signature::Definition,
    ) -> Result<Self, host::Error> {
        Ok(Self {
            path: host::path::Path::parse(path)?,
            kind: Kind::IntrinsicMethod,
            receiver: Some(receiver),
            signature,
            outcome: host::usage::Outcome::Conservative,
            evaluation: host::usage::Evaluation::Required,
            imported: None,
            guard: None,
            opens: None,
            lent_static: 0,
            lends: 0,
            keeps_receiver: 0,
            lends_receiver: false,
            application: None,
            member: None,
            trait_of: None,
            std_trait: None,
            receiver_parameters: Box::default(),
            rules: None,
        })
    }

    /// Return the canonical qualified item path.
    #[must_use]
    pub fn path(&self) -> String {
        self.path.to_string()
    }

    /// Return this item's semantic kind.
    #[must_use]
    pub const fn kind(&self) -> Kind {
        self.kind
    }

    /// Return the receiver mode when this item is a method.
    #[must_use]
    pub const fn receiver(&self) -> Option<receiver::Mode> {
        self.receiver
    }

    /// Return the complete typed signature.
    #[must_use]
    pub const fn signature(&self) -> &host::signature::Definition {
        &self.signature
    }

    /// Permit discarding the exact value produced by this item.
    #[must_use]
    pub fn discardable(mut self) -> Self {
        self.outcome = host::usage::Outcome::Discardable;
        self
    }

    /// Permit omitting this exact producer when its output is discarded.
    #[must_use]
    pub fn elidable(mut self) -> Self {
        self.evaluation = host::usage::Evaluation::Elidable;
        self
    }

    /// Return this item's exact produced-value usage outcome.
    #[must_use]
    pub const fn outcome(&self) -> host::usage::Outcome {
        self.outcome
    }

    /// Return whether this exact producer may be omitted when discarded.
    #[must_use]
    pub const fn evaluation(&self) -> host::usage::Evaluation {
        self.evaluation
    }

    #[cfg(feature = "rust-import")]
    pub fn imported(mut self, selector: rawr_identity::Selector) -> Self {
        self.imported = Some(selector);
        self
    }

    pub const fn imported_identity(&self) -> Option<&ImportedSelector> {
        self.imported.as_ref()
    }

    /// This imported method as one proof-backed application.
    #[cfg(feature = "rust-import")]
    pub fn applied(mut self, identity: [u8; 32]) -> Self {
        self.application = Some(identity);
        self
    }

    /// This imported impl member as an instance of the trait's own method
    /// whose definition identity is `member`.
    #[cfg(feature = "rust-import")]
    pub fn instancing(mut self, member: Option<[u8; 32]>) -> Self {
        self.member = member;
        self
    }

    /// This imported item as a member of an impl of the trait whose
    /// definition identity is `trait_of`.
    #[cfg(feature = "rust-import")]
    pub fn implementing(mut self, trait_of: Option<[u8; 32]>) -> Self {
        self.trait_of = trait_of;
        self
    }

    /// This imported trait impl member's trait as std's `path`, as
    /// `core::default::Default`.
    #[cfg(feature = "rust-import")]
    pub fn implementing_std(mut self, path: Option<ImmutableString>) -> Self {
        self.std_trait = path;
        self
    }

    /// This imported method with `names`, its signature's parameters its
    /// receiver's type arguments give, in their order.
    #[cfg(feature = "rust-import")]
    pub fn receiving(mut self, names: Box<[ImmutableString]>) -> Self {
        self.receiver_parameters = names;
        self
    }

    /// The signature's parameters the receiver's type arguments give, in
    /// their order, when the item names them; otherwise the type's own
    /// parameters are.
    #[cfg(feature = "rust-import")]
    pub fn receiver_parameters(&self) -> Option<&[ImmutableString]> {
        (!self.receiver_parameters.is_empty()).then_some(&*self.receiver_parameters)
    }

    /// The trait's own method this imported impl member is an instance of,
    /// when the trait declares it.
    #[cfg(feature = "rust-import")]
    pub const fn trait_member(&self) -> Option<&[u8; 32]> {
        self.member.as_ref()
    }

    /// The trait whose impl this imported item is a member of, when it is
    /// a trait impl's.
    #[cfg(feature = "rust-import")]
    pub const fn trait_of(&self) -> Option<&[u8; 32]> {
        self.trait_of.as_ref()
    }

    /// The std path of the trait whose impl this imported item is a member
    /// of, when std declares it.
    #[cfg(feature = "rust-import")]
    pub fn std_trait(&self) -> Option<&str> {
        self.std_trait.as_deref()
    }

    /// The proof-backed application this item stands for, when it is one.
    #[cfg(feature = "rust-import")]
    pub const fn application(&self) -> Option<&[u8; 32]> {
        self.application.as_ref()
    }

    /// The item's output is a borrow guard reached as `guard` says.
    #[cfg(feature = "rust-import")]
    pub fn guarded(mut self, guard: Option<Guard>) -> Self {
        self.guard = guard;
        self
    }

    /// How the item's borrow guard output is reached, when it gives one.
    pub const fn guard(&self) -> Option<Guard> {
        self.guard
    }

    /// The item's output borrows what the call takes, as `scope` says
    /// (D558 tier 1).
    #[cfg(feature = "rust-import")]
    pub fn opening(mut self, scope: Option<rawr_identity::signature::Scope>) -> Self {
        use rawr_identity::signature::Scope;
        self.opens = scope.map(|scope| match scope {
            Scope::Opens | Scope::Lends => Frame::Inputs,
            Scope::Borrows => Frame::Receiver,
        });
        self
    }

    /// Whether the call opens a scope frame (D558 tier 1).
    pub const fn opens(&self) -> bool {
        self.opens.is_some()
    }

    /// What the scope frame the call opens holds borrowed, when it opens
    /// one.
    pub const fn frame(&self) -> Option<Frame> {
        self.opens
    }

    /// The arguments, by bit, that only a borrow at `'static` fills.
    #[cfg(feature = "rust-import")]
    pub fn lending_static(mut self, arguments: u32) -> Self {
        self.lent_static = arguments;
        self
    }

    /// The arguments, by bit, whose borrows the output keeps.
    #[cfg(feature = "rust-import")]
    pub fn lending(mut self, arguments: u32) -> Self {
        self.lends = arguments;
        self
    }

    /// The arguments, by bit, whose `&mut` value keeps the receiver
    /// borrowed for as long as it lives.
    #[cfg(feature = "rust-import")]
    pub fn keeping_receiver(mut self, arguments: u32) -> Self {
        self.keeps_receiver = arguments;
        self
    }

    /// Whether the `&mut` argument at `index` keeps the receiver borrowed
    /// for as long as the value it refers to lives.
    pub const fn keeps_receiver(&self, index: usize) -> bool {
        index < 32 && self.keeps_receiver & (1 << index) != 0
    }

    /// The output keeps the receiver borrowed for as long as it lives, as
    /// `view(&self) -> impl Widget<..>` of edition 2024 does.
    #[cfg(feature = "rust-import")]
    pub fn lending_receiver(mut self, lends: bool) -> Self {
        self.lends_receiver = lends;
        self
    }

    /// Whether the output keeps the receiver borrowed for as long as it
    /// lives.
    pub const fn lends_receiver(&self) -> bool {
        self.lends_receiver
    }

    /// Whether the output keeps the borrows of the argument at `index`.
    pub const fn lends(&self, index: usize) -> bool {
        index < 32 && self.lends & (1 << index) != 0
    }

    /// Whether only a borrow at `'static` fills the argument at `index`.
    pub const fn lent_static(&self, index: usize) -> bool {
        index < 32 && self.lent_static & (1 << index) != 0
    }

    #[cfg(feature = "rust-import")]
    pub fn imported_path_len(&self) -> Option<usize> {
        self.imported.as_ref()?;
        self.path.display_len()
    }

    /// Produce this item's deterministic exact contract proof.
    #[must_use]
    pub fn fingerprint(&self) -> Fingerprint {
        #[cfg(feature = "rust-import")]
        let imported = self
            .imported
            .as_ref()
            .map(|selector| selector.fingerprint());
        #[cfg(not(feature = "rust-import"))]
        let imported = None;
        Fingerprint {
            path: self.path.to_string().into(),
            kind: self.kind,
            receiver: self.receiver,
            signature: self.signature.fingerprint(),
            outcome: self.outcome,
            evaluation: self.evaluation,
            imported,
            guard: self.guard,
            opens: self.opens,
            lent_static: self.lent_static,
            lends: self.lends,
            keeps_receiver: self.keeps_receiver,
            lends_receiver: self.lends_receiver,
            application: self.application.map(Box::new),
            rules: self.rules.as_deref().map(|rules| Box::new(rules.digest())),
        }
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn try_fingerprint(&self) -> Result<Fingerprint, host::Error> {
        Ok(Fingerprint {
            path: self.path.to_string().into(),
            kind: self.kind,
            receiver: self.receiver,
            signature: self.signature.try_fingerprint()?,
            outcome: self.outcome,
            evaluation: self.evaluation,
            imported: self.imported.as_ref().map(ImportedSelector::fingerprint),
            guard: self.guard,
            opens: self.opens,
            lent_static: self.lent_static,
            lends: self.lends,
            keeps_receiver: self.keeps_receiver,
            lends_receiver: self.lends_receiver,
            application: self.application.map(Box::new),
            rules: self.rules.as_deref().map(|rules| Box::new(rules.digest())),
        })
    }

    pub(crate) fn resolve(
        &self,
        root: &host::path::Path,
        declared: &dyn host::declared::Declared,
    ) -> Result<Self, host::Error> {
        let path = host::path::Path::qualify(root, &self.path);
        let parent = path.parent().unwrap_or_else(|| root.clone());
        let parent_is_root = &parent == root;

        match self.kind {
            Kind::Value | Kind::Function | Kind::IntrinsicFunction => {
                if !parent_is_root && !declared.module(&parent) {
                    return Err(host::Error::MissingFacadeModule {
                        path: path.to_string().into(),
                        module: parent.to_string().into(),
                    });
                }
            }
            Kind::IntrinsicMacro | Kind::MacroRules => {
                if !parent_is_root && !declared.module(&parent) && declared.ty(&parent).is_none() {
                    return Err(host::Error::MissingFacadeModule {
                        path: path.to_string().into(),
                        module: parent.to_string().into(),
                    });
                }
            }
            Kind::AssociatedValue
            | Kind::AssociatedFunction
            | Kind::Method
            | Kind::IntrinsicMethod => {
                if declared.ty(&parent).is_none() {
                    return Err(host::Error::InvalidAssociatedOwner {
                        item: path.to_string().into(),
                        owner: parent.to_string().into(),
                    });
                }
            }
        }

        if self.kind == Kind::IntrinsicMacro && self.signature.parameters().len() != 1 {
            return Err(host::Error::InvalidIntrinsicMacroSignature {
                item: path.to_string().into(),
                actual: self.signature.parameters().len(),
            });
        }

        if self.evaluation == host::usage::Evaluation::Elidable
            && (self.outcome != host::usage::Outcome::Discardable
                || self.receiver.is_some()
                || !self.signature.parameters().is_empty())
        {
            return Err(host::Error::InvalidElidableSignature {
                item: path.to_string().into(),
            });
        }

        Ok(Self {
            signature: self.signature.resolve(root, declared, &path)?,
            path,
            kind: self.kind,
            receiver: self.receiver,
            outcome: self.outcome,
            evaluation: self.evaluation,
            #[cfg(feature = "rust-import")]
            imported: self
                .imported
                .as_ref()
                .map(rawr_identity::Selector::try_clone)
                .transpose()
                .map_err(|_| host::Error::Allocation)?,
            #[cfg(not(feature = "rust-import"))]
            imported: self.imported.clone(),
            guard: self.guard,
            opens: self.opens,
            lent_static: self.lent_static,
            lends: self.lends,
            keeps_receiver: self.keeps_receiver,
            lends_receiver: self.lends_receiver,
            application: self.application,
            member: self.member,
            trait_of: self.trait_of,
            std_trait: self.std_trait.clone(),
            receiver_parameters: self.receiver_parameters.clone(),
            rules: self.rules.clone(),
        })
    }

    #[cfg(feature = "rust-import")]
    pub fn resolve_imported<A: host::ImportAllocation + ?Sized>(
        mut self,
        root: &host::path::Path,
        declared: &dyn host::declared::Declared,
        allocation: &mut A,
    ) -> Result<Self, host::Error> {
        let relative = self.path;
        let path = host::path::Path::qualify_imported(root, relative, allocation)?;
        let parent = path.parent().unwrap_or_else(|| root.clone());
        let parent_is_root = &parent == root;
        // An alias that passes its parameters on to a type has that type's
        // associated functions, as iced's `widget::Text::new`.
        let alias_function = matches!(self.kind, Kind::AssociatedFunction | Kind::AssociatedValue)
            && declared.type_alias(&parent);
        // A trait impl's segment in its writing crate's table holds the
        // impl's items as the type it extends would (D1209.2).
        let extension = declared.extension(&parent);

        match self.kind {
            Kind::Value | Kind::Function | Kind::IntrinsicFunction => {
                if !parent_is_root && !declared.module(&parent) {
                    return Err(host::Error::MissingFacadeModule {
                        path: path.to_string().into(),
                        module: parent.to_string().into(),
                    });
                }
            }
            Kind::IntrinsicMacro | Kind::MacroRules => {
                if !parent_is_root && !declared.module(&parent) && declared.ty(&parent).is_none() {
                    return Err(host::Error::MissingFacadeModule {
                        path: path.to_string().into(),
                        module: parent.to_string().into(),
                    });
                }
            }
            Kind::AssociatedValue
            | Kind::AssociatedFunction
            | Kind::Method
            | Kind::IntrinsicMethod => {
                if !alias_function && !extension && declared.ty(&parent).is_none() {
                    return Err(host::Error::InvalidAssociatedOwner {
                        item: path.to_string().into(),
                        owner: parent.to_string().into(),
                    });
                }
            }
        }

        if self.kind == Kind::IntrinsicMacro && self.signature.parameters().len() != 1 {
            return Err(host::Error::InvalidIntrinsicMacroSignature {
                item: path.to_string().into(),
                actual: self.signature.parameters().len(),
            });
        }
        if self.evaluation == host::usage::Evaluation::Elidable
            && (self.outcome != host::usage::Outcome::Discardable
                || self.receiver.is_some()
                || !self.signature.parameters().is_empty())
        {
            return Err(host::Error::InvalidElidableSignature {
                item: path.to_string().into(),
            });
        }

        self.signature = self
            .signature
            .resolve_imported(root, declared, &path, allocation)?;
        self.path = path;
        Ok(self)
    }

    pub const fn path_ref(&self) -> &host::path::Path {
        &self.path
    }
}

impl Fingerprint {
    /// The path the item's facade spells it by.
    #[cfg(feature = "rust-import")]
    pub(crate) fn path(&self) -> &str {
        &self.path
    }

    /// The digest of the crate's selector of the item, which names its
    /// definition whichever path reaches it.
    #[cfg(feature = "rust-import")]
    pub(crate) const fn imported(&self) -> Option<&[u8; 32]> {
        self.imported.as_ref()
    }

    /// The proof-backed application the item stands for, when it is one.
    #[cfg(feature = "rust-import")]
    pub fn application(&self) -> Option<&[u8; 32]> {
        self.application.as_deref()
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn retained_bytes(&self) -> Option<usize> {
        let signature = self
            .signature
            .retained_bytes()?
            .checked_sub(std::mem::size_of::<host::signature::Fingerprint>())?;
        std::mem::size_of::<Self>()
            .checked_add(self.path.len())?
            .checked_add(signature)
    }
}

impl crate::digest::Write for Fingerprint {
    fn write(&self, writer: &mut crate::digest::Writer) -> Result<(), crate::digest::Error> {
        use crate::digest::write_receiver;

        writer.tag(0x2500);
        writer.tag(0x2501);
        writer.text(&self.path);
        writer.tag(0x2502);
        writer.tag(match self.kind {
            Kind::Value => 0x2511,
            Kind::AssociatedValue => 0x2512,
            Kind::Function => 0x2513,
            Kind::IntrinsicFunction => 0x2514,
            Kind::IntrinsicMacro => 0x2515,
            Kind::IntrinsicMethod => 0x2516,
            Kind::AssociatedFunction => 0x2517,
            Kind::Method => 0x2518,
            Kind::MacroRules => 0x251b,
        });
        writer.tag(0x2503);
        write_receiver(writer, self.receiver);
        writer.tag(0x2504);
        self.signature.write(writer)?;
        writer.tag(0x2505);
        writer.tag(match self.outcome {
            host::usage::Outcome::Conservative => 0x2521,
            host::usage::Outcome::Discardable => 0x2522,
        });
        writer.tag(0x2506);
        writer.tag(match self.evaluation {
            host::usage::Evaluation::Required => 0x2531,
            host::usage::Evaluation::Elidable => 0x2532,
        });
        writer.tag(0x2508);
        match self.imported {
            Some(identity) => {
                writer.tag(0x2551);
                writer.bytes(&identity);
            }
            None => writer.tag(0x2552),
        }
        // A borrow guard's output, only when there is one, so other items
        // keep their digests.
        if let Some(guard) = self.guard {
            writer.tag(0x2509);
            writer.tag(match guard {
                Guard::Shared => 0x2561,
                Guard::Mutable => 0x2562,
                Guard::OptionShared => 0x2563,
                Guard::OptionMutable => 0x2564,
            });
        }
        match self.opens {
            Some(Frame::Inputs) => writer.tag(0x2563),
            Some(Frame::Receiver) => {
                writer.tag(0x2563);
                writer.tag(0x2565);
            }
            None => {}
        }
        if let Some(rules) = &self.rules {
            writer.tag(0x250a);
            writer.bytes(&**rules);
        }
        Ok(())
    }
}
