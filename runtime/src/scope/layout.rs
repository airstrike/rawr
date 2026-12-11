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
//! # The running floor's records
//!
//! A runner admits the file beside its executable once, under the digest
//! beside it ([`Layouts::running`]). Its root binds the families of each
//! private field its adapters reach to the types they name, through its
//! floor's macro, since generated crates forbid unsafe code
//! ([`Layouts::bind_member`]). An adapter then takes the field's token
//! typed at those families ([`Layouts::member`]), as it takes a public
//! field's from `field!`.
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
use std::sync::{OnceLock, RwLock};

pub use error::Error;
pub use literal::{Literal, Native};
pub use record::{Drops, Malformed, Record, Refused, Shape, Slot};

use super::{Family, Keyed, Member};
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
    /// Each record a cross-check found unlike the running build, with why
    /// ([`Layouts::check`]): nothing is minted from it.
    disagreed: RwLock<HashMap<Key, Error>>,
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
            disagreed: RwLock::default(),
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

    /// The record of the instance `key`, to mint a token or a literal
    /// from.
    ///
    /// # Errors
    ///
    /// When no record is of `key`, or a cross-check found it unlike the
    /// running build ([`Layouts::check`]).
    pub(super) fn minting(&self, key: &Key) -> Result<&Record, Error> {
        if let Some(disagreed) = self
            .disagreed
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(key)
        {
            return Err(disagreed.clone());
        }
        self.record(key)
            .ok_or_else(|| Error::Unrecorded(key.clone()))
    }

    /// Cross-check the record of the instance `owner` against the running
    /// build, where rawr's own crate names its field `field` and gives
    /// `offset`, the field's `offset_of!` there: a record that gives the
    /// field another offset mints no token or literal again (D1197's
    /// conditions). A record or field this file doesn't hold is nothing to
    /// check.
    ///
    /// # Errors
    ///
    /// [`Error::Offset`], when the offsets differ.
    pub fn check(&self, owner: &Key, field: &str, offset: usize) -> Result<(), Error> {
        let Some((_, slot)) = self.record(owner).and_then(|record| record.field(field)) else {
            return Ok(());
        };
        if slot.offset() == offset {
            return Ok(());
        }
        let error = Error::Offset {
            owner: owner.clone(),
            field: field.into(),
            recorded: slot.offset(),
            compiled: offset,
        };
        self.disagreed
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(owner.clone())
            .or_insert_with(|| error.clone());
        Err(error)
    }

    /// The records of the floor this process runs on, admitted once from
    /// the file its build wrote beside the executable, under the digest
    /// written beside it. `None` when the process stands on no floor, or
    /// its build recorded nothing.
    ///
    /// # Errors
    ///
    /// When the file names another floor's digest or is not a record file,
    /// as [`Layouts::admit`]; every later call gives the same refusal.
    pub fn running() -> Result<Option<&'static Self>, &'static Refused> {
        static RUNNING: OnceLock<Result<Option<Layouts>, Refused>> = OnceLock::new();
        RUNNING
            .get_or_init(|| {
                let Some((path, floor)) = running_file() else {
                    return Ok(None);
                };
                // SAFETY: the floor's build wrote the file beside the
                // runner it built, from what rawr's driver recorded of
                // rustc's `layout_of` in that build, under its digest, and
                // froze it there; a file of any other build names another
                // digest and is refused.
                unsafe { Self::read(&path, &floor) }.map(Some)
            })
            .as_ref()
            .map(Option::as_ref)
    }

    /// Bind the family of the record of `owner` to `P` and the family of
    /// its field `field` to `F` ([`Layouts::bind`]), so the field's token
    /// is typed at `P` and `F` ([`Layouts::member`]). Generated crates,
    /// which forbid unsafe code, call it through their floor's macro.
    ///
    /// # Errors
    ///
    /// As [`Layouts::bind`], and when no record is of `owner` or has
    /// `field`.
    ///
    /// # Safety
    ///
    /// `P::Of<'x>`, at every `'x`, is the instance `owner` keys, and
    /// `F::Of<'x>` the type of its field `field` there, in the build these
    /// records were admitted for.
    pub unsafe fn bind_member<P: Family, F: Family>(
        &self,
        owner: &Key,
        field: &str,
    ) -> Result<(), Error> {
        let record = self
            .record(owner)
            .ok_or_else(|| Error::Unrecorded(owner.clone()))?;
        let (_, slot) = record.field(field).ok_or_else(|| Error::NoField {
            owner: owner.clone(),
            field: field.into(),
        })?;
        // SAFETY: the caller's.
        unsafe {
            self.bind::<P>(record.family())?;
            self.bind::<F>(slot.family())
        }
    }

    /// The token of the field `field` of the instance `owner`, typed at
    /// the families [`Layouts::bind_member`] bound its record's to, as
    /// `field!` gives a token where rawr can name the field (D1197.4).
    ///
    /// # Errors
    ///
    /// As [`Layouts::token`], and [`Error::Unbound`] when the record's
    /// families are not bound to `P` and `F`.
    pub fn member<P: Family, F: Family>(
        &self,
        owner: &Key,
        field: &str,
    ) -> Result<Member<P, F>, Error> {
        let keyed = self.token(owner, field)?;
        Member::typed(keyed).ok_or_else(|| Error::Unbound {
            owner: owner.clone(),
            field: field.into(),
        })
    }
}

/// The record file beside this process's executable and the digest of the
/// floor it stands on, when it stands on one and its build recorded any.
#[cfg(all(feature = "rust-import", unix, not(target_arch = "wasm32")))]
fn running_file() -> Option<(std::path::PathBuf, String)> {
    let floor = crate::piece::Digest::running().ok()?;
    let path = std::env::current_exe().ok()?.parent()?.join(LAYOUT_FILE);
    path.is_file().then(|| (path, floor.to_string()))
}

/// No floor: a runner that links its crates statically has no records.
#[cfg(not(all(feature = "rust-import", unix, not(target_arch = "wasm32"))))]
fn running_file() -> Option<(std::path::PathBuf, String)> {
    None
}

/// Bind the families of the field `field` of the instance `owner` in the
/// running floor's records ([`Layouts::running`]) to `P` and `F`
/// ([`Layouts::bind_member`]). A runner's root calls it, through its
/// floor's macro, for each private field its adapters reach, before any of
/// them runs; rawr's driver records `layout_of` of each `P` it names while
/// it compiles the root. Nothing is bound where the process has no
/// records.
///
/// # Errors
///
/// As [`Layouts::bind_member`], and when the records were refused.
///
/// # Safety
///
/// As [`Layouts::bind_member`].
pub unsafe fn bind_running<P: Family, F: Family>(owner: &str, field: &str) -> Result<(), Error> {
    match Layouts::running() {
        // SAFETY: the caller's.
        Ok(Some(layouts)) => unsafe { layouts.bind_member::<P, F>(&Key::new(owner), field) },
        Ok(None) => Ok(()),
        Err(refused) => Err(Error::Refused(refused.to_string().into())),
    }
}

/// A literal of the instance `owner` in the running floor's records, with
/// no field written ([`Literal::new`]): what an adapter of a literal only
/// its crate writes, as iced_core's `Tag(TypeId)`, builds it in (D1197.3).
///
/// # Errors
///
/// As [`Literal::new`], and when the process has no records or they were
/// refused.
pub fn running_literal(owner: &str) -> Result<Literal<'static>, Error> {
    let owner = Key::new(owner);
    match Layouts::running() {
        Ok(Some(layouts)) => Literal::new(layouts, &owner),
        Ok(None) => Err(Error::Unrecorded(owner)),
        Err(refused) => Err(Error::Refused(refused.to_string().into())),
    }
}

/// Cross-check the record of `owner` in the running floor's records
/// against `offset`, the `offset_of!` of its field `field` in this build
/// ([`Layouts::check`]). A runner's root calls it, through its floor's
/// macro, for each field rawr's own crate names of a struct it binds a
/// private field of. Nothing is checked where the process has no records.
///
/// # Errors
///
/// As [`Layouts::check`], and when the records were refused.
pub fn check_running(owner: &str, field: &str, offset: usize) -> Result<(), Error> {
    match Layouts::running() {
        Ok(Some(layouts)) => layouts.check(&Key::new(owner), field, offset),
        Ok(None) => Ok(()),
        Err(refused) => Err(Error::Refused(refused.to_string().into())),
    }
}

/// The token of the field `field` of the instance `owner` in the running
/// floor's records, typed at `P` and `F` ([`Layouts::member`]): what an
/// adapter of a private field reaches its place by (D1197.4).
///
/// # Errors
///
/// As [`Layouts::member`], and when the process has no records or they
/// were refused.
pub fn running_member<P: Family, F: Family>(
    owner: &str,
    field: &str,
) -> Result<Member<P, F>, Error> {
    let owner = Key::new(owner);
    match Layouts::running() {
        Ok(Some(layouts)) => layouts.member(&owner, field),
        Ok(None) => Err(Error::Unrecorded(owner)),
        Err(refused) => Err(Error::Refused(refused.to_string().into())),
    }
}
