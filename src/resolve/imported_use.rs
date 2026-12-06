//! A native use the lowering finds in a program's bodies: an item of a
//! crate it calls, at the types and with the functions it passes, which
//! the runner's adapter serves.

use rawr_runtime::{ImmutableString, Span};

#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(crate) struct ImportedUse {
    pub(crate) source: rawr_runtime::program::source::Id,
    pub(crate) path: ImmutableString,
    pub(crate) selector: rawr_identity::Selector,
    pub(crate) types: Box<[rawr_import::classify::representability::convert::Type]>,
    /// One of `types` is left to rustc to infer with no input of the item
    /// that names it, so the runner's adapter can't infer it either
    /// (D1120.2).
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub(crate) open: bool,
    /// One of `types` is a program type the runner holds as its class, and
    /// a bound of the item asks of it what the class can't answer, as
    /// `iced::run`'s `State: Default` does (D1125.2(a), D1136), so the use
    /// runs from source at its frame.
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub(crate) beyond_class: bool,
    /// One of its slots takes a borrow of a value no slot lends its
    /// function (`rawr_import::bridge::slot_lends`), as a program's
    /// `show(&i64)` filling `Fn(&F::Unit)`, so the use runs from source.
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub(crate) unlent: bool,
    /// Its const parameters' values, in declared order, as an array's
    /// length gives `N` (#1330).
    pub(crate) constants: Box<[rawr_import::classify::representability::convert::Constant]>,
    pub(crate) functions: Box<[ImportedFunctionUse]>,
    pub(crate) mappers: Box<[ImportedMapperUse]>,
    /// The item takes a script closure for its `F: FnOnce` parameter.
    pub(crate) callable: bool,
    /// The script functions that fill its callable parameters as slots
    /// (D594), as its instance keys them ([`Slot::served`]).
    ///
    /// [`Slot::served`]: rawr_import::surface::instance::Slot::served
    pub(crate) slots: Box<[rawr_import::surface::instance::Slot]>,
    /// The same slots by the functions that fill them.
    pub(crate) fillers: Box<[rawr_import::surface::instance::Slot]>,
    /// The proof-backed application this use calls, when it is one.
    pub(crate) application: Option<[u8; 32]>,
    pub(crate) span: Span,
}

#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(crate) struct ImportedFunctionUse {
    pub(crate) position: u32,
    /// A generic function's instance, in its declared parameter order.
    pub(crate) types: Box<[rawr_import::classify::representability::convert::Type]>,
    pub(crate) path: ImmutableString,
    pub(crate) selector: rawr_identity::Selector,
    pub(crate) span: Span,
}

#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub(crate) struct ImportedMapperUse {
    pub(crate) position: u32,
    pub(crate) seal: [u8; 16],
    pub(crate) span: Span,
}
