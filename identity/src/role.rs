//! The role a type has in a trait impl the registry indexes it by.

use serde::{Deserialize, Serialize};

/// Whether a type is a trait impl's self type or a type its trait's
/// arguments name (D1210.2). A method lookup reads the impls a type is
/// the self type of; a conversion, an operator and `?` read those that
/// name it as an argument.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, Ord, PartialEq, PartialOrd, Serialize)]
pub enum Role {
    /// The impl's self type, through any references.
    SelfType,
    /// A type the impl's trait arguments or self type name, as `Pill` of
    /// `impl From<Pill> for Slot`.
    Argument,
}
