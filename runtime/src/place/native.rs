//! Typed storage access; all borrowed pointers remain inside `scope`.

use super::ownership::Owner;
use super::{failure, Access, Operation, Place, Policy, Storage};
use crate::host::runtime::Witness;
use crate::{Dynamic, RawrResult, RawrResultOf, Shared};
use std::any::Any;
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    // A read already holding an owned value's mutex on this thread lends
    // its actual shared reference. Reentry may share that loan; no other
    // thread can find it, so a merely Send value never acquires Sync rights.
    static READS: RefCell<HashMap<usize, crate::scope::Nonce>> = RefCell::default();
}

struct Reading(usize);

impl Drop for Reading {
    fn drop(&mut self) {
        READS.with_borrow_mut(|reads| reads.remove(&self.0));
    }
}

/// The scope family a place's storage is lent under: its value's own, so
/// a field's frame of that type ([`crate::scope::field`]), and a pointer's
/// referent's ([`crate::scope::deref`]), is a place too.
type Family<P> = crate::scope::Fixed<<P as Policy>::Value>;

enum Source<P: Policy> {
    Borrowed(crate::scope::Nonce),
    Owned(<P::Owner as Owner<P::Value>>::Stored),
    /// A `static` of native code's, which lives as long as the program
    /// (#1442): reached where it is, never written.
    Static(fn() -> &'static P::Value),
}

impl<P: Policy> Source<P> {
    fn access<R>(
        &self,
        mutable: bool,
        visit: impl FnOnce(Access<'_, P::Value>) -> RawrResultOf<R>,
    ) -> RawrResultOf<R> {
        match self {
            Self::Static(_) if mutable => {
                Err(failure("cannot borrow a static item as mutable (E0596)"))
            }
            Self::Static(value) => visit(Access::Shared(value())),
            Self::Borrowed(nonce) if mutable => {
                crate::scope::with::<Family<P>, _>(*nonce, |value| visit(Access::Mutable(value)))
                    .map_err(|error| failure(error.to_string()))?
            }
            Self::Borrowed(nonce) => {
                crate::scope::with_ref::<Family<P>, _>(*nonce, |value| visit(Access::Shared(value)))
                    .map_err(|error| failure(error.to_string()))?
            }
            Self::Owned(value) => {
                let identity = std::ptr::from_ref(self).addr();
                if let Some(nonce) = READS.with_borrow(|reads| reads.get(&identity).copied()) {
                    return if mutable {
                        Err(failure("the owned native place is shared"))
                    } else {
                        crate::scope::with_ref::<Family<P>, _>(nonce, |value| {
                            visit(Access::Shared(value))
                        })
                        .map_err(|error| failure(error.to_string()))?
                    };
                }
                P::Owner::access(value, mutable, |value| {
                    if mutable {
                        visit(value)
                    } else {
                        crate::scope::lend_ref::<Family<P>, _>(value.read(), |nonce| {
                            READS.with_borrow_mut(|reads| reads.insert(identity, nonce));
                            let _reading = Reading(identity);
                            crate::scope::with_ref::<Family<P>, _>(nonce, |value| {
                                visit(Access::Shared(value))
                            })
                            .map_err(|error| failure(error.to_string()))?
                        })
                    }
                })
            }
        }
    }
}

impl<P: Policy> Storage for Source<P> {
    fn invoke(
        &self,
        witness: &Witness,
        path: &[usize],
        operation: Operation,
        arguments: &mut [Dynamic],
        rest: Option<&mut crate::scope::Rest<'_>>,
    ) -> RawrResult {
        self.access(operation.mutable(), |value| {
            P::project(value, witness, path, operation, arguments, rest)
        })
    }

    fn reach(
        &self,
        _witness: &Witness,
        path: &[usize],
        mutable: bool,
        visit: &mut dyn FnMut(Access<'_, dyn Any>) -> RawrResult,
    ) -> RawrResult {
        self.access(mutable, |value| P::reach_element(value, path, visit))
    }

    fn copies(&self, path: &[usize]) -> bool {
        P::copies_at(path)
    }

    fn lasting(&self) -> Option<Box<dyn Any>> {
        let Self::Static(value) = self else {
            return None;
        };
        let value: *const dyn Any = value();
        Some(Box::new(value))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// An operation on the value a place names itself, its own element or
/// root, under the claim already held on it.
pub(super) fn leaf<P: Policy>(
    mut value: Access<'_, P::Value>,
    witness: &Witness,
    operation: Operation,
    arguments: &mut [Dynamic],
    rest: Option<&mut crate::scope::Rest<'_>>,
) -> RawrResult {
    if operation == Operation::SwapValues {
        let other = super::argument(arguments, 0)?;
        let other = super::get(&other)
            .ok_or_else(|| failure("a native swap operand must be a checked place"))?;
        return access::<P, _>(&other, witness, |other| {
            std::mem::swap(value.write()?, other);
            Ok(Dynamic::UNIT)
        });
    }
    P::invoke(value, witness, operation, arguments, rest)
}

fn checked<P: Policy>(source: Source<P>, witness: &Witness, mutable: bool) -> RawrResultOf<Place> {
    if !P::accepts(witness) {
        return Err(failure(
            "the native place's concrete type does not match its witness",
        ));
    }
    Ok(Place {
        witness: witness.clone(),
        storage: Shared::new(source),
        mutable,
    })
}

/// Lend native storage mutably for exactly one continuation.
pub fn lend<P: Policy>(
    value: &mut P::Value,
    witness: &Witness,
    rest: &mut crate::scope::Rest<'_>,
) -> RawrResult {
    borrow::<P, _>(value, witness, rest)?
}

/// Lend native storage around a caller whose result has an arbitrary type.
/// The result cannot contain a reference to the loan's native storage.
pub fn borrow<P: Policy, R>(
    value: &mut P::Value,
    witness: &Witness,
    rest: impl FnOnce(Dynamic) -> R,
) -> RawrResultOf<R> {
    crate::scope::lend::<Family<P>, _>(value, |nonce| {
        let place = checked(Source::<P>::Borrowed(nonce), witness, true)?;
        Ok(rest(Dynamic::from(place)))
    })
}

/// The place of a field's frame, `nonce`, of the type `P` lends, which
/// [`crate::scope::field`] made: each operation claims the field alone for
/// its length (D1161), so the value's other fields stay free meanwhile. A
/// frame [`crate::scope::deref`] made for a reference or `Box` field's
/// referent is such a place too: each operation reborrows through the
/// pointer for its length, as a method on `self.bus` does (D1193.4).
pub fn field<P: Policy>(nonce: crate::scope::Nonce, witness: &Witness) -> RawrResult {
    checked(Source::<P>::Borrowed(nonce), witness, true).map(Dynamic::from)
}

/// Lend native storage shared for exactly one continuation.
pub fn lend_ref<P: Policy>(
    value: &P::Value,
    witness: &Witness,
    rest: &mut crate::scope::Rest<'_>,
) -> RawrResult {
    borrow_ref::<P, _>(value, witness, rest)?
}

/// Shared counterpart of [`borrow`].
pub fn borrow_ref<P: Policy, R>(
    value: &P::Value,
    witness: &Witness,
    rest: impl FnOnce(Dynamic) -> R,
) -> RawrResultOf<R> {
    crate::scope::lend_ref::<Family<P>, _>(value, |nonce| {
        let place = checked(Source::<P>::Borrowed(nonce), witness, false)?;
        Ok(rest(Dynamic::from(place)))
    })
}

/// The `static` `value` gives, which lives as long as the program: a place
/// marked code reads where it is, and that a `&'static T` result gives
/// itself (#1442).
pub fn lasting<P: Policy>(witness: &Witness, value: fn() -> &'static P::Value) -> RawrResult {
    checked(Source::<P>::Static(value), witness, false).map(Dynamic::from)
}

/// A static native code holds, at the address `dlsym` gave at floor
/// admission for the symbol rustc exported it at (D1198.3): the crate's
/// one instance, which a body run from source reads where it is. It is
/// never written and never moved out, and its initializer never runs
/// again. Only a reader of the recorded type reaches it ([`Exported::get`]).
#[derive(Clone)]
pub struct Exported {
    address: std::ptr::NonNull<u8>,
    size: usize,
    align: usize,
    type_name: Box<str>,
}

// SAFETY: an `Exported` is the address of a static, which lives as long as
// the program and is only ever read through `&'static T`; a static's type
// is `Sync` (E0277), so sharing that reference between threads is sound.
unsafe impl Send for Exported {}
// SAFETY: as for `Send`.
unsafe impl Sync for Exported {}

impl Exported {
    /// The static at `address`, of the type `type_name` spells, `size`
    /// bytes long and aligned to `align`.
    ///
    /// # Safety
    ///
    /// `address` is where a static of that type lives for the rest of the
    /// program, as the floor's build recorded it under the running floor's
    /// digest and the loader found it, and nothing writes it but through
    /// the type's own interior mutability.
    #[must_use]
    pub unsafe fn new(
        address: std::ptr::NonNull<u8>,
        size: usize,
        align: usize,
        type_name: &str,
    ) -> Self {
        Self {
            address,
            size,
            align,
            type_name: type_name.into(),
        }
    }

    /// The static as a `T`, when `T` is the recorded type: its name, size
    /// and alignment are the recorded ones, and the address is aligned for
    /// it. `None` for any other `T`.
    #[must_use]
    pub fn get<T: 'static>(&self) -> Option<&'static T> {
        let recorded = std::mem::size_of::<T>() == self.size
            && std::mem::align_of::<T>() == self.align
            && std::any::type_name::<T>() == &*self.type_name
            && self.address.as_ptr().addr().is_multiple_of(self.align);
        // SAFETY: the constructor's caller promised a static of the
        // recorded type at the address for the program's life, read only
        // as shared; `T` is that type by its name, size and alignment.
        recorded.then(|| unsafe { self.address.cast::<T>().as_ref() })
    }

    /// The recorded type's name.
    #[must_use]
    pub fn type_name(&self) -> &str {
        &self.type_name
    }
}

impl Storage for Exported {
    fn invoke(
        &self,
        _witness: &Witness,
        _path: &[usize],
        operation: Operation,
        _arguments: &mut [Dynamic],
        _rest: Option<&mut crate::scope::Rest<'_>>,
    ) -> RawrResult {
        Err(failure(format!(
            "{operation:?} of a static native code holds is not supported in Rawr yet"
        )))
    }

    fn reach(
        &self,
        _witness: &Witness,
        _path: &[usize],
        mutable: bool,
        _visit: &mut dyn FnMut(Access<'_, dyn Any>) -> RawrResult,
    ) -> RawrResult {
        if mutable {
            return Err(failure("cannot borrow a static item as mutable (E0596)"));
        }
        Err(failure(format!(
            "a static of `{}` that native code holds is reached only as its own type",
            self.type_name
        )))
    }

    fn copies(&self, _path: &[usize]) -> bool {
        false
    }

    fn lasting(&self) -> Option<Box<dyn Any>> {
        Some(Box::new(self.clone()))
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The place of the static `exported`, whose type `witness` attests: read
/// where it is, never written (D1198.3).
pub fn exported(witness: &Witness, exported: Exported) -> RawrResult {
    Ok(Dynamic::from(Place {
        witness: witness.clone(),
        storage: Shared::new(exported),
        mutable: false,
    }))
}

/// The static a place of an [`Exported`] static reaches, as a `T`; `None`
/// for any other place, or another `T`.
pub(super) fn exported_as<T: 'static>(place: &Place) -> Option<&'static T> {
    place
        .storage
        .as_any()
        .downcast_ref::<Exported>()
        .and_then(Exported::get)
}

/// Transfer a native value into owned storage without changing its allocation.
pub fn owned<P: Policy>(value: P::Value, witness: &Witness) -> RawrResult {
    checked(Source::<P>::Owned(P::Owner::store(value)?), witness, true).map(Dynamic::from)
}

/// Consume a native owned carrier of the exact concrete and logical type.
/// Borrowed places cannot be consumed by this operation.
pub fn take<P: Policy>(value: &Place, witness: &Witness) -> RawrResultOf<P::Value> {
    if !value.witness.same_native_type(witness) || !P::accepts(witness) {
        return Err(failure("a moved native value has the wrong logical type"));
    }
    // Rust moves no value out of a borrowed element, so an element's place
    // reaches an owned operand only where a script copies it, as `.clone()`
    // of a native value copies its handle: the element's own `Clone` makes
    // the owned value, as the arena's `take` of a copied handle does.
    if super::projection::is(value) {
        let cloning = P::cloning()
            .ok_or_else(|| failure("cannot move a native element out of its borrowed place"))?;
        return reach::<P, _>(value, witness, false, |element| {
            Ok((cloning.element)(element.read()))
        });
    }
    let source = value
        .storage
        .as_any()
        .downcast_ref::<Source<P>>()
        .ok_or_else(|| failure("a moved native value has the wrong concrete type"))?;
    match source {
        Source::Borrowed(_) => Err(failure(
            "cannot move a native value out of its borrowed place",
        )),
        Source::Static(_) => Err(failure("cannot move out of a static item (E0507)")),
        Source::Owned(value) => P::Owner::take(value),
    }
}

/// Give a native owned carrier its value again, after [`take`] moved it
/// out for a call that changed it: each handle of the place reaches the
/// value where it was. A borrowed place is never moved out.
pub fn restore<P: Policy>(value: &Place, witness: &Witness, owned: P::Value) -> RawrResultOf<()> {
    if !value.witness.same_native_type(witness) || !P::accepts(witness) {
        return Err(failure(
            "a restored native value has the wrong logical type",
        ));
    }
    let source = value
        .storage
        .as_any()
        .downcast_ref::<Source<P>>()
        .ok_or_else(|| failure("a restored native value has the wrong concrete type"))?;
    match source {
        Source::Owned(stored) => P::Owner::restore(stored, owned),
        Source::Borrowed(_) | Source::Static(_) => Err(failure(
            "cannot restore a native value into its borrowed place",
        )),
    }
}

pub(super) fn access<P: Policy, R>(
    place: &Place,
    witness: &Witness,
    visit: impl FnOnce(&mut P::Value) -> RawrResultOf<R>,
) -> RawrResultOf<R> {
    reach::<P, R>(place, witness, true, |mut value| visit(value.write()?))
}

/// Reach a checked native place for a generated call. The callback cannot
/// return a reference into the claim; its concrete policy and logical witness
/// must both match the authority that originally constructed the place.
pub fn reach<P: Policy, R>(
    place: &Place,
    witness: &Witness,
    mutable: bool,
    visit: impl FnOnce(Access<'_, P::Value>) -> RawrResultOf<R>,
) -> RawrResultOf<R> {
    if !place.witness.same_native_type(witness) || !P::accepts(witness) {
        return Err(failure("the native operand has the wrong logical type"));
    }
    if super::projection::is(place) {
        return super::projection::reach::<P, R>(place, mutable, visit);
    }
    let source = place
        .storage
        .as_any()
        .downcast_ref::<Source<P>>()
        .ok_or_else(|| failure("the native operand has the wrong concrete type"))?;
    source.access(mutable, visit)
}
