//! Type to hold a mutable reference to the target of an evaluation.

use crate::{Dynamic, Position, RawrError, RawrResultOf};
use std::{
    borrow::{Borrow, BorrowMut},
    convert::TryFrom,
};

/// Calculate an offset+len pair given an actual length of the underlying array.
///
/// Negative starting positions count from the end.
///
/// Values going over bounds are limited to the actual length.
#[inline]
pub fn calc_offset_len(length: usize, start: crate::INT, len: crate::INT) -> (usize, usize) {
    let start = if start < 0 {
        usize::try_from(start.unsigned_abs()).map_or(0, |x| length - usize::min(x, length))
    } else if usize::try_from(start).map(|x| x >= length).unwrap_or(true) {
        return (length, 0);
    } else {
        usize::try_from(start).unwrap()
    };

    let len = if len <= 0 {
        0
    } else if usize::try_from(len)
        .map(|x| x > length - start)
        .unwrap_or(true)
    {
        length - start
    } else {
        usize::try_from(len).unwrap()
    };

    (start, len)
}

/// Calculate an offset+len pair given an actual length of the underlying array.
///
/// Negative starting positions count from the end.
///
/// Values going over bounds call the provided closure to return a default value or an error.
#[inline]
#[allow(dead_code)]
pub fn calc_index<E>(
    length: usize,
    index: crate::INT,
    negative_count_from_end: bool,
    err_func: impl FnOnce() -> Result<usize, E>,
) -> Result<usize, E> {
    if length == 0 {
        // Empty array, do nothing
    } else if index < 0 {
        if negative_count_from_end
            && let Ok(abs_index) = usize::try_from(index.unsigned_abs())
            && abs_index <= length
        {
            return Ok(length - abs_index);
        }
    } else if let Ok(index) = usize::try_from(index)
        && index < length
    {
        return Ok(index);
    }

    err_func()
}

/// _(internals)_ A type that encapsulates a mutation target for an expression with side effects.
/// Exported under the `internals` feature only.
///
/// This type is typically used to hold a mutable reference to the target of an indexing or property
/// access operation.
///
/// # Example
///
/// ```
/// # #[cfg(feature = "internals")] {
/// # use rawr_runtime::{Dynamic, Target};
/// // Normal `Dynamic` value
/// let mut value = Dynamic::from(42_i64);
/// let target: Target = value.into();
///
/// // Mutable reference to a `Dynamic` value
/// let mut value = Dynamic::from(42_i64);
/// let value_ref = &mut value;
/// let target: Target = value.into();
/// # }
/// ```
#[derive(Debug)]
#[must_use]
pub enum Target<'a> {
    /// The target is a mutable reference to a [`Dynamic`].
    RefMut(&'a mut Dynamic),
    /// The target is a mutable reference to a _shared_ [`Dynamic`].
    SharedValue {
        /// Lock guard to the shared [`Dynamic`].
        guard: crate::types::dynamic::DynamicWriteLock<'a, Dynamic>,
        /// Copy of the shared value.
        shared_value: Dynamic,
    },
    /// The target is a part of a _shared_ [`Dynamic`]: the part `steps`
    /// reach below it (a field, an element, a payload), itself.
    SharedPart {
        /// Lock guard to the shared [`Dynamic`].
        guard: crate::types::dynamic::DynamicWriteLock<'a, Dynamic>,
        /// The parts below the shared value, each by its index.
        steps: crate::StaticVec<usize>,
    },
    /// The target is a range of an array's elements a stored `&mut [T]`
    /// reaches below its shared handle (D1113): the elements, moved out
    /// while the target lives and put back when it drops.
    Window(Box<Window>),
    /// The target is a temporary [`Dynamic`] value (i.e. its mutation can cause no side effects).
    TempValue(Dynamic),
    /// The target is a bit inside an [`INT`][crate::INT].
    /// This is necessary because directly pointing to a bit inside an [`INT`][crate::INT] is impossible.
    Bit {
        /// Mutable reference to the source [`Dynamic`].
        source: &'a mut Dynamic,
        /// Copy of the boolean bit, as a [`Dynamic`].
        value: Dynamic,
        /// Bit offset.
        bit: u8,
    },
    /// The target is a range of bits inside an [`INT`][crate::INT].
    /// This is necessary because directly pointing to a range of bits inside an [`INT`][crate::INT] is impossible.
    BitField {
        /// Mutable reference to the source [`Dynamic`].
        source: &'a mut Dynamic,
        /// Copy of the integer value of the bits, as a [`Dynamic`].
        value: Dynamic,
        /// Bitmask to apply to the source value (i.e. shifted)
        mask: crate::INT,
        /// Number of bits to right-shift the source value.
        shift: u8,
    },
    /// The target is a byte inside a [`Blob`][crate::Blob].
    /// This is necessary because directly pointing to a [byte][u8] inside a BLOB is impossible.
    BlobByte {
        /// Mutable reference to the source [`Dynamic`].
        source: &'a mut Dynamic,
        /// Copy of the byte at the index, as a [`Dynamic`].
        value: Dynamic,
        /// Offset index.
        index: usize,
    },
    /// The target is a character inside a string.
    /// This is necessary because directly pointing to a [`char`] inside a [`String`] is impossible.
    StringChar {
        /// Mutable reference to the source [`Dynamic`].
        source: &'a mut Dynamic,
        /// Copy of the character at the offset, as a [`Dynamic`].
        value: Dynamic,
        /// Offset index.
        index: usize,
    },
    /// The target is a slice of a string.
    /// This is necessary because directly pointing to a [`char`] inside a [`String`] is impossible.
    StringSlice {
        /// Mutable reference to the source [`Dynamic`].
        source: &'a mut Dynamic,
        /// Copy of the character at the offset, as a [`Dynamic`].
        value: Dynamic,
        /// Offset index.
        start: usize,
        /// End index.
        end: usize,
        /// Is exclusive?
        exclusive: bool,
    },
}

impl<'a> Target<'a> {
    /// Where the place this [`Target`] holds by reference is, for a
    /// debugger to leave it alone while a call holds it (#540): `None` for a
    /// temporary value or one behind a shared handle's lock. Only the
    /// address; it is never read through.
    #[cfg(feature = "debugging")]
    #[must_use]
    pub(crate) fn held_address(&self) -> Option<*const Dynamic> {
        match self {
            Self::RefMut(place) => Some(std::ptr::from_ref::<Dynamic>(place)),
            Self::Bit { source, .. }
            | Self::BitField { source, .. }
            | Self::BlobByte { source, .. }
            | Self::StringChar { source, .. }
            | Self::StringSlice { source, .. } => Some(std::ptr::from_ref::<Dynamic>(source)),
            Self::SharedValue { .. }
            | Self::SharedPart { .. }
            | Self::Window(..)
            | Self::TempValue(..) => None,
        }
    }
    /// Is the [`Target`] a reference pointing to other data?
    #[allow(dead_code)]
    #[inline]
    #[must_use]
    pub const fn is_ref(&self) -> bool {
        match self {
            Self::RefMut(..) => true,
            Self::SharedValue { .. } | Self::SharedPart { .. } | Self::Window(..) => true,
            Self::TempValue(..) => false,
            Self::Bit { .. }
            | Self::BitField { .. }
            | Self::BlobByte { .. }
            | Self::StringChar { .. }
            | Self::StringSlice { .. } => false,
        }
    }
    /// Is the [`Target`] a temp value?
    #[inline]
    #[must_use]
    pub const fn is_temp_value(&self) -> bool {
        match self {
            Self::RefMut(..) => false,
            Self::SharedValue { .. } | Self::SharedPart { .. } | Self::Window(..) => false,
            Self::TempValue(..) => true,
            Self::Bit { .. }
            | Self::BitField { .. }
            | Self::BlobByte { .. }
            | Self::StringChar { .. }
            | Self::StringSlice { .. } => false,
        }
    }
    /// Is the [`Target`] a shared value?
    #[inline]
    #[must_use]
    pub fn is_shared(&self) -> bool {
        match self {
            Self::RefMut(r) => r.is_shared(),
            Self::SharedValue { .. } => true,
            // The part is reached below the shared value; it is not shared.
            Self::SharedPart { .. } | Self::Window(..) => false,
            Self::TempValue(value) => value.is_shared(),
            Self::Bit { .. }
            | Self::BitField { .. }
            | Self::BlobByte { .. }
            | Self::StringChar { .. }
            | Self::StringSlice { .. } => false,
        }
    }
    /// Get the value of the [`Target`] as a [`Dynamic`], cloning a referenced value if necessary.
    #[inline]
    pub fn take_or_clone(self) -> Dynamic {
        match self {
            Self::RefMut(r) => r.clone(), // Referenced value is cloned
            Self::SharedValue { shared_value, .. } => shared_value, // Original shared value is simply taken
            // A referenced part is cloned.
            part @ (Self::SharedPart { .. } | Self::Window(..)) => part.as_ref().clone(),
            Self::TempValue(value) => value, // Owned value is simply taken
            Self::Bit { value, .. }
            | Self::BitField { value, .. }
            | Self::BlobByte { value, .. }
            | Self::StringChar { value, .. }
            | Self::StringSlice { value, .. } => value, // Intermediate value is simply taken
        }
    }
    /// Take a `&mut Dynamic` reference from the `Target`.
    #[inline(always)]
    #[must_use]
    pub fn take_ref(self) -> Option<&'a mut Dynamic> {
        match self {
            Self::RefMut(r) => Some(r),
            _ => None,
        }
    }
    /// Get the source [`Dynamic`] of the [`Target`].
    #[allow(dead_code)]
    #[inline]
    pub fn source(&self) -> &Dynamic {
        match self {
            Self::RefMut(r) => r,
            Self::SharedValue { guard, .. } => guard,
            Self::SharedPart { .. } | Self::Window(..) => self.as_ref(),
            Self::TempValue(value) => value,
            Self::Bit { source, .. }
            | Self::BitField { source, .. }
            | Self::BlobByte { source, .. }
            | Self::StringChar { source, .. }
            | Self::StringSlice { source, .. } => source,
        }
    }
    /// Propagate a changed value back to the original source.
    /// This has no effect for direct references.
    #[inline]
    pub fn propagate_changed_value(&mut self, _pos: Position) -> RawrResultOf<()> {
        match self {
            Self::RefMut(..) | Self::TempValue(..) => (),
            Self::SharedValue { .. } | Self::SharedPart { .. } | Self::Window(..) => (),
            Self::Bit { source, value, bit } => {
                // Replace the bit at the specified index position
                let new_bit = value.as_bool().map_err(|err| {
                    Box::new(crate::ERR::ErrorMismatchDataType(
                        "bool".to_string(),
                        err.to_string(),
                        _pos,
                    ))
                })?;

                let value = &mut *source.write_lock::<crate::INT>().unwrap();

                let index = *bit;

                let mask = 1 << index;
                if new_bit {
                    *value |= mask;
                } else {
                    *value &= !mask;
                }
            }
            Self::BitField {
                source,
                value,
                mask,
                shift,
            } => {
                let shift = *shift;
                let mask = *mask;

                // Replace the bit at the specified index position
                let new_value = value.as_int().map_err(|err| {
                    Box::new(crate::ERR::ErrorMismatchDataType(
                        "integer".to_string(),
                        err.to_string(),
                        _pos,
                    ))
                })?;

                let new_value = (new_value << shift) & mask;
                let value = &mut *source.write_lock::<crate::INT>().unwrap();

                *value &= !mask;
                *value |= new_value;
            }
            Self::BlobByte {
                source,
                value,
                index,
            } => {
                // Replace the byte at the specified index position
                let new_byte = value.as_int().map_err(|err| {
                    Box::new(crate::ERR::ErrorMismatchDataType(
                        "INT".to_string(),
                        err.to_string(),
                        _pos,
                    ))
                })?;

                let value = &mut *source.write_lock::<crate::Blob>().unwrap();

                value[*index] = u8::try_from(new_byte & 0x00ff).unwrap();
            }
            Self::StringChar {
                source,
                value,
                index,
            } => {
                // Replace the character at the specified index position
                let new_ch = value.as_char().map_err(|err| {
                    Box::new(crate::ERR::ErrorMismatchDataType(
                        "char".to_string(),
                        err.to_string(),
                        _pos,
                    ))
                })?;

                let s = &mut *source.write_lock::<crate::ImmutableString>().unwrap();

                *s = s
                    .chars()
                    .enumerate()
                    .map(|(i, ch)| if i == *index { new_ch } else { ch })
                    .collect();
            }
            Self::StringSlice {
                source,
                start,
                end,
                value,
                exclusive,
            } => {
                let s = &mut *source.write_lock::<crate::ImmutableString>().unwrap();

                let n = s.chars().count();
                let vs = s.chars().take(*start);
                let ve = if *exclusive {
                    let end = if *end > n { n } else { *end };
                    s.chars().skip(end)
                } else if n == 0 {
                    s.chars().skip(usize::MAX)
                } else {
                    let end = if *end >= n { n - 1 } else { *end };
                    s.chars().skip(end + 1)
                };
                *s = vs.chain(value.to_string().chars()).chain(ve).collect();
            }
        }

        Ok(())
    }
}

/// The elements `low..` of the array a stored `&mut [T]` reaches (D1113),
/// at `steps` below its shared handle `handle`. They are moved out of the
/// array under the handle's lock, which is then released, so another view
/// of the same array (`split_at_mut`'s other half) is reached while this
/// one is used. They are moved back when the window drops. Nothing is
/// copied.
#[derive(Debug)]
pub struct Window {
    handle: Dynamic,
    steps: crate::StaticVec<usize>,
    low: usize,
    elements: Dynamic,
}

impl Window {
    /// The elements `low..high` of the array at `steps` below `handle`,
    /// moved out. `None` when no array that long is there, or its lock is
    /// held.
    pub(crate) fn take(
        mut handle: Dynamic,
        steps: crate::StaticVec<usize>,
        low: usize,
        high: usize,
    ) -> Option<Self> {
        let elements = {
            let mut guard = handle.write_lock::<Dynamic>()?;
            let mut place = &mut *guard;
            for &step in &steps {
                place = place.part_mut(step)?;
            }
            let mut array = place.as_array_mut().ok()?;
            let taken = array.get_mut(low..high)?;
            taken
                .iter_mut()
                .map(Dynamic::take)
                .collect::<crate::Array>()
        };
        Some(Self {
            handle,
            steps,
            low,
            elements: Dynamic::from_array(elements),
        })
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        let Ok(elements) = self.elements.take().into_array() else {
            return;
        };
        // Rustc's borrows keep every other use of the array off it while
        // this view lives, so the lock is free, or another thread's view
        // holds it for a moment.
        let Some(mut guard) = self.handle.waited_write_lock() else {
            return;
        };
        let mut place = &mut *guard;
        for &step in &self.steps {
            let Some(part) = place.part_mut(step) else {
                return;
            };
            place = part;
        }
        let Ok(mut array) = place.as_array_mut() else {
            return;
        };
        for (slot, element) in array.iter_mut().skip(self.low).zip(elements) {
            *slot = element;
        }
    }
}

impl<'a> TryFrom<&'a mut Dynamic> for Target<'a> {
    type Error = RawrError;

    #[inline]
    fn try_from(value: &'a mut Dynamic) -> Result<Self, Self::Error> {
        if value.is_shared() {
            // Cloning is cheap for a shared value
            let shared_value = value.clone();
            let Some(guard) = value.write_lock::<Dynamic>() else {
                return Err(
                    crate::EvalAltResult::ErrorDataRace(String::new(), Position::NONE).into(),
                );
            };
            return Ok(Self::SharedValue {
                guard,
                shared_value,
            });
        }

        Ok(Self::RefMut(value))
    }
}

impl AsRef<Dynamic> for Target<'_> {
    #[inline]
    fn as_ref(&self) -> &Dynamic {
        match self {
            Self::RefMut(r) => r,
            Self::SharedValue { guard, .. } => guard,
            Self::SharedPart { guard, steps } => steps.iter().fold(&**guard, |place, &step| {
                place
                    .part(step)
                    .expect("a shared part checked when it was reached")
            }),
            Self::Window(window) => &window.elements,
            Self::TempValue(value) => value,
            Self::StringSlice { value, .. } => value,
            Self::Bit { value, .. }
            | Self::BitField { value, .. }
            | Self::BlobByte { value, .. }
            | Self::StringChar { value, .. } => value,
        }
    }
}

impl Borrow<Dynamic> for Target<'_> {
    #[inline(always)]
    fn borrow(&self) -> &Dynamic {
        self.as_ref()
    }
}

impl AsMut<Dynamic> for Target<'_> {
    #[inline]
    fn as_mut(&mut self) -> &mut Dynamic {
        match self {
            Self::RefMut(r) => r,
            Self::SharedValue { guard, .. } => &mut *guard,
            Self::SharedPart { guard, steps } => steps.iter().fold(&mut **guard, |place, &step| {
                place
                    .part_mut(step)
                    .expect("a shared part checked when it was reached")
            }),
            Self::Window(window) => &mut window.elements,
            Self::TempValue(value) => value,
            Self::StringSlice { value, .. } => value,
            Self::Bit { value, .. }
            | Self::BitField { value, .. }
            | Self::BlobByte { value, .. }
            | Self::StringChar { value, .. } => value,
        }
    }
}

impl BorrowMut<Dynamic> for Target<'_> {
    #[inline(always)]
    fn borrow_mut(&mut self) -> &mut Dynamic {
        self.as_mut()
    }
}

impl<T: Into<Dynamic>> From<T> for Target<'_> {
    #[inline(always)]
    fn from(value: T) -> Self {
        Self::TempValue(value.into())
    }
}
