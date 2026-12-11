//! A field's token, minted from its admitted record (D1197.4).

use rawr_field::Recorded;

use super::{Error, Keyed, Layouts};
use crate::std_value::type_id::Key;

impl Layouts {
    /// The token of the field `field` of the instance `owner`, at the
    /// offset rustc gave it, keyed by the frame keys its struct's family
    /// and its own are bound to. [`scope::keyed_field`] projects it, and
    /// [`scope::deref`] takes the frame of a reference or `Box` field.
    ///
    /// # Errors
    ///
    /// When no record is of `owner`, or has `field`, or a cross-check
    /// found it unlike this build ([`Layouts::check`]), or a family's type
    /// has another shape than the record gives it.
    ///
    /// [`scope::keyed_field`]: crate::scope::keyed_field
    /// [`scope::deref`]: crate::scope::deref
    pub fn token(&self, owner: &Key, field: &str) -> Result<Keyed, Error> {
        let record = self.minting(owner)?;
        let (_, slot) = record.field(field).ok_or_else(|| Error::NoField {
            owner: owner.clone(),
            field: field.into(),
        })?;
        let parent = self.binding(record.family(), record.shape())?;
        let own = self.binding(slot.family(), slot.shape())?;
        let parts = Recorded {
            offset: slot.offset(),
            name: slot.label(),
            parent: parent.id(),
            field: own.id(),
            size: slot.shape().size(),
            align: slot.shape().align(),
            within: record.shape().size(),
        };
        // SAFETY: the record was admitted under the running floor's
        // digest, so it is rustc's layout of `owner` in this build
        // (`Layouts::admit`), and its parse checked the field inside the
        // struct and aligned in it. Frames keyed by `parent` hold values of
        // the record's family: its `TypeId` where `Layouts::bind` bound it
        // to the family's type, of the record's shape, or a marker no other
        // family takes, which only tokens of this family's records key
        // frames by. Frames keyed by `field` hold the field's family, by
        // the same binding.
        Ok(unsafe { Keyed::recorded(parts) })
    }
}
