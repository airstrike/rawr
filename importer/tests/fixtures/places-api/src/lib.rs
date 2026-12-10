//! The conformance matrix of a native value's fields (D1193.6): public
//! and private fields of concrete, generic, lifetime-carrying, unsized and
//! packed structs, each holding a `Copy`, owned, reference, `Box`,
//! `PhantomData` or private-typed value. Its canonical copy projects every
//! field, and its shape record lists every field.
#![allow(dead_code)]

use std::marker::PhantomData;

/// A type the crate keeps to itself, held in other types' fields.
struct Secret(u32);

/// A queue a borrowing struct lends `&mut`.
pub struct Bus<M> {
    queue: Vec<M>,
}

/// A trait a borrowing struct holds an object of.
pub trait Window {}

/// A concrete struct with a public and a private field of each kind.
pub struct Concrete {
    pub count: u32,
    status: u8,
    pub name: String,
    label: String,
    pub boxed: Box<u64>,
    hidden: Box<u64>,
    marker: PhantomData<fn() -> u8>,
    secret: Secret,
}

/// A generic struct, its parameters bounded and defaulted.
pub struct Generic<T: Clone, const N: usize = 2>
where
    T: Default,
{
    pub items: [T; N],
    first: T,
    boxed: Box<T>,
    marker: PhantomData<T>,
}

/// A struct that borrows for a region, as iced's `Shell<'a, Message>`.
pub struct Shell<'a, M> {
    bus: &'a mut Bus<M>,
    window: &'a dyn Window,
    pub status: u8,
    seen: &'a u32,
    secret: Secret,
}

/// A tuple struct, its fields named by index.
pub struct Tagged(pub u8, Secret, Box<str>);

/// A struct whose tail is unsized.
pub struct Unsized {
    len: usize,
    pub data: [u8],
}

/// A struct whose tail may be unsized.
pub struct Tail<T: ?Sized> {
    pub count: u32,
    tail: T,
}

/// A packed struct, whose fields are read by copy.
#[repr(C, packed)]
pub struct Packed {
    tag: u8,
    pub size: u32,
}

pub mod nested {
    /// A private type of a nested module.
    struct Hidden {
        depth: u8,
    }

    /// A struct holding it, beside a crate-visible field.
    pub struct Holder {
        hidden: Hidden,
        pub(crate) level: u16,
    }

    pub(crate) fn holder() -> Holder {
        Holder {
            hidden: Hidden { depth: 13 },
            level: 14,
        }
    }
}

/// A private struct that borrows, as smallvec's `SetLenOnDrop<'a>`: its
/// family is no more visible than it (E0446).
struct Kept<'a> {
    bytes: &'a [u8],
}

/// A field declared under each of two `cfg`s, as objc2's
/// `AutoreleasePool::inner`: a family under each.
pub struct Pool<'p> {
    #[cfg(debug_assertions)]
    inner: Option<&'p Secret>,
    #[cfg(not(debug_assertions))]
    inner: PhantomData<&'p Secret>,
}

/// A borrow of a parameter that may be unsized, as futures-channel's
/// `Recv<'a, St: ?Sized>`, whose last field names the struct's lifetime
/// and its parameter (E0309).
pub struct Recv<'a, St: ?Sized> {
    stream: &'a mut St,
}

/// A borrow of a type that may be unsized through a parameter, as
/// futures-util's `MutexGuard<'a, T: ?Sized>` holds `&'a Mutex<T>`.
pub struct Guard<'a, T: ?Sized> {
    held: &'a Tail<T>,
}

/// A trait over a lifetime with an associated type.
pub trait Component<'a> {
    /// What it keeps.
    type State;
}

/// A field that projects through a bound at the struct's lifetime, as
/// iced_widget's `Overlay<'a, 'b, C, ..>` holds `C::State`: no family can
/// be written for it (E0212).
pub struct Overlay<'a, C: Component<'a>> {
    state: &'a C::State,
}

mod cache {
    /// A type of a private module.
    pub struct Cache;
}

/// A field named as a private module of its own, as swash's
/// `ScalerBuilder::hinting_cache`.
pub struct Builder<'a> {
    cache: &'a mut cache::Cache,
    size: u32,
}

/// A bound that binds an associated type to a borrow, as rangemap's
/// `Union<'a, T, L, R>`: no family can be written for it (E0582).
pub struct Union<'a, T, L: Iterator<Item = &'a T>> {
    left: L,
    at: &'a T,
}

/// Values of each struct, which code outside the crate can't build.
pub mod made {
    use super::*;

    pub fn concrete() -> Concrete {
        Concrete {
            count: 1,
            status: 2,
            name: "name".into(),
            label: "label".into(),
            boxed: Box::new(3),
            hidden: Box::new(4),
            marker: PhantomData,
            secret: Secret(5),
        }
    }

    pub fn generic<T: Clone + Default, const N: usize>() -> Generic<T, N> {
        Generic {
            items: std::array::from_fn(|_| T::default()),
            first: T::default(),
            boxed: Box::default(),
            marker: PhantomData,
        }
    }

    pub fn bus<M>() -> Bus<M> {
        Bus { queue: Vec::new() }
    }

    pub fn shell<'a, M>(
        bus: &'a mut Bus<M>,
        window: &'a dyn Window,
        seen: &'a u32,
    ) -> Shell<'a, M> {
        Shell {
            bus,
            window,
            status: 6,
            seen,
            secret: Secret(7),
        }
    }

    pub fn tagged() -> Tagged {
        Tagged(8, Secret(9), "tag".into())
    }

    pub fn tail<T>(tail: T) -> Box<Tail<T>> {
        Box::new(Tail { count: 10, tail })
    }

    pub fn packed() -> Packed {
        Packed { tag: 11, size: 12 }
    }

    pub fn holder() -> nested::Holder {
        nested::holder()
    }
}
