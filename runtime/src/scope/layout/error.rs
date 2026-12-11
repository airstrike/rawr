//! Why a binding, token or literal of recorded layouts was refused.

use super::family;
use crate::std_value::type_id::Key;

/// Why a binding, token or literal of recorded layouts was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// No admitted record is of this instance.
    Unrecorded(Key),
    /// The instance's record has no field of this name.
    NoField {
        /// The instance.
        owner: Key,
        /// The field.
        field: Box<str>,
    },
    /// The type bound to a recorded family is not the recorded one.
    Unlike {
        /// The family.
        family: family::Key,
        /// The bound type's name.
        name: &'static str,
    },
    /// The family is already bound to another key, or took a marker.
    Fixed(family::Key),
    /// The family's type has another size, alignment or need of a drop
    /// than a record gives it.
    Shape(family::Key),
    /// Every marker of this process is given (D1191.3).
    Markers(family::Key),
    /// The value is not of the type the field or literal holds.
    Mismatch(Box<str>),
    /// The field of the literal was written already.
    Written(&'static str),
    /// The literal has a field not written yet.
    Unwritten(&'static str),
    /// The type implements `Drop`, and rawr can't name it to drop it.
    Undroppable(Key),
    /// The running floor's records were refused, as this message says.
    Refused(Box<str>),
    /// The field's token is not of the families its use names: its
    /// record's families were not bound to them.
    Unbound {
        /// The instance.
        owner: Key,
        /// The field.
        field: Box<str>,
    },
    /// The record gives a field another offset than `offset_of!` does in
    /// the running build, so no token or literal of the instance is
    /// minted from it.
    Offset {
        /// The instance.
        owner: Key,
        /// The field.
        field: Box<str>,
        /// The offset the record gives it.
        recorded: usize,
        /// The offset `offset_of!` gives it.
        compiled: usize,
    },
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unrecorded(key) => write!(
                f,
                "rawr has no layout record of `{}` in this floor's build",
                key.text()
            ),
            Self::NoField { owner, field } => write!(
                f,
                "the layout record of `{}` has no field `{field}`",
                owner.text()
            ),
            Self::Unlike { family, name } => write!(
                f,
                "`{name}` is not the type the layout record of `{}` describes",
                family.text()
            ),
            Self::Fixed(family) => write!(
                f,
                "the frames of `{}` already have a key, fixed for the life of the process",
                family.text()
            ),
            Self::Shape(family) => write!(
                f,
                "`{}` has another size, alignment or drop than its layout record gives it",
                family.text()
            ),
            Self::Markers(family) => write!(
                f,
                "`{}` needs a marker, and every marker of this process is given",
                family.text()
            ),
            Self::Mismatch(place) => write!(f, "the value is not of the type `{place}` holds"),
            Self::Written(place) => write!(f, "`{place}` is written already"),
            Self::Unwritten(place) => write!(f, "`{place}` is not written yet"),
            Self::Undroppable(key) => write!(
                f,
                "`{}` implements `Drop`, and rawr can't name it to drop it",
                key.text()
            ),
            Self::Refused(why) => f.write_str(why),
            Self::Unbound { owner, field } => write!(
                f,
                "the field `{field}` of `{}` is not bound to the types its runner names",
                owner.text()
            ),
            Self::Offset {
                owner,
                field,
                recorded,
                compiled,
            } => write!(
                f,
                "the layout record of `{}` puts `{field}` at byte {recorded}, and this build's \
                 `offset_of!` at byte {compiled}",
                owner.text()
            ),
        }
    }
}

impl std::error::Error for Error {}
