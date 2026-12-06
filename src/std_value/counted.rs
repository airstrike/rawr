//! `std::rc::Rc<T>` and `std::sync::Arc<T>`, and their `Weak`s, as real
//! shared pointers (D712.2).
//!
//! At runtime a pointer is a `Counted`: a handle to one allocation, which
//! holds the value in a cell (`cell.rs`). Each runtime copy of a handle is
//! one of Rust's pointers: a clone is a copy, a move leaves `()` in the
//! local it leaves, and a copy goes when its local's scope ends. So the
//! strong count is the number of handles alive, as Rust's is, two
//! handles are `ptr_eq` when they share the allocation, and a `Weak`
//! upgrades while a handle is alive. Std's `Deref` reads the value, and
//! `get_mut` and `make_mut` lend the cell as the place a `&mut T` changes.
//!
//! An `Rc` or `Arc` of a crate's value stands for the crate's own pointer
//! once one crosses (#775): its value is the crate value's handle, whose
//! slot the runner's native pointer is the home of, and the allocation is
//! linked to that pointer ([`Link`]). Its count is then
//! rawr's handles and the native pointers outside rawr, as Rust's is, and
//! two pointers to one native allocation are `ptr_eq`.

use crate::Dynamic;

type WeakShared<T> = std::sync::Weak<T>;

/// What a runner reads of a crate's own `Rc` or `Arc` that a rawr `Rc` or
/// `Arc` stands for (#775), given the pointer's value, the handle of the
/// crate value it points to: its strong count and its address, while the
/// value is in it.
pub type Link = fn(&Dynamic) -> Option<(usize, usize)>;

/// One allocation: the value, in a cell `get_mut` and `make_mut` lend,
/// and the crate's own pointer it stands for, once one crosses.
pub struct Allocation {
    pub(crate) value: Dynamic,
    native: std::sync::OnceLock<Link>,
}

/// An `Rc` or `Arc`.
#[derive(Clone)]
pub struct Counted(pub(crate) crate::Shared<Allocation>);

/// A `Weak`: the allocation while a `Counted` of it is alive. `Weak::new`
/// has none.
#[derive(Clone)]
pub struct Weak(pub(crate) WeakShared<Allocation>);

impl Counted {
    fn new(value: Dynamic) -> Self {
        Self(crate::Shared::new(Allocation {
            value: crate::std_value::cell::made(value, false),
            native: std::sync::OnceLock::new(),
        }))
    }

    pub(crate) fn get(&self) -> Dynamic {
        crate::std_value::cell::value(&self.0.value).unwrap_or(Dynamic::UNIT)
    }

    /// The strong count and address of the crate's own pointer this
    /// stands for, while its value is in the pointer.
    fn native(&self) -> Option<(usize, usize)> {
        let link = self.0.native.get()?;
        link(&self.get())
    }

    /// rawr's handles, and the crate's pointers but the one rawr's
    /// allocation holds.
    pub(crate) fn strong(&self) -> usize {
        let native = self
            .native()
            .map_or(0, |(count, _)| count.saturating_sub(1));
        crate::Shared::strong_count(&self.0) + native
    }

    /// Whether `self` and `other` point to one allocation: rawr's, or the
    /// crate's own both stand for.
    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        crate::Shared::ptr_eq(&self.0, &other.0)
            || matches!(
                (self.native(), other.native()),
                (Some((_, left)), Some((_, right))) if left == right
            )
    }

    pub(crate) fn weak(&self) -> usize {
        crate::Shared::weak_count(&self.0)
    }

    /// A `Weak` of this allocation, as `Rc::downgrade` gives one.
    pub(crate) fn downgrade(&self) -> Weak {
        Weak(crate::Shared::downgrade(&self.0))
    }

    /// The cell that holds the value, the place `get_mut` and `make_mut`
    /// lend.
    pub(crate) fn cell(&self) -> Dynamic {
        self.0.value.clone()
    }

    /// Whether this is the only pointer to the allocation, strong or weak,
    /// as `get_mut` needs.
    pub(crate) fn unique(&self) -> bool {
        self.strong() == 1 && self.weak() == 0
    }
}

impl Weak {
    /// The allocation as an `Rc` or `Arc`, while a strong pointer to it is
    /// alive, as `Weak::upgrade` gives it.
    pub(crate) fn upgrade(&self) -> Option<Counted> {
        self.0.upgrade().map(Counted)
    }

    /// How many strong pointers the allocation has.
    pub(crate) fn strong(&self) -> usize {
        self.0.strong_count()
    }

    /// How many weak pointers the allocation has.
    pub(crate) fn weak(&self) -> usize {
        self.0.weak_count()
    }

    /// Whether `self` and `other` point to one allocation.
    pub(crate) fn ptr_eq(&self, other: &Self) -> bool {
        self.0.ptr_eq(&other.0)
    }
}

/// What `value` is when it is an `Rc` or `Arc`, read where it is: a copy
/// of the handle would count as one more pointer.
pub(crate) fn with_counted<R>(value: &Dynamic, read: impl FnOnce(&Counted) -> R) -> Option<R> {
    value.read_lock::<Counted>().map(|counted| read(&counted))
}

pub(crate) fn with_weak<R>(value: &Dynamic, read: impl FnOnce(&Weak) -> R) -> Option<R> {
    value.read_lock::<Weak>().map(|weak| read(&weak))
}

/// The value an `Rc` or `Arc` points to, for `==`, ordering and `Debug`;
/// `None` when `value` is no pointer.
pub(crate) fn value(value: &Dynamic) -> Option<Dynamic> {
    with_counted(value, Counted::get)
}

/// Whether `value` is a `Weak`, whose `Debug` is `(Weak)`.
pub(crate) fn is_weak(value: &Dynamic) -> bool {
    value.is::<Weak>()
}

/// A new `Rc` or `Arc` of `value`.
pub(crate) fn new(value: Dynamic) -> Dynamic {
    Dynamic::from(Counted::new(value))
}

/// A new `Rc` or `Arc` of `value`, a crate value's handle, standing for
/// the crate's own pointer `link` reads.
pub(crate) fn native(value: Dynamic, link: Link) -> Dynamic {
    let counted = Counted::new(value);
    let _ = counted.0.native.set(link);
    Dynamic::from(counted)
}

/// The value the `Rc` or `Arc` `value` points to, rawr's strong count of
/// it, and whether `value` is rawr's only pointer to it, strong or weak.
pub(crate) fn pointee(value: &Dynamic) -> Option<(Dynamic, usize, bool)> {
    with_counted(value, |pointer| {
        let strong = crate::Shared::strong_count(&pointer.0);
        let only = strong == 1 && crate::Shared::weak_count(&pointer.0) == 0;
        (pointer.get(), strong, only)
    })
}

/// Link the `Rc` or `Arc` `value` to the crate's own pointer `link` reads,
/// once.
pub(crate) fn link(value: &Dynamic, link: Link) {
    with_counted(value, |pointer| {
        let _ = pointer.0.native.set(link);
    });
}

/// `Weak::new()`: a `Weak` of no allocation.
pub(crate) fn weak() -> Dynamic {
    Dynamic::from(Weak(WeakShared::new()))
}

/// `std::rc::Weak` or `std::sync::Weak` as a path is written with its
/// module: rawr's name for it, `Weak` or `SyncWeak`.
pub(crate) fn std_weak(path: &str) -> Option<&'static str> {
    match path {
        "std::rc::Weak" | "alloc::rc::Weak" => Some("Weak"),
        "std::sync::Weak" | "alloc::sync::Weak" => Some("SyncWeak"),
        _ => None,
    }
}
