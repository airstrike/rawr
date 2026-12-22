//! The instance tables the reveal fills and the lowering reads (D629): each
//! template's instances, the types and bounds each instance's body reads,
//! and the calls and generic reads that chose them.

use rawr_runtime::resolved;
use rawr_runtime::{ImmutableString, Span};
use std::collections::BTreeMap;

/// An instance of a template: the name of the type each generic parameter
/// takes, in order, and the instance's item key.
pub type Instance = (Box<[ImmutableString]>, rawr_runtime::item::Key);

/// A template's generic read: the crate trait each call on one of its
/// parameters selects, by the method's position (`Instances::selections`).
pub type Selections = Box<[(rawr_runtime::Position, ImmutableString)]>;

/// The generic functions that touch a crate's types, each compiled once per
/// instantiation its checked callers use, as Rust monomorphises it (D629).
/// A template's own body is never lowered; each call binds to its instance.
/// A bound of an instance's param-env (`Instances::trait_bounds`): the
/// bounded type, the trait and its arguments.
pub type InstanceTraitBound = (resolved::Type, ImmutableString, Box<[resolved::Type]>);

#[derive(Clone, Debug, Default)]
pub struct Instances {
    /// Whether the round that just ended appended a piece of a crate
    /// module (`Sourcing::piece`, D1187.3): the next reads what it holds.
    #[cfg(feature = "rust-import")]
    pub appended: bool,
    /// Each body whose reading in the round that just ended needed a piece
    /// the round appended: its opaque output reveals once the next round
    /// reads its calls lowered to the piece's declarations, never as the
    /// native types its calls give before (D1187.3, D1200.2).
    #[cfg(feature = "rust-import")]
    pub unsettled: std::collections::BTreeSet<rawr_runtime::item::Key>,
    /// Each template's instances: the name of the type each generic
    /// parameter takes, in order, and the instance's item key.
    pub templates: BTreeMap<rawr_runtime::item::Key, Vec<Instance>>,
    /// Each instance's generic parameters by name, as the types its body
    /// reads them as.
    pub types: BTreeMap<rawr_runtime::item::Key, Box<[(ImmutableString, resolved::Type)]>>,
    /// Each instance's param-env: the crate-trait bounds its template's
    /// parameters are declared with, at the instance's types, each the
    /// bounded type and its `impl Trait<..>` bound. A call in the body
    /// takes a trait argument its impls leave open from these, as rustc
    /// selects a where-clause before an impl (`Text: Widget<Message, ..>`
    /// fixes `Message` of the impl generic in it).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub bounds: BTreeMap<rawr_runtime::item::Key, Box<[(resolved::Type, resolved::Type)]>>,
    /// Each instance's trait bounds its template's parameters are declared
    /// with by a trait and its arguments, at the instance's types: `V:
    /// ViewFn<'a, State, Message>` at `V = fn(&Sketch) -> Canvas`. A method
    /// call on the bounded type takes an impl parameter only the trait's
    /// arguments name from these (`Parser::instance_bound`, D1137.5).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub trait_bounds: BTreeMap<rawr_runtime::item::Key, Box<[InstanceTraitBound]>>,
    /// Each instance's traits its template's parameters are bounded by, by
    /// the names the program knows them by: the body calls their methods
    /// with no `use`, as rustc reads the generic body, though it reads its
    /// receivers at the instance's types (`Parser::std_trait_in_scope`).
    pub scoped: BTreeMap<rawr_runtime::item::Key, Box<[ImmutableString]>>,
    /// Each template's generic read: the crate trait each call on one of
    /// its parameters selects through the parameter's bound, by the
    /// method's position in the template's body. Each instance calls that
    /// trait's method there whatever inherent method its type has, as
    /// rustc resolves the call in the generic body (`self.content.size()`
    /// of `W: Widget<..>` at `W = Text`, whose builder `size(self, ..)`
    /// the generic body never sees).
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub selections: BTreeMap<rawr_runtime::item::Key, Selections>,
    /// Each template's calls of crate functions no facade holds that its
    /// generic read found, by where each starts, whichever types an
    /// instance has (`Sourcing::fixed`): an instance's reading finds each.
    #[cfg(feature = "rust-import")]
    pub crate_calls:
        BTreeMap<rawr_runtime::item::Key, Vec<(rawr_runtime::Position, ImmutableString)>>,
    /// Each instance's parameters whose template writes them as a generic
    /// parameter bounded by `Into<U>`, each with its `U` at the instance:
    /// rustc reads the generic body's `path.into()` as a `U`.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub conversions: BTreeMap<rawr_runtime::item::Key, Box<[(ImmutableString, resolved::Type)]>>,
    /// Each script impl of a crate's trait whose own parameters touch a
    /// crate's types (`impl<R: renderer::Renderer> Widget<M, T, R> for
    /// Quad`), by its item's index: the instances the crate's uses of the
    /// impl need, each the types its parameters take, then the types of the
    /// trait's arguments, defaults filled in (D629). Its functions are
    /// templates whose instances are these.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub impls: BTreeMap<usize, Vec<ImplInstance>>,
    /// Each call of a template, by the body that makes it and the call's
    /// span: the name of the type each generic parameter takes, as the end
    /// of that body resolves them. A parameter a later use fixes, as the
    /// message of `padded_button("Back").on_press(Message::Back)`, is open
    /// where the call is read, and its instance is the one rustc infers.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub calls: BTreeMap<(rawr_runtime::item::Key, Span), Box<[ImmutableString]>>,
    /// The native uses each template's generic read reaches at types that
    /// name none of its parameters, which every instance of it makes: the
    /// runner binds them up front, so a program that reaches a template
    /// later needs no new runner for them, as iced's `Container::new`
    /// names `Length::Fit` at every instance (decision 4).
    #[cfg(feature = "rust-import")]
    pub ahead: Vec<rawr_resolve::imported_use::ImportedUse>,
    /// The opened templates read for demand at the runner's fixed
    /// arguments (decision 3), each by its key and the name of the type
    /// each fixed parameter takes: each is read once.
    #[cfg(feature = "rust-import")]
    pub demanded: Demanded,
    /// What the reveal that fills these tables is for: only the native
    /// build's plan reads the demand `ahead` holds (#2698).
    #[cfg(feature = "rust-import")]
    pub purpose: super::imported::Purpose,
    /// Each call of a crate item whose path resolved to its native
    /// identity that the verdict runs from source at the call's types,
    /// by the body that makes it and where the call starts: the program's
    /// declaration of the item it lowers to (D1186.1, D1186.2). Every
    /// other such call stays native, so a declaration never changes what
    /// runs where the build holds native code.
    #[cfg(feature = "rust-import")]
    pub sourced: Sourced,
}

/// The calls the verdict runs from source (`Instances::sourced`): by the
/// body that makes each and where it starts, the declaration it lowers to.
#[cfg(feature = "rust-import")]
pub type Sourced = BTreeMap<rawr_runtime::item::Key, BodySourced>;

/// One body's calls the verdict runs from source: by where each starts,
/// the declaration each lowers to. A crate macro's expansion stands
/// wholly at the macro's place, so several calls may start at one place,
/// as log's `trace!` calls `max_level()` and `__private_api::log(..)`:
/// each keeps its own declaration there, which the call finds by the item
/// it names (`Parser::sourced_call_of`).
#[cfg(feature = "rust-import")]
pub type BodySourced = BTreeMap<rawr_runtime::Position, Vec<rawr_runtime::item::Key>>;

/// The opened templates read for demand (`Instances::demanded`): each by
/// its key and, for each fixed parameter, its name and its type's.
#[cfg(feature = "rust-import")]
pub type Demanded = std::collections::BTreeSet<(
    rawr_runtime::item::Key,
    Box<[(ImmutableString, ImmutableString)]>,
)>;

/// An instance of a script impl of a crate's trait (`Instances::impls`).
#[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Serialize))]
pub struct ImplInstance {
    /// The name of the type each of the impl's parameters takes.
    pub names: Box<[ImmutableString]>,
    /// Each of the impl's parameters at its type.
    pub types: Box<[(ImmutableString, resolved::Type)]>,
    /// The trait's arguments at this instance, its defaults filled in.
    pub arguments: Box<[resolved::Type]>,
}
