//! A struct literal built in native storage at its recorded offsets
//! (D1197.3), as a from-source `Tag(TypeId::of::<T>())` of iced's private
//! `Tag` field: the struct's layout is allocated, each field is written
//! once, and the finished value passes to native code by value. Each
//! field written is dropped exactly once: with its literal when it is
//! never finished, with the value when native code doesn't take it, and
//! by native code when it does.

use std::alloc::Layout;
use std::any::TypeId;
use std::mem::ManuallyDrop;
use std::ptr::NonNull;

use super::family::Binding;
use super::{Drops, Error, Layouts, Record, Shape};
use crate::scope::Fixed;
use crate::std_value::type_id::Key;

/// What dropping a value in native storage runs.
enum Glue {
    /// Nothing.
    None,
    /// The drop of the type rawr names.
    Drop(unsafe fn(*mut ())),
    /// Each field's own, at its offset.
    Fields(Vec<(usize, Glue)>),
}

impl Glue {
    /// The glue a binding gives its type, where it names one.
    fn of(binding: Binding) -> Self {
        binding.glue().map_or(Self::None, Self::Drop)
    }

    /// Drop the value at `place`.
    ///
    /// # Safety
    ///
    /// `place` holds a valid value of the type this glue drops, which
    /// nothing uses again.
    unsafe fn run(&self, place: *mut u8) {
        match self {
            Self::None => {}
            // SAFETY: the caller's.
            Self::Drop(drop) => unsafe { drop(place.cast()) },
            Self::Fields(fields) => {
                for (offset, glue) in fields {
                    // SAFETY: the caller's: each field lies inside the
                    // value and holds a valid value of its glue's type.
                    unsafe { glue.run(place.add(*offset)) };
                }
            }
        }
    }
}

/// Storage of `shape`, aligned, never read before it is written.
fn allocate(shape: Shape) -> NonNull<u8> {
    let Some(layout) = layout(shape) else {
        // A zero-sized value needs no bytes, only an aligned address.
        return NonNull::new(std::ptr::without_provenance_mut(shape.align()))
            .unwrap_or(NonNull::dangling());
    };
    // SAFETY: the layout's size is not zero.
    let place = unsafe { std::alloc::alloc(layout) };
    NonNull::new(place).unwrap_or_else(|| std::alloc::handle_alloc_error(layout))
}

/// Free storage [`allocate`] gave for `shape`, without dropping what it
/// holds.
///
/// # Safety
///
/// `place` is what `allocate(shape)` returned, and nothing uses it again.
unsafe fn free(place: NonNull<u8>, shape: Shape) {
    if let Some(layout) = layout(shape) {
        // SAFETY: the caller's: `allocate` allocated it with this layout.
        unsafe { std::alloc::dealloc(place.as_ptr(), layout) };
    }
}

/// The allocation's layout of `shape`, `None` when it takes no bytes.
fn layout(shape: Shape) -> Option<Layout> {
    let layout = Layout::from_size_align(shape.size(), shape.align())
        .expect("a record's parse admits only power-of-two alignments that divide their size");
    (layout.size() > 0).then_some(layout)
}

/// A struct literal of a recorded instance, in native storage, with some
/// of its fields written.
#[must_use = "a literal is finished into a native value, or its fields are dropped"]
pub struct Literal<'l> {
    layouts: &'l Layouts,
    record: &'l Record,
    family: Binding,
    place: NonNull<u8>,
    /// Each field's glue, once it is written, by its index in the record.
    written: Vec<Option<Glue>>,
}

impl<'l> Literal<'l> {
    /// A literal of the instance `key`, with no field written.
    ///
    /// # Errors
    ///
    /// When no record is of `key` or a cross-check found it unlike this
    /// build ([`Layouts::check`]), its family's type has another shape, or
    /// the type implements `Drop` and rawr can't name it to drop it.
    pub fn new(layouts: &'l Layouts, key: &Key) -> Result<Self, Error> {
        let record = layouts.minting(key)?;
        let family = layouts.binding(record.family(), record.shape())?;
        if record.drops() == Drops::Own && family.glue().is_none() {
            return Err(Error::Undroppable(key.clone()));
        }
        Ok(Self {
            layouts,
            record,
            family,
            place: allocate(record.shape()),
            written: record.fields().iter().map(|_| None).collect(),
        })
    }

    /// Write `value` into the field `field`, which holds a `T`.
    ///
    /// # Errors
    ///
    /// When the record has no such field, it is written already, or it
    /// doesn't hold a `T`. `value` is dropped then.
    pub fn write<T: 'static>(&mut self, field: &str, value: T) -> Result<(), Error> {
        let (index, offset, binding) = self.slot(field)?;
        if binding.id() != TypeId::of::<Fixed<T>>() {
            return Err(Error::Mismatch(self.record.fields()[index].label().into()));
        }
        // SAFETY: the field's family is bound to `Fixed<T>`, so it holds a
        // `T`, whose shape the binding checked against the field's. The
        // record's parse put the field inside the struct and aligned in
        // it, the storage is the struct's and aligned to it, and the field
        // is not written yet, so nothing is overwritten undropped.
        unsafe { self.place.add(offset).cast::<T>().write(value) };
        self.written[index] = Some(Glue::of(binding));
        Ok(())
    }

    /// Move the finished literal `value` into the field `field`, which
    /// holds its type: a private type's own literal, as one rawr can't
    /// name. Its drop becomes this literal's.
    ///
    /// # Errors
    ///
    /// When the record has no such field, it is written already, or it
    /// doesn't hold `value`'s type. `value` is dropped then.
    pub fn put(&mut self, field: &str, value: Native<'_>) -> Result<(), Error> {
        let (index, offset, binding) = self.slot(field)?;
        if binding.id() != value.family.id() {
            return Err(Error::Mismatch(self.record.fields()[index].label().into()));
        }
        let value = ManuallyDrop::new(value);
        // SAFETY: the field holds the type `value` is, both of one shape:
        // its family's key is the field's, and a key is bound to one shape.
        // The field lies inside this struct's storage, which is not
        // `value`'s, and is not written yet.
        unsafe {
            std::ptr::copy_nonoverlapping(
                value.place.as_ptr(),
                self.place.as_ptr().add(offset),
                binding.shape().size(),
            );
        }
        // SAFETY: `value`'s bytes now live in the field, so its storage is
        // freed without its drop, which moves to this literal, and
        // `ManuallyDrop` keeps it from running twice.
        let glue = unsafe {
            free(value.place, value.record.shape());
            std::ptr::read(&value.glue)
        };
        self.written[index] = Some(glue);
        Ok(())
    }

    /// The finished value, every field written.
    ///
    /// # Errors
    ///
    /// When a field is not written yet. The fields written are dropped.
    pub fn finish(self) -> Result<Native<'l>, Error> {
        if let Some(unwritten) = self.written.iter().position(Option::is_none) {
            return Err(Error::Unwritten(self.record.fields()[unwritten].label()));
        }
        let mut literal = ManuallyDrop::new(self);
        // The literal is not dropped, so its fields' glue moves out of it
        // here, and its storage passes to the value.
        let written = std::mem::take(&mut literal.written);
        let glue = match (literal.family.glue(), literal.record.drops()) {
            (Some(drop), _) => Glue::Drop(drop),
            (None, Drops::None) => Glue::None,
            (None, Drops::Fields | Drops::Own) => Glue::Fields(
                literal
                    .record
                    .fields()
                    .iter()
                    .zip(written)
                    .filter_map(|(slot, glue)| Some((slot.offset(), glue?)))
                    .collect(),
            ),
        };
        Ok(Native {
            record: literal.record,
            family: literal.family,
            place: literal.place,
            glue,
        })
    }

    /// The index, offset and family binding of the unwritten field
    /// `field`.
    fn slot(&self, field: &str) -> Result<(usize, usize, Binding), Error> {
        let (index, slot) = self.record.field(field).ok_or_else(|| Error::NoField {
            owner: self.record.key().clone(),
            field: field.into(),
        })?;
        if self.written[index].is_some() {
            return Err(Error::Written(slot.label()));
        }
        let binding = self.layouts.binding(slot.family(), slot.shape())?;
        Ok((index, slot.offset(), binding))
    }
}

impl Drop for Literal<'_> {
    fn drop(&mut self) {
        for (slot, glue) in self.record.fields().iter().zip(&self.written) {
            if let Some(glue) = glue {
                // SAFETY: the field was written with a valid value of the
                // glue's type, and the literal ends here.
                unsafe { glue.run(self.place.as_ptr().add(slot.offset())) };
            }
        }
        // SAFETY: `allocate` gave the storage for the record's shape, and
        // the literal ends here.
        unsafe { free(self.place, self.record.shape()) };
    }
}

/// A finished struct literal in native storage. rawr owns it while native
/// code hasn't taken it by value, and drops it if native code never does.
#[must_use = "a native value is taken by native code, or dropped"]
pub struct Native<'l> {
    record: &'l Record,
    family: Binding,
    place: NonNull<u8>,
    glue: Glue,
}

impl Native<'_> {
    /// The value, moved out of its storage to native code, as a `T`.
    ///
    /// # Errors
    ///
    /// When it is not a `T`. It is dropped then.
    pub fn take<T: 'static>(self) -> Result<T, Error> {
        if self.family.id() != TypeId::of::<Fixed<T>>() {
            return Err(Error::Mismatch(self.record.name().into()));
        }
        let value = ManuallyDrop::new(self);
        // SAFETY: the value's family is bound to `Fixed<T>`, so its
        // storage, written field by field at rustc's offsets of `T`'s
        // fields, holds a `T`. It moves out once: its storage is freed
        // without its drop, and `ManuallyDrop` keeps the drop from running.
        unsafe {
            let taken = value.place.cast::<T>().read();
            free(value.place, value.record.shape());
            drop(std::ptr::read(&value.glue));
            Ok(taken)
        }
    }

    /// The `TypeId` key of the instance it is.
    #[must_use]
    pub const fn key(&self) -> &Key {
        self.record.key()
    }
}

impl Drop for Native<'_> {
    fn drop(&mut self) {
        // SAFETY: the storage holds the finished value, which ends here,
        // and `allocate` gave it for the record's shape.
        unsafe {
            self.glue.run(self.place.as_ptr());
            free(self.place, self.record.shape());
        }
    }
}
