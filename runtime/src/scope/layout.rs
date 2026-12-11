//! rustc's layout of the structs native code holds (D1197.3): where each
//! field of an instance sits, as rawr's driver recorded it from
//! `layout_of` while the floor was built. A field rawr's own crates can't
//! name, as a private one, is reached at the offset rustc gave it, by a
//! [`Keyed`] token minted here from an admitted record and nowhere else
//! (D1197.4). A private literal native code holds, as iced's
//! `Tag(TypeId)`, is built in native storage at those offsets
//! ([`Literal`]).
//!
//! # The record file
//!
//! The floor's build writes [`LAYOUT_FILE`] beside the runner, as it
//! writes the floor's digest there. It is text, one line to each entry,
//! its columns split by tabs, shown below as spaces. The first line is
//! `rawr.layout/v1` and the digest of the floor whose build recorded it
//! (D1149.3). Then come records, one per instance: a `type` line, then a
//! `field` line for each of its fields.
//!
//! ```text
//! rawr.layout/v1  <floor digest>
//! type  <key>  <family>  <name>  <size>  <align>  <drops>
//! field  <name>  <offset>  <size>  <align>  <needs drop>  <family>
//! ```
//!
//! - `<key>` is the instance's `TypeId` key (D1191.1, `type_id::Key`),
//!   and a record is found by it.
//! - `<family>` is the type with the lifetimes it is declared with: the
//!   struct's own lifetime parameter as `'x`, `'static` as itself, and no
//!   others. A type that carries no lifetime spells its family as its key.
//!   A field's frames are keyed by its family ([`Layouts::bind`]).
//! - `<name>` is the type's name as `core::any::type_name` gives it in
//!   that build. `<size>`, `<align>` and `<offset>` are rustc's, in bytes.
//! - `<drops>` is `none` when the type needs no drop, `fields` when only
//!   its fields do, and `own` when it implements `Drop`. `<needs drop>`
//!   is `1` or `0`, as `core::mem::needs_drop` of the field's type.
//!
//! A file of another floor's build is refused whole. A record is read
//! only under the floor its digest names.
//!
//! # Only admitted records mint tokens
//!
//! Safe code admits no records, so no safe code passes an offset to a
//! token:
//!
//! ```compile_fail,E0133
//! use rawr_runtime::scope::layout::Layouts;
//! let _ = Layouts::admit("rawr.layout/v1\tfloor\n", "floor");
//! ```
//!
//! Nor does it mint a token from parts ([`Keyed::recorded`]):
//!
//! ```compile_fail,E0133
//! use std::any::TypeId;
//! let parts = rawr_field::Recorded {
//!     offset: 0,
//!     name: "Tag.0",
//!     parent: TypeId::of::<u64>(),
//!     field: TypeId::of::<u32>(),
//!     size: 4,
//!     align: 4,
//!     within: 8,
//! };
//! let _ = rawr_runtime::scope::Keyed::recorded(parts);
//! ```

mod error;
pub mod family;
mod literal;
mod record;
mod token;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::path::Path;
use std::sync::RwLock;

pub use error::Error;
pub use literal::{Literal, Native};
pub use record::{Drops, Malformed, Record, Refused, Shape, Slot};

use super::Keyed;
use crate::std_value::type_id::Key;

/// The file beside the runner that holds its floor's layout records.
pub const LAYOUT_FILE: &str = "rawr-floor.layout";

/// The layout records of the running floor's build, admitted under its
/// digest, with the frame key each family is bound to.
pub struct Layouts {
    records: HashMap<Key, Record>,
    /// Each record's key, by its family.
    by_family: HashMap<family::Key, Key>,
    families: RwLock<HashMap<family::Key, family::Binding>>,
}

impl Layouts {
    /// The records `text` holds, admitted when its digest is `floor`, the
    /// digest of the floor this process runs on.
    ///
    /// # Errors
    ///
    /// When the text names another floor's digest, or is not a record
    /// file as rawr's driver writes one.
    ///
    /// # Safety
    ///
    /// `text` is what rawr's driver recorded from rustc's `layout_of` for
    /// the build whose floor digest it names: every token minted from it
    /// projects at its offsets.
    pub unsafe fn admit(text: &str, floor: &str) -> Result<Self, Refused> {
        let records = record::parse(text, floor)?;
        let by_family = records
            .values()
            .map(|record| (record.family().clone(), record.key().clone()))
            .collect();
        let layouts = Self {
            records,
            by_family,
            families: RwLock::default(),
        };
        layouts.bind_known();
        Ok(layouts)
    }

    /// The records in the file at `path`, as [`Layouts::admit`] admits
    /// them.
    ///
    /// # Errors
    ///
    /// As [`Layouts::admit`], and when the file can't be read.
    ///
    /// # Safety
    ///
    /// As [`Layouts::admit`], of the file's text.
    pub unsafe fn read(path: &Path, floor: &str) -> Result<Self, Refused> {
        let text = std::fs::read_to_string(path).map_err(|source| Refused::Read {
            path: path.to_path_buf(),
            source,
        })?;
        // SAFETY: the caller's, of the file's text.
        unsafe { Self::admit(&text, floor) }
    }

    /// The record of the instance `key`.
    #[must_use]
    pub fn record(&self, key: &Key) -> Option<&Record> {
        self.records.get(key)
    }
}
