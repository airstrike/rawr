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
