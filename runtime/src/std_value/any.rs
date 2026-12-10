//! std's `dyn Any`: a value of any `'static` type that knows its type.
//!
//! At runtime a `dyn Any` is an [`Object`]: a program's value with its
//! type's key, rawr's name of the type a downcast compares as std compares
//! `TypeId`s, or a value native code made, whose type rawr can't name.
//!
//! A crate's `Box<dyn Any>`, as iced_core's `tree::State::Some` holds,
//! crosses as that object. One rawr made is boxed for native code as a
//! [`Held`] of it ([`boxed`]), so native code keeps it as any value, and it
//! crosses back as the same object ([`shared`], [`into_dynamic`]). Its value
//! is shared, so a `downcast_mut` changes the value the native box holds.

use std::any::Any;

use crate::{Dynamic, ImmutableString};

/// A `dyn Any` at runtime.
#[derive(Clone)]
pub struct Object(Content);

#[derive(Clone)]
enum Content {
    /// A program's value and its type's key.
    Typed {
        value: Dynamic,
        key: ImmutableString,
    },
    /// A value native code boxed, which stays in its box.
    Native,
}

/// A `dyn Any` native code made, which rawr can't compare with a type or
/// take out of its box: rawr doesn't support it yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Native;

impl std::fmt::Display for Native {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a `Box<dyn Any>` that native code made is not supported in Rawr yet")
    }
}

impl std::error::Error for Native {}

impl Object {
    /// The object of `value`, of the type `key` names, at runtime. The
    /// value is shared, so a mutable downcast changes it where the object
    /// is.
    #[must_use]
    pub fn new(value: Dynamic, key: ImmutableString) -> Dynamic {
        Self(Content::Typed {
            value: value.into_shared(),
            key,
        })
        .into_dynamic()
    }

    /// The object at runtime, whose `Debug` is std's.
    fn into_dynamic(self) -> Dynamic {
        static REGISTERED: std::sync::Once = std::sync::Once::new();
        REGISTERED.call_once(crate::host::debug::register::<Self>);
        Dynamic::from(self)
    }

    /// The value, when its type is the one `key` names: `None` for another
    /// type, and [`Native`] for a value native code made.
    pub fn typed(&self, key: &str) -> Result<Option<&Dynamic>, Native> {
        match &self.0 {
            Content::Typed { value, key: own } => {
                Ok((!own.is_empty() && own.as_str() == key).then_some(value))
            }
            Content::Native => Err(Native),
        }
    }
}

impl std::fmt::Debug for Object {
    /// std's `Debug` of a `dyn Any`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Any { .. }")
    }
}

/// What a native `Box<dyn Any>` made of a program's [`Object`] holds: a
/// handle to the object.
struct Held(Dynamic);

/// The native `Box<dyn Any>` of `object`, a program's `dyn Any`, as a
/// crate takes it.
#[must_use]
pub fn boxed(object: Dynamic) -> Box<dyn Any + Send + Sync> {
    Box::new(Held(object.into_shared()))
}

/// The `dyn Any` a native box holds, as a crate's `&Box<dyn Any>` lends
/// it: a handle to the program's object it holds, or an object of a value
/// native code made.
#[must_use]
pub fn lent(native: &dyn Any) -> Dynamic {
    native.downcast_ref::<Held>().map_or_else(
        || Object(Content::Native).into_dynamic(),
        |held| held.0.clone(),
    )
}

/// A native box that shares what `native` holds, as a field's copy reads
/// it: its program's object, or an object of a value native code made.
#[must_use]
pub fn shared(native: &dyn Any) -> Box<dyn Any + Send + Sync> {
    Box::new(Held(lent(native)))
}

/// The `dyn Any` a native box native code gave holds: the program's
/// object it holds. A value native code made stays in its box, which
/// [`Native`] refuses, as it is never copied out of it.
pub fn into_dynamic(native: Box<dyn Any>) -> Result<Dynamic, Native> {
    native
        .downcast::<Held>()
        .map(|held| held.0)
        .map_err(|_| Native)
}

#[cfg(test)]
mod tests {
    use super::{boxed, into_dynamic, lent, shared, Object};
    use crate::Dynamic;

    /// A program's object boxed for native code crosses back as the same
    /// object, through a lend, a copy of the box or the box itself; one
    /// native code made is refused where it is downcast or taken (#2761).
    #[test]
    fn a_boxed_object_crosses_back_as_itself() {
        let object = Object::new(Dynamic::from(7_i64), "i32".into());
        let native: Box<dyn std::any::Any> = boxed(object);
        for crossed in [
            lent(&*native),
            lent(&*shared(&*native)),
            into_dynamic(native).expect("a program's object crosses back"),
        ] {
            let read = crossed.read_lock::<Object>().expect("a `dyn Any` object");
            assert_eq!(
                read.typed("i32").ok().flatten().map(Dynamic::as_int),
                Some(Ok(7))
            );
            assert!(matches!(read.typed("u8"), Ok(None)));
        }
        let made: Box<dyn std::any::Any> = Box::new(3_u8);
        let crossed = lent(&*made);
        let read = crossed.read_lock::<Object>().expect("a `dyn Any` object");
        assert!(read.typed("u8").is_err());
        assert!(into_dynamic(made).is_err());
    }
}
