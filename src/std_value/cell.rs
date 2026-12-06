//! `std::cell::RefCell<T>`, Rust's cell whose value a shared reference may
//! change. At runtime it is a `Cell`, whose copies share one value, as a
//! moved or borrowed `RefCell` is one cell in Rust.
//!
//! A borrow is a `Guard`, which the cell counts until it is released.
//! `let mut v = cell.borrow_mut();` keeps its guard in a hidden local, so
//! the borrow lasts until the local's block ends, as Rust's `RefMut` does.
//! A borrow in an expression is released at the end of its statement. A
//! borrow that conflicts with one still held is Rust's panic.
//!
//! A `std::sync::Mutex<T>` is the same cell, whose `lock` is a mutable
//! borrow that waits for the one held, on whichever thread holds it, to be
//! released, as Rust's lock does. A guard's release, or the drop of its
//! last copy, wakes a waiting locker.

use crate::{Dynamic, EvalAltResult, Position, RawrResult};

type BorrowToken = std::sync::Weak<Held>;

/// A `RefCell`: its value and the borrows it holds.
#[derive(Clone)]
pub struct Cell(crate::Shared<Inner>);

pub struct Inner {
    value: crate::Locked<Dynamic>,
    /// Whether this is a `Cell`, which `Debug` names, not a `RefCell`.
    pub(crate) plain: bool,
    /// Each held borrow's token and whether it is mutable. A borrow whose
    /// guard is gone is released.
    borrows: crate::Locked<Vec<(BorrowToken, bool)>>,
    /// A `Mutex`'s waiting lockers, woken as a lock is released.
    pub(crate) lockers: Option<Lockers>,
}

/// What a `Mutex`'s lock waits on.
pub(crate) struct Lockers {
    gate: std::sync::Mutex<()>,
    released: std::sync::Condvar,
}

/// One borrow of a cell, held while any copy of it lives.
#[derive(Clone)]
pub(crate) struct Guard(crate::Shared<Held>);

/// What the copies of one borrow share. The cell's list holds it weakly,
/// so the borrow ends at its release or as its last copy drops, whichever
/// comes first, and a `Mutex`'s waiting locker wakes then.
struct Held {
    cell: crate::Shared<Inner>,
    released: std::sync::atomic::AtomicBool,
}

impl Guard {
    /// A new borrow of `cell`, mutable when `mutable`.
    pub(crate) fn of(cell: &crate::Shared<Inner>, mutable: bool) -> Self {
        let held = crate::Shared::new(Held {
            cell: cell.clone(),
            released: std::sync::atomic::AtomicBool::new(false),
        });
        crate::func::waited_write(&cell.borrows).push((crate::Shared::downgrade(&held), mutable));
        Self(held)
    }

    /// End the borrow before its copies drop: a borrow in an expression,
    /// at the end of its statement.
    pub(crate) fn release(&self) {
        if self
            .0
            .released
            .swap(true, std::sync::atomic::Ordering::AcqRel)
        {
            return;
        }
        let held = crate::Shared::as_ptr(&self.0);
        crate::func::waited_write(&self.0.cell.borrows).retain(|(token, _)| token.as_ptr() != held);
        if let Some(lockers) = &self.0.cell.lockers {
            lockers.release();
        }
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        if !*self.released.get_mut()
            && let Some(lockers) = &self.cell.lockers
        {
            lockers.release();
        }
    }
}

// A cell's value and borrow list are held only for the read or store at
// hand, never while a script runs, so a conflict is another thread's, and
// each waits it out (#1823).
impl Inner {
    /// Whether this is a `Cell`, which `Debug` names, not a `RefCell`.
    pub(crate) const fn plain(&self) -> bool {
        self.plain
    }

    /// A `Mutex`'s waiting lockers, when it is one.
    pub(crate) const fn lockers(&self) -> Option<&Lockers> {
        self.lockers.as_ref()
    }

    pub(crate) fn value(&self) -> Dynamic {
        crate::func::waited_read(&self.value).clone()
    }

    pub(crate) fn set(&self, value: Dynamic) -> Dynamic {
        std::mem::replace(&mut *crate::func::waited_write(&self.value), value)
    }

    /// Whether a borrow is held, and whether a held one is mutable.
    pub(crate) fn held(&self) -> (bool, bool) {
        let mut borrows = crate::func::waited_write(&self.borrows);
        borrows.retain(|(token, _)| token.strong_count() > 0);
        (
            !borrows.is_empty(),
            borrows.iter().any(|(_, mutable)| *mutable),
        )
    }
}

pub(crate) fn panic(message: &str) -> RawrResult {
    Err(EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into())
}

pub(crate) fn cell(value: &Dynamic) -> Option<crate::Shared<Inner>> {
    if let Some(cell) = value.read_lock::<Cell>() {
        return Some(cell.0.clone());
    }
    value.read_lock::<Guard>().map(|guard| guard.0.cell.clone())
}

/// The value of a cell or a borrow, for `==`.
pub(crate) fn value(value: &Dynamic) -> Option<Dynamic> {
    cell(value).map(|cell| cell.value())
}

/// The value of a `RefCell`, `Cell` or `Mutex`, not of a borrow of one:
/// what the cell's drop drops.
pub(crate) fn owned_value(value: &Dynamic) -> Option<Dynamic> {
    value.read_lock::<Cell>().map(|cell| cell.0.value())
}

/// The cell's type name and value, for `Debug`.
pub(crate) fn named_value(value: &Dynamic) -> Option<(&'static str, Dynamic)> {
    cell(value).map(|cell| {
        let name = if cell.plain { "Cell" } else { "RefCell" };
        (name, cell.value())
    })
}

/// A new cell of `value`, a `Cell` when `plain`.
pub(crate) fn made(value: Dynamic, plain: bool) -> Dynamic {
    Dynamic::from(Cell(crate::Shared::new(Inner {
        value: crate::Locked::new(value),
        plain,
        borrows: crate::Locked::new(Vec::new()),
        lockers: None,
    })))
}

/// A new `Mutex` of `value`.
pub(crate) fn mutex(value: Dynamic) -> Dynamic {
    Dynamic::from(Cell(crate::Shared::new(Inner {
        value: crate::Locked::new(value),
        plain: false,
        borrows: crate::Locked::new(Vec::new()),
        lockers: Some(Lockers {
            gate: std::sync::Mutex::new(()),
            released: std::sync::Condvar::new(),
        }),
    })))
}

/// Whether `value` is a `Mutex`, whose `Debug` is its own.
pub(crate) fn is_mutex(value: &Dynamic) -> bool {
    value
        .read_lock::<Cell>()
        .is_some_and(|cell| cell.0.lockers.is_some())
}

impl Lockers {
    /// Wait for `inner`'s held borrow to be released, then hold one: Rust's
    /// `lock`. A borrow is released by its explicit release or by its last
    /// guard's drop, and each wakes a waiting locker under the gate, so a
    /// locker that saw the borrow held is waiting by the time it is woken.
    pub(crate) fn lock(&self, inner: &crate::Shared<Inner>) -> Guard {
        counted!(CellLock);
        let mut gate = self
            .gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while inner.held().0 {
            counted!(CellWait);
            gate = self
                .released
                .wait(gate)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        Guard::of(inner, true)
    }

    /// Wake a locker, once a lock is released.
    fn release(&self) {
        counted!(CellRelease);
        let _gate = self
            .gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.released.notify_one();
    }
}

/// A new `RefCell` of `value`.
pub(crate) fn new(value: Dynamic) -> Dynamic {
    made(value, false)
}

/// Whether the cell `value` is borrowed; `None` when it is no cell.
pub(crate) fn held(value: &Dynamic) -> Option<bool> {
    let cell = value.read_lock::<Cell>()?.0.clone();
    Some(cell.held().0)
}

/// A mutable borrow of the cell `value` when nothing borrows it.
pub(crate) fn try_borrow_mut(value: &Dynamic) -> Option<Dynamic> {
    let inner = value.read_lock::<Cell>()?.0.clone();
    if inner.held().0 {
        return None;
    }
    Some(Dynamic::from(Guard::of(&inner, true)))
}

/// A `RefCell` of `value` (`resolve::cell_new`).
pub(crate) fn cell_new(value: Dynamic) -> Dynamic {
    new(value)
}

/// Whether the `RefCell` `value` is borrowed (`resolve::cell_held`).
pub(crate) fn cell_held(value: &Dynamic) -> Option<bool> {
    held(value)
}

/// A mutable borrow of the `RefCell` `value` when nothing borrows it
/// (`resolve::cell_lock`).
pub(crate) fn cell_lock(value: &Dynamic) -> Option<Dynamic> {
    try_borrow_mut(value)
}

/// Whether `value` is a `RefCell` at runtime.
pub(crate) fn is_cell(value: &Dynamic) -> bool {
    value.is::<Cell>()
}

/// The value an owned cell holds, moved out where it crosses into native
/// code as std's cell (D1139.1). Valid Rust leaves no alias of a cell it
/// moves, so the value is the cell's whole state. `None` when `value` is
/// no cell, or a cell of another kind than `plain` and `mutex` name.
fn moved(value: Dynamic, plain: bool, mutex: bool) -> Option<Dynamic> {
    let cell = value.try_cast::<Cell>()?;
    (cell.0.plain == plain && cell.0.lockers.is_some() == mutex).then(|| cell.0.value())
}

impl<T> crate::crossing::StdOf<T> for std::cell::Cell<T> {
    fn take<E>(
        value: Dynamic,
        inner: impl FnOnce(Dynamic) -> Result<T, E>,
    ) -> Option<Result<Self, E>> {
        Some(inner(moved(value, true, false)?).map(Self::new))
    }

    fn give<E>(self, inner: impl FnOnce(T) -> Result<Dynamic, E>) -> Result<Dynamic, E> {
        Ok(made(inner(self.into_inner())?, true))
    }
}

impl<T> crate::crossing::StdOf<T> for std::cell::RefCell<T> {
    fn take<E>(
        value: Dynamic,
        inner: impl FnOnce(Dynamic) -> Result<T, E>,
    ) -> Option<Result<Self, E>> {
        Some(inner(moved(value, false, false)?).map(Self::new))
    }

    fn give<E>(self, inner: impl FnOnce(T) -> Result<Dynamic, E>) -> Result<Dynamic, E> {
        Ok(made(inner(self.into_inner())?, false))
    }
}

impl<T> crate::crossing::StdOf<T> for std::sync::Mutex<T> {
    fn take<E>(
        value: Dynamic,
        inner: impl FnOnce(Dynamic) -> Result<T, E>,
    ) -> Option<Result<Self, E>> {
        Some(inner(moved(value, false, true)?).map(Self::new))
    }

    fn give<E>(self, inner: impl FnOnce(T) -> Result<Dynamic, E>) -> Result<Dynamic, E> {
        let value = self
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(mutex(inner(value)?))
    }
}

#[cfg(test)]
mod tests {
    use super::{made, moved, mutex};
    use crate::crossing::StdOf;
    use crate::Dynamic;

    /// An owned cell crosses into native code as std's own cell of its
    /// value, and comes back as rawr's of the same kind (D1139.1). A cell
    /// of another kind is none of std's.
    #[test]
    fn an_owned_cell_moves_into_and_out_of_stds_cell_of_its_kind() {
        let int = |value: Dynamic| value.as_int().map_err(drop);
        let cell =
            <std::cell::Cell<i64> as StdOf<i64>>::take(made(Dynamic::from(3_i64), true), int)
                .expect("a `Cell` is std's `Cell`")
                .expect("its value is an integer");
        assert_eq!(cell.get(), 3);
        let back = cell
            .give(|value| Ok::<_, ()>(Dynamic::from(value + 1)))
            .unwrap();
        assert_eq!(
            moved(back, true, false).and_then(|v| v.as_int().ok()),
            Some(4)
        );

        let refcell =
            <std::cell::RefCell<i64> as StdOf<i64>>::take(made(Dynamic::from(5_i64), false), int)
                .expect("a `RefCell` is std's `RefCell`")
                .unwrap();
        assert_eq!(*refcell.borrow(), 5);
        let back = refcell
            .give(|value| Ok::<_, ()>(Dynamic::from(value)))
            .unwrap();
        assert_eq!(
            moved(back, false, false).and_then(|v| v.as_int().ok()),
            Some(5)
        );

        let locked = <std::sync::Mutex<i64> as StdOf<i64>>::take(mutex(Dynamic::from(7_i64)), int)
            .expect("a `Mutex` is std's `Mutex`")
            .unwrap();
        assert_eq!(*locked.lock().unwrap(), 7);
        let back = locked
            .give(|value| Ok::<_, ()>(Dynamic::from(value)))
            .unwrap();
        assert_eq!(
            moved(back, false, true).and_then(|v| v.as_int().ok()),
            Some(7)
        );

        assert!(
            <std::cell::Cell<i64> as StdOf<i64>>::take(made(Dynamic::from(1_i64), false), int)
                .is_none()
        );
        assert!(<std::sync::Mutex<i64> as StdOf<i64>>::take(Dynamic::from(1_i64), int).is_none());
    }
}
