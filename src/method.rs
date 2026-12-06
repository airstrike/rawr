//! Stable method signatures and generation-local resolved definitions.

use crate::resolve;
use rawr_runtime::resolved;
use rawr_runtime::{item, program, receiver, signature, type_def, ImmutableString, Span};

/// A generation-local resolved method identifier.
///
/// Stable method identity uses [`item::Key`]; this dense ID never enters a
/// persistent script value.
///
/// ```compile_fail
/// let _ = rawr::method::Id(0);
/// ```
#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Serialize))]
pub struct Id(usize);

impl Id {
    pub(crate) const fn from_index(index: usize) -> Self {
        Self(index)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) const fn index(self) -> usize {
        self.0
    }
}

impl std::fmt::Debug for Id {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        item::numbered(formatter, "Id", self.0)
    }
}

/// One completely resolved inherent method in a compilation generation.
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Serialize))]
pub(crate) struct Definition {
    id: Id,
    key: item::Key,
    fingerprint: signature::Fingerprint,
    owner: type_def::Id,
    owner_identity: type_def::Identity,
    owner_schema: program::schema::Fingerprint,
    owner_name: ImmutableString,
    source: program::source::Id,
    /// The function's `pub` marker, which says where it is visible.
    visibility: Option<item::Visibility>,
    name: rawr_runtime::item::Name,
    receiver: Option<receiver::Mode>,
    receiver_span: Option<Span>,
    /// `mut self`: the owned receiver binding is mutable.
    receiver_mutable: bool,
    /// Whether the receiver is `self: Box<Self>`, which takes the box
    /// itself: the body's `self` is a `Box` of the owner, and a call's
    /// receiver is one.
    receiver_boxed: bool,
    parameters: Box<[resolve::item::Parameter]>,
    output: resolved::Type,
    body: Span,
    /// `Some(T)` for `from` in `impl From<T> for Owner`.
    conversion: Option<resolved::Type>,
    /// The trait of the `impl Trait for Owner` this function belongs to.
    trait_: Option<ImmutableString>,
    /// The trait's type arguments: `i64` of `impl Convert<i64> for Owner`.
    trait_arguments: Box<[resolved::Type]>,
    /// This function is the trait's default body, which the impl receives.
    trait_default: bool,
    /// An associated `const NAME: T = value;`, used as `Type::NAME`.
    constant: bool,
    /// `async fn`: the body runs as an `async move` block.
    asynchronous: bool,
    /// The value of such a constant when it is one integer literal, as an
    /// array length (`[T; Self::N]`) names it.
    integer: Option<rawr_runtime::INT>,
    /// The value of such a constant when its initializer is a constant
    /// expression of literals alone, as a pattern matches it.
    value: Option<rawr_runtime::item::constant::Value>,
    /// The impl's generic parameters, then the method's own.
    generics: Box<[resolve::item::Generic]>,
    /// The type parameters native code fills (`opaque`).
    opaque: std::collections::BTreeMap<ImmutableString, ImmutableString>,
    /// The parameter written `&mut fmt::Formatter` (`formatter`).
    formatter: Option<ImmutableString>,
    /// How many of `generics` are the impl's.
    impl_generics: usize,
    /// The owner's type arguments in the impl header: `T` of `impl<T> Pair<T>`.
    owner_arguments: Box<[resolved::Type]>,
    /// Where the impl header writes its self type: `S<T>` of `impl<T>
    /// S<T>`.
    owner_span: Span,
    /// The owner type of an impl for a builtin type (`i64`, `Vec<T>`);
    /// `owner` is then `type_def::Id::builtin`.
    builtin_owner: Option<resolved::Type>,
    /// The impl's Self type where it is a reference to the owner: `&Point`
    /// of `impl Describe for &Point`, an impl of `Point`'s.
    reference_self: Option<resolved::Type>,
    /// The text `body` spans when it is not its source's: the declaration
    /// of a facade trait (iced's `canvas::Program`) whose default body this is.
    body_text: Option<ImmutableString>,
    /// What the borrow checker reads of the signature's lifetimes.
    lifetimes: resolve::item::Lifetimes,
}

#[allow(dead_code)]
impl Definition {
    pub(crate) fn new(
        id: Id,
        key: item::Key,
        owner: &type_def::Definition,
        function: &resolve::item::Function,
        source: program::source::Id,
    ) -> Self {
        let receiver = function.receiver.as_ref().map(|receiver| match receiver {
            rawr_runtime::item::Receiver::Shared(_) => receiver::Mode::Shared,
            rawr_runtime::item::Receiver::Mutable(_) => receiver::Mode::Mutable,
            rawr_runtime::item::Receiver::Owned(_)
            | rawr_runtime::item::Receiver::OwnedMutable(_)
            | rawr_runtime::item::Receiver::Boxed { .. } => receiver::Mode::Owned,
        });
        let receiver_span = function
            .receiver
            .as_ref()
            .map(rawr_runtime::item::Receiver::span);
        let receiver_mutable = matches!(
            function.receiver,
            Some(
                rawr_runtime::item::Receiver::OwnedMutable(_)
                    | rawr_runtime::item::Receiver::Boxed { mutable: true, .. }
            )
        );
        let receiver_boxed = matches!(
            function.receiver,
            Some(rawr_runtime::item::Receiver::Boxed { .. })
        );
        let output = function
            .output
            .clone()
            .unwrap_or(resolved::Type::Unit(function.body.span));
        let owner_identity = type_def::Identity::Script(owner.key().clone());
        let fingerprint = signature::Fingerprint::function(
            true,
            receiver,
            function.parameters.iter().map(|parameter| &parameter.ty),
            function.output.as_ref(),
        );

        Self {
            id,
            key,
            fingerprint,
            owner: owner.id(),
            owner_identity,
            owner_schema: owner.schema().clone(),
            owner_name: owner.name().into(),
            source,
            visibility: function.header.visibility.clone(),
            name: function.name.clone(),
            receiver,
            receiver_span,
            receiver_mutable,
            receiver_boxed,
            parameters: function.parameters.clone(),
            output,
            body: function.body.span,
            conversion: None,
            trait_: None,
            trait_arguments: Box::default(),
            trait_default: false,
            constant: function.body.constant,
            asynchronous: function.body.asynchronous,
            integer: function
                .body
                .syntax
                .integer()
                .filter(|_| function.body.constant),
            value: function
                .body
                .syntax
                .constant(&mut |_| None)
                .filter(|_| function.body.constant),
            generics: function.generics.clone(),
            opaque: function
                .opaque
                .iter()
                .map(|generic| (generic.name.clone(), generic.path.clone()))
                .collect(),
            formatter: function.formatter.clone(),
            impl_generics: 0,
            owner_arguments: Box::default(),
            owner_span: Span::NONE,
            builtin_owner: None,
            reference_self: None,
            body_text: None,
            lifetimes: function.lifetimes.clone(),
        }
    }

    /// This default body read from its facade trait's `declaration`.
    pub(crate) fn with_body_text(mut self, declaration: ImmutableString) -> Self {
        self.body_text = Some(declaration);
        self
    }

    /// The text `body` spans when it is not its source's.
    pub(crate) fn body_text(&self) -> Option<&str> {
        self.body_text.as_deref()
    }

    /// This function in an impl for the builtin type `owner`.
    pub(crate) fn for_builtin(mut self, owner: resolved::Type) -> Self {
        self.builtin_owner = Some(owner);
        self
    }

    /// The owner type of an impl for a builtin type.
    pub(crate) const fn builtin_owner(&self) -> Option<&resolved::Type> {
        self.builtin_owner.as_ref()
    }

    /// This function of an impl whose Self type `self_ty` is a reference to
    /// the owner (`impl Describe for &Point`).
    pub(crate) fn for_reference(mut self, self_ty: resolved::Type) -> Self {
        self.reference_self = Some(self_ty);
        self
    }

    /// The impl's Self type where it is a reference to the owner.
    pub(crate) const fn reference_self(&self) -> Option<&resolved::Type> {
        self.reference_self.as_ref()
    }

    /// This method in `impl<generics> Owner<owner_arguments>`, the self
    /// type written at `owner_span`.
    pub(crate) fn in_generic_impl(
        mut self,
        impl_generics: &[resolve::item::Generic],
        owner_arguments: Box<[resolved::Type]>,
        owner_span: Span,
    ) -> Self {
        let mut generics = impl_generics.to_vec();
        // `where T: AsRef<str>` on a method of `impl<T>` bounds the impl's
        // `T` inside the method, as rustc reads it. The lifted parameter
        // stays, so a call checks the bound where it checks the method's.
        for own in &self.generics {
            if let Some(bounded) = generics
                .iter_mut()
                .find(|generic| own.fixed.as_ref().is_some_and(|ty| names(ty, generic)))
            {
                bound_further(bounded, own);
            }
        }
        generics.extend(self.generics.iter().cloned());
        self.generics = generics.into_boxed_slice();
        self.impl_generics = impl_generics.len();
        self.owner_arguments = owner_arguments;
        self.owner_span = owner_span;
        self
    }

    /// The impl's generic parameters, then the method's own.
    pub(crate) fn generics(&self) -> &[resolve::item::Generic] {
        &self.generics
    }

    /// The parameter written `&mut fmt::Formatter`, which the body writes
    /// into as a `fmt` body does.
    pub(crate) fn formatter(&self) -> Option<&ImmutableString> {
        self.formatter.as_ref()
    }

    /// Each type parameter of a dependency's trait method native code fills,
    /// by name, with the host path of its opaque type (#593).
    pub(crate) fn opaque(&self) -> &std::collections::BTreeMap<ImmutableString, ImmutableString> {
        &self.opaque
    }

    /// The method's own generic parameters, which its turbofish names.
    pub(crate) fn own_generics(&self) -> &[resolve::item::Generic] {
        &self.generics[self.impl_generics..]
    }

    /// Where the impl header writes its self type.
    pub(crate) const fn owner_span(&self) -> Span {
        self.owner_span
    }

    /// The owner's type arguments in the impl header.
    pub(crate) fn owner_arguments(&self) -> &[resolved::Type] {
        &self.owner_arguments
    }

    /// This method as `from` of `impl From<source> for Owner`.
    pub(crate) fn with_conversion(mut self, source: resolved::Type) -> Self {
        self.conversion = Some(source);
        self
    }

    /// This function as a member of `impl trait_ for Owner`.
    pub(crate) fn with_trait(mut self, trait_: ImmutableString) -> Self {
        self.trait_ = Some(trait_);
        self
    }

    /// The trait's type arguments in `impl Trait<arguments> for Owner`.
    pub(crate) fn with_trait_arguments(mut self, arguments: Box<[resolved::Type]>) -> Self {
        self.trait_arguments = arguments;
        self
    }

    /// The type arguments of the trait this function's impl implements.
    pub(crate) fn trait_arguments(&self) -> &[resolved::Type] {
        &self.trait_arguments
    }

    /// This function as the trait's default body for the impl's owner.
    pub(crate) fn into_trait_default(mut self) -> Self {
        self.trait_default = true;
        self
    }

    /// Whether this is an associated const, used without call parentheses.
    pub(crate) const fn constant(&self) -> bool {
        self.constant
    }

    pub(crate) const fn asynchronous(&self) -> bool {
        self.asynchronous
    }

    /// An integer-literal associated constant's value.
    pub(crate) const fn integer(&self) -> Option<rawr_runtime::INT> {
        self.integer
    }

    /// An associated constant's value, of an initializer of literals.
    pub(crate) const fn value(&self) -> Option<rawr_runtime::item::constant::Value> {
        self.value
    }

    /// The trait whose default body this function is, when it is one.
    pub(crate) fn trait_default(&self) -> Option<&ImmutableString> {
        self.trait_.as_ref().filter(|_| self.trait_default)
    }

    /// The trait whose impl this function belongs to.
    pub(crate) fn trait_name(&self) -> Option<&ImmutableString> {
        self.trait_.as_ref()
    }

    /// `T` of the `impl From<T>` this method is `from` of.
    pub(crate) const fn conversion(&self) -> Option<&resolved::Type> {
        self.conversion.as_ref()
    }

    pub(crate) const fn id(&self) -> Id {
        self.id
    }

    pub(crate) fn key(&self) -> &item::Key {
        &self.key
    }

    /// This method keyed as `key`, its impl's Self type in its name, where
    /// another impl's method has its key (`resolve::key_by_self_type`).
    pub(crate) fn rekey(&mut self, key: item::Key) {
        self.key = key;
    }

    pub(crate) fn fingerprint(&self) -> &signature::Fingerprint {
        &self.fingerprint
    }

    pub(crate) const fn owner(&self) -> type_def::Id {
        self.owner
    }

    pub(crate) fn owner_identity(&self) -> &type_def::Identity {
        &self.owner_identity
    }

    pub(crate) fn owner_schema(&self) -> &program::schema::Fingerprint {
        &self.owner_schema
    }

    pub(crate) fn owner_name(&self) -> &str {
        &self.owner_name
    }

    pub(crate) const fn source(&self) -> program::source::Id {
        self.source
    }

    pub(crate) const fn visibility(&self) -> Option<&item::Visibility> {
        self.visibility.as_ref()
    }

    pub(crate) fn name(&self) -> &str {
        &self.name.text
    }

    pub(crate) const fn name_span(&self) -> Span {
        self.name.span
    }

    pub(crate) const fn receiver(&self) -> Option<receiver::Mode> {
        self.receiver
    }

    pub(crate) const fn receiver_span(&self) -> Option<Span> {
        self.receiver_span
    }

    pub(crate) const fn receiver_mutable(&self) -> bool {
        self.receiver_mutable
    }

    /// Whether the receiver is `self: Box<Self>`.
    pub(crate) const fn receiver_boxed(&self) -> bool {
        self.receiver_boxed
    }

    pub(crate) fn parameters(&self) -> &[resolve::item::Parameter] {
        &self.parameters
    }

    /// What the borrow checker reads of the signature's lifetimes.
    pub(crate) const fn lifetimes(&self) -> &resolve::item::Lifetimes {
        &self.lifetimes
    }

    pub(crate) const fn output(&self) -> &resolved::Type {
        &self.output
    }

    /// Name the hidden type of an opaque `impl Trait` output, as its body
    /// revealed it (`Program::reveal_output`); the signature then has it.
    #[cfg(feature = "rust-import")]
    pub(crate) fn reveal_output(&mut self, output: resolved::Type) {
        self.fingerprint = signature::Fingerprint::function(
            true,
            self.receiver,
            self.parameters.iter().map(|parameter| &parameter.ty),
            Some(&output),
        );
        let written = std::mem::replace(&mut self.output, output);
        self.lifetimes.written_output = Some(Box::new(written));
    }

    pub(crate) const fn body(&self) -> Span {
        self.body
    }

    /// This method's instance named `name` at `id` and `key`, compiled for
    /// one instantiation of its generic parameters (D629): `substitute`
    /// writes each type of its signature at that instantiation, and the
    /// instance has no generic parameters of its own. Its body reads them
    /// as those types (the lowering's `Instances::types`).
    pub(crate) fn instance(
        &self,
        id: Id,
        key: item::Key,
        name: ImmutableString,
        substitute: impl Fn(&resolved::Type) -> resolved::Type,
    ) -> Self {
        let mut instance = self.clone();
        instance.id = id;
        instance.key = key;
        instance.name.text = name;
        if instance.lifetimes.written_parameters.is_none() {
            instance.lifetimes.written_parameters = Some(
                self.parameters
                    .iter()
                    .map(|parameter| parameter.ty.clone())
                    .collect(),
            );
        }
        for parameter in instance.parameters.iter_mut() {
            parameter.ty = substitute(&parameter.ty);
        }
        instance.output = substitute(&instance.output);
        // Elision reads the template's output, as rustc reads the generic
        // signature: a type argument that holds a borrow, as a crate's
        // opaque widget at `'a` does in `fn padded(self) -> Column<W>`,
        // is still the parameter's.
        if instance.lifetimes.written_output.is_none() {
            instance.lifetimes.written_output = Some(Box::new(self.output.clone()));
        }
        instance.owner_arguments = instance.owner_arguments.iter().map(&substitute).collect();
        instance.trait_arguments = instance.trait_arguments.iter().map(&substitute).collect();
        // A crate's type an impl is for, as `Slot<'a, M>` of `impl<'a, M>
        // From<Mine> for Slot<'a, M>`, and the type its `From` takes.
        instance.builtin_owner = instance.builtin_owner.as_ref().map(&substitute);
        instance.conversion = instance.conversion.as_ref().map(&substitute);
        let parameters = self
            .generics
            .iter()
            .map(|generic| generic.name.text.clone())
            .collect::<Vec<_>>();
        instance.lifetimes.bounds = instance
            .lifetimes
            .bounds
            .iter()
            .filter(|(bounded, _)| !parameters.contains(bounded))
            .cloned()
            .collect();
        instance.generics = Box::default();
        instance.fingerprint = signature::Fingerprint::function(
            true,
            instance.receiver,
            instance.parameters.iter().map(|parameter| &parameter.ty),
            Some(&instance.output),
        );
        instance
    }

    /// This method read at the runner's fixed arguments for its native uses
    /// alone (decision 3, #2698): its instance at `key` where `substitute`
    /// writes the types the fixed parameters take, which keeps `kept`, the
    /// rest of its generic parameters, their bounds at those types. No
    /// program item is this definition.
    #[cfg(feature = "rust-import")]
    pub(crate) fn demand_instance(
        &self,
        key: item::Key,
        name: ImmutableString,
        substitute: impl Fn(&resolved::Type) -> resolved::Type,
        kept: Box<[resolve::item::Generic]>,
    ) -> Self {
        let mut instance = self.instance(self.id, key, name, substitute);
        let own = self.own_generics();
        instance.impl_generics = kept
            .iter()
            .filter(|generic| !own.iter().any(|mine| mine.name.text == generic.name.text))
            .count();
        instance.generics = kept;
        instance
    }

    /// The method's generated name: its path, after its owner's place among
    /// its module's block items of its name when a block declares it.
    pub(crate) fn symbol(&self) -> ImmutableString {
        symbol(&self.key)
    }
}

/// The generated name of the method keyed `key` (`Definition::symbol`).
pub(crate) fn symbol(key: &item::Key) -> ImmutableString {
    use rawr_runtime::naming::PRIVATE_METHOD;
    match key.block() {
        Some(block) => format!("{PRIVATE_METHOD}{block}\0{key}").into(),
        None => format!("{PRIVATE_METHOD}{key}").into(),
    }
}

/// Whether `ty` is the parameter `generic` written bare: `T` of `where T:
/// AsRef<str>`.
fn names(ty: &resolved::Type, generic: &resolve::item::Generic) -> bool {
    matches!(
        ty,
        resolved::Type::Path(path)
            if path.target == resolved::Target::Parameter
                && path.arguments.is_empty()
                && path.name == generic.name.text
    )
}

/// `generic` with the bounds of `lifted` too, a method's `where` clause on
/// it.
fn bound_further(generic: &mut resolve::item::Generic, lifted: &resolve::item::Generic) {
    fn joined<T: Clone>(own: &[T], more: &[T]) -> Box<[T]> {
        own.iter().chain(more).cloned().collect()
    }
    generic.bounds = rawr_runtime::capability::Set::from_explicit(
        generic.bounds.iter().chain(lifted.bounds.iter()),
    );
    generic.written = joined(&generic.written, &lifted.written);
    generic.traits = joined(&generic.traits, &lifted.traits);
    generic.written_traits = joined(&generic.written_traits, &lifted.written_traits);
    generic.projections = joined(&generic.projections, &lifted.projections);
    generic.trait_arguments = joined(&generic.trait_arguments, &lifted.trait_arguments);
    generic.crate_bounds = joined(&generic.crate_bounds, &lifted.crate_bounds);
    generic.native_traits = joined(&generic.native_traits, &lifted.native_traits);
}
