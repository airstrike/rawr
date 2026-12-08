//! Which fields a value of the vocabulary writes. A field holding nothing
//! (`None`, an empty list, `false`, zero) is left out of what a format that
//! names its fields writes, as JSON does, so the documents and digests
//! the importer and the driver share stay as they are. A format that
//! writes a struct's fields by position, as the MessagePack of a runner's
//! kept lowerings does, reads a left-out field's place as the next
//! field's, so such a write writes each field ([`whole`], #2698).

use std::cell::Cell;

thread_local! {
    /// Whether the write under way writes each field (`whole`).
    static WHOLE: Cell<bool> = const { Cell::new(false) };
}

/// What `write` gives, each value of the vocabulary it writes meanwhile
/// written with each of its fields: what a format that writes fields by
/// position reads back.
pub fn whole<R>(write: impl FnOnce() -> R) -> R {
    /// Puts back how values were written before, as `write` ends or
    /// unwinds.
    struct Restore(bool);

    impl Drop for Restore {
        fn drop(&mut self) {
            WHOLE.set(self.0);
        }
    }

    let _restore = Restore(WHOLE.replace(true));
    write()
}

/// Whether a field holding nothing is left out of the write under way.
pub(crate) fn leaves_out() -> bool {
    !WHOLE.get()
}

/// Whether the write under way leaves out `value`, a `None`.
pub(crate) fn none<T>(value: &Option<T>) -> bool {
    value.is_none() && leaves_out()
}

/// Whether the write under way leaves out `value`, an empty list.
pub(crate) fn empty<T>(value: &[T]) -> bool {
    value.is_empty() && leaves_out()
}

/// Whether the write under way leaves out `value`, a `false`.
#[allow(clippy::trivially_copy_pass_by_ref)]
pub(crate) fn unset(value: &bool) -> bool {
    !*value && leaves_out()
}

/// Whether the write under way leaves out `value`, a zero.
#[allow(clippy::trivially_copy_pass_by_ref)]
pub(crate) fn zero(value: &u32) -> bool {
    *value == 0 && leaves_out()
}
