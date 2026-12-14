//! A native use the lowering finds in a program's bodies: an item of a
//! crate it calls, at the types and with the functions it passes, which
//! the runner's adapter serves.

use rawr_runtime::{ImmutableString, Span};

#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct ImportedUse {
    pub source: rawr_runtime::program::source::Id,
    pub path: ImmutableString,
    /// The definition of the type a use of its declaration or structure
    /// names, which the runner's coverage finds its row by, whatever path
    /// reached the type (#2810). `None` for a use of an item.
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub definition: Option<Box<[u8; 32]>>,
    pub selector: rawr_identity::Selector,
    pub types: Box<[rawr_import_vocabulary::classify::representability::convert::Type]>,
    /// One of `types` is left to rustc to infer with no input of the item
    /// that names it, so the runner's adapter can't infer it either
    /// (D1120.2).
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub open: bool,
    /// One of `types` is a program type the runner holds as its class, and
    /// a bound of the item asks of it what the class can't answer, as
    /// `iced::run`'s `State: Default` does (D1125.2(a), D1136), so the use
    /// runs from source at its frame.
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub beyond_class: bool,
    /// One of its slots takes a borrow of a value no slot lends its
    /// function (`rawr_import_vocabulary::lends::slot_lends`), as a program's
    /// `show(&i64)` filling `Fn(&F::Unit)`, so the use runs from source.
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub unlent: bool,
    /// Its const parameters' values, in declared order, as an array's
    /// length gives `N` (#1330).
    pub constants: Box<[rawr_import_vocabulary::classify::representability::convert::Constant]>,
    pub functions: Box<[ImportedFunctionUse]>,
    pub mappers: Box<[ImportedMapperUse]>,
    /// The item takes a script closure for its `F: FnOnce` parameter.
    pub callable: bool,
    /// The script functions that fill its callable parameters as slots
    /// (D594), as its instance keys them ([`Slot::served`]).
    ///
    /// [`Slot::served`]: rawr_import_vocabulary::surface::instance::Slot::served
    pub slots: Box<[rawr_import_vocabulary::surface::instance::Slot]>,
    /// The same slots by the functions that fill them.
    pub fillers: Box<[rawr_import_vocabulary::surface::instance::Slot]>,
    /// The proof-backed application this use calls, when it is one.
    pub application: Option<[u8; 32]>,
    /// The use is a row, not an item's: `types` are a crate trait's
    /// stand-in and the native type a program callable's output crosses
    /// as it, which the runner holds by a row of its own (D1200.2).
    #[cfg_attr(feature = "rust-import", serde(default))]
    pub stand_in_row: bool,
    pub span: Span,
}

#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct ImportedFunctionUse {
    pub position: u32,
    /// A generic function's instance, in its declared parameter order.
    pub types: Box<[rawr_import_vocabulary::classify::representability::convert::Type]>,
    pub path: ImmutableString,
    pub selector: rawr_identity::Selector,
    pub span: Span,
}

#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct ImportedMapperUse {
    pub position: u32,
    pub seal: [u8; 16],
    pub span: Span,
}
