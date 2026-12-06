//! A constructor's grammar and its named fields.

use serde::{Deserialize, Serialize};

/// One named field in exact constructor grammar order.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub struct Field {
    index: u32,
    name: Box<str>,
}

/// Closed constructor grammar retained from rustc.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Form {
    /// A unit struct or variant.
    Unit,
    /// A tuple struct or variant of `arity` fields.
    Tuple {
        /// How many fields it has.
        arity: u32,
    },
    /// A struct or variant with named fields, in declaration order.
    Named {
        /// Its fields.
        fields: Box<[Field]>,
    },
}

impl Field {
    /// The field at `index` of its constructor, named `name`.
    #[must_use]
    pub fn new(index: u32, name: Box<str>) -> Self {
        Self { index, name }
    }

    /// Its position in its constructor.
    #[must_use]
    pub const fn index(&self) -> u32 {
        self.index
    }

    /// Its name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}
