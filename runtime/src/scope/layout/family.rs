//! The frame key each recorded family is bound to. A family rawr's own
//! crates can name is bound to its [`Family`]'s `TypeId`, the key its
//! lends and typed tokens use, so a record's token finds the frames they
//! make. A family nothing binds, as a private type's, takes the next
//! marker the first time a token or literal reads it (D1197.5), fixed for
//! the life of the process (D1163.4).

use std::any::TypeId;
use std::sync::PoisonError;

use super::{Error, Layouts, Shape};
use crate::scope::{Family, Fixed};

/// A type with the lifetimes it is declared with, its struct's own
/// parameter as `'x`, as a record file spells a family: `&'x mut
/// iced_core::shell::Bus<M>`, or a type's `TypeId` key when it carries no
/// lifetime.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Key(Box<str>);

impl Key {
    /// The family `text` spells.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self(text.into())
    }

    /// The family's text.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.0
    }
}

/// What a family is bound to: the key of its frames, the shape of its
/// type and, where rawr can name the type, its drop.
#[derive(Clone, Copy)]
pub(super) struct Binding {
    id: TypeId,
    shape: Shape,
    glue: Option<unsafe fn(*mut ())>,
}

impl Binding {
    /// The key of the family's frames.
    pub(super) const fn id(self) -> TypeId {
        self.id
    }

    /// The shape of the family's type.
    pub(super) const fn shape(self) -> Shape {
        self.shape
    }

    /// The drop of a value of the family's type, where rawr names it.
    pub(super) const fn glue(self) -> Option<unsafe fn(*mut ())> {
        self.glue
    }
}

/// Drop the `T` at `place`.
///
/// # Safety
///
/// `place` holds a valid `T` that nothing uses again.
unsafe fn drop_in_place<T>(place: *mut ()) {
    // SAFETY: the caller's.
    unsafe { place.cast::<T>().drop_in_place() }
}

impl Layouts {
    /// Bind the family `key` to `F`, whose `TypeId` keys every lend and
    /// typed token of it, so a token minted from a record finds the frames
    /// they make. A recorded instance of the family must have `F`'s name,
    /// size, alignment and need of a drop. Binding a family again to the
    /// same `F` does nothing.
    ///
    /// # Errors
    ///
    /// When `F`'s type is not the recorded one, or the family is already
    /// bound to another key, or was read before with no binding and took a
    /// marker.
    ///
    /// # Safety
    ///
    /// `F::Of<'x>`, at every `'x`, is the type `key` spells with its
    /// struct's lifetime parameter at `'x`, in the build these records
    /// were admitted for.
    pub unsafe fn bind<F: Family>(&self, key: &Key) -> Result<(), Error> {
        let shape = Shape::of::<F::Of<'static>>();
        if let Some(record) = self
            .by_family
            .get(key)
            .and_then(|key| self.records.get(key))
        {
            let name = std::any::type_name::<F::Of<'static>>();
            if record.name() != name || record.shape() != shape {
                return Err(Error::Unlike {
                    family: key.clone(),
                    name,
                });
            }
        }
        let binding = Binding {
            id: TypeId::of::<F>(),
            shape,
            glue: shape
                .needs_drop()
                .then_some(drop_in_place::<F::Of<'static>> as unsafe fn(*mut ())),
        };
        let mut families = self
            .families
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        match families.get(key) {
            Some(bound) if bound.id == binding.id => Ok(()),
            Some(_) => Err(Error::Fixed(key.clone())),
            None => {
                families.insert(key.clone(), binding);
                Ok(())
            }
        }
    }

    /// Bind the types the runtime names itself, which a field of a
    /// recorded struct may hold, as `TypeId` in iced's `Tag`.
    pub(super) fn bind_known(&self) {
        macro_rules! known {
            ($($key:literal => $type:ty),* $(,)?) => {$(
                // SAFETY: `Fixed<T>::Of<'x>` is `T` at every `'x`, and
                // `T` is the type the key spells, which carries no
                // lifetime.
                let bound = unsafe { self.bind::<Fixed<$type>>(&Key::new($key)) };
                debug_assert!(bound.is_ok(), "nothing is bound before the runtime's own types");
            )*};
        }
        known! {
            "()" => (),
            "bool" => bool,
            "char" => char,
            "i8" => i8,
            "i16" => i16,
            "i32" => i32,
            "i64" => i64,
            "i128" => i128,
            "isize" => isize,
            "u8" => u8,
            "u16" => u16,
            "u32" => u32,
            "u64" => u64,
            "u128" => u128,
            "usize" => usize,
            "f32" => f32,
            "f64" => f64,
            "alloc::string::String" => String,
            "core::time::Duration" => std::time::Duration,
            "core::any::TypeId" => TypeId,
        }
    }

    /// The binding of the family `key`, whose type has `shape`: the one
    /// [`Layouts::bind`] made, else a marker this read fixes.
    pub(super) fn binding(&self, key: &Key, shape: Shape) -> Result<Binding, Error> {
        let read = |binding: Binding| {
            if binding.shape == shape {
                Ok(binding)
            } else {
                Err(Error::Shape(key.clone()))
            }
        };
        if let Some(bound) = self
            .families
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
        {
            return read(*bound);
        }
        let mut families = self
            .families
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        // Another thread may have fixed it since the read.
        if let Some(bound) = families.get(key) {
            return read(*bound);
        }
        let id = crate::std_value::marker::next().ok_or_else(|| Error::Markers(key.clone()))?;
        let binding = Binding {
            id,
            shape,
            glue: None,
        };
        families.insert(key.clone(), binding);
        Ok(binding)
    }
}
