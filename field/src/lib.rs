//! # rawr-field
//!
//! A native value's field as one place (D1193): the families a value is
//! lent under and the tokens that name a struct's direct fields. rawr's
//! runtime re-exports every item as `rawr_runtime::scope`'s. A field
//! rawr's own crates can name takes its token from [`field!`] or
//! [`member!`], from the compiler's `offset_of!` and the field's own place
//! bound outside any unsafe block (D1163.1). A field they can't name
//! takes a [`Keyed`] token the runtime mints from rustc's recorded layout
//! (D1197.4).

#![no_std]
#![warn(missing_docs)]
#![warn(clippy::undocumented_unsafe_blocks)]

extern crate alloc;

use alloc::boxed::Box;
use core::any::TypeId;
use core::marker::PhantomData;

/// A family of types indexed by one lifetime: `Parser<'x>` for every `'x`.
/// The family itself is `'static`, so its `TypeId` keys its lends.
pub trait Family: 'static {
    /// The family's type at the lifetime `'x`.
    type Of<'x>: 'x;
}

/// The family of a type that carries no lifetime: `T` at every `'x`. A
/// value of such a type is lent under it, and so is a field's frame of it:
/// it is the type's one family, so every adapter and piece finds the same
/// frame (D1163.2–3).
pub struct Fixed<T>(PhantomData<fn() -> T>);

impl<T: 'static> Family for Fixed<T> {
    type Of<'x> = T;
}

/// The family of a mutable reference at the lifetime it is indexed by:
/// `&'x mut T::Of<'x>`, as the `bus: &'a mut Bus<M>` of iced's `Shell<'a,
/// M>` is `Mut<Fixed<Bus<M>>>`. The reference is one place and its
/// referent another, which the runtime's `scope::deref` reaches (D1193.4).
pub struct Mut<T>(PhantomData<fn() -> T>);

impl<T: Family> Family for Mut<T> {
    type Of<'x> = &'x mut T::Of<'x>;
}

/// The family of a shared reference at the lifetime it is indexed by:
/// `&'x T::Of<'x>`. Its referent is read-only.
pub struct Ref<T>(PhantomData<fn() -> T>);

impl<T: Family> Family for Ref<T> {
    type Of<'x> = &'x T::Of<'x>;
}

/// The family of a `Box` of a type that carries the lifetime it is indexed
/// by: `Box<T::Of<'x>>`. A `Box` of a type that carries none is
/// `Fixed<Box<T>>`, its type's one family.
pub struct Boxed<T>(PhantomData<fn() -> T>);

impl<T: Family> Family for Boxed<T> {
    type Of<'x> = Box<T::Of<'x>>;
}

mod closed {
    /// Only this crate's families are pointers: a referent's frame relies
    /// on how [`Pointer::reborrow`](super::Pointer::reborrow) reaches it.
    pub trait Closed {}
}

/// A family of pointers to one `Sized` referent each, which has a frame of
/// its own in the runtime's `scope::deref`: [`Mut`], [`Ref`], [`Boxed`]
/// and `Fixed<Box<T>>`. Only this crate implements it.
pub trait Pointer: Family + closed::Closed {
    /// The family of what it points to.
    type Target: Family;
    /// Whether its referent may be written through it: not through `&`.
    const WRITES: bool;

    /// The referent of the pointer at `place`, reborrowed through it,
    /// mutably when `mutable`.
    ///
    /// # Safety
    ///
    /// `place` holds a valid pointer of the family's type at some
    /// lifetime. No reference to the pointer or to its referent is live
    /// that the reborrow would invalidate: none at all when `mutable`, else
    /// none that writes.
    #[doc(hidden)]
    unsafe fn reborrow(place: *mut (), mutable: bool) -> *mut ();
}

impl<T: Family> closed::Closed for Mut<T> {}

impl<T: Family> Pointer for Mut<T> {
    type Target = T;
    const WRITES: bool = true;

    unsafe fn reborrow(place: *mut (), mutable: bool) -> *mut () {
        if mutable {
            // SAFETY: the caller's: `place` holds an `&mut T::Of<'_>` that
            // nothing else reaches meanwhile.
            let pointer = unsafe { &mut *place.cast::<&mut T::Of<'_>>() };
            (&raw mut **pointer).cast()
        } else {
            // SAFETY: as above, and nothing writes to it meanwhile.
            let pointer = unsafe { &*place.cast::<&mut T::Of<'_>>() };
            (&raw const **pointer).cast_mut().cast()
        }
    }
}

impl<T: Family> closed::Closed for Ref<T> {}

impl<T: Family> Pointer for Ref<T> {
    type Target = T;
    const WRITES: bool = false;

    unsafe fn reborrow(place: *mut (), mutable: bool) -> *mut () {
        debug_assert!(!mutable, "a referent behind `&` is never written");
        // SAFETY: the caller's: `place` holds an `&T::Of<'_>` that nothing
        // writes to meanwhile.
        let pointer = unsafe { &*place.cast::<&T::Of<'_>>() };
        (&raw const **pointer).cast_mut().cast()
    }
}

impl<T: Family> closed::Closed for Boxed<T> {}

impl<T: Family> Pointer for Boxed<T> {
    type Target = T;
    const WRITES: bool = true;

    unsafe fn reborrow(place: *mut (), mutable: bool) -> *mut () {
        // SAFETY: the caller's.
        unsafe { reborrow_box::<T::Of<'_>>(place, mutable) }
    }
}

impl<T: 'static> closed::Closed for Fixed<Box<T>> {}

impl<T: 'static> Pointer for Fixed<Box<T>> {
    type Target = Fixed<T>;
    const WRITES: bool = true;

    unsafe fn reborrow(place: *mut (), mutable: bool) -> *mut () {
        // SAFETY: the caller's.
        unsafe { reborrow_box::<T>(place, mutable) }
    }
}

/// [`Pointer::reborrow`] of a `Box<T>`.
///
/// # Safety
///
/// As for [`Pointer::reborrow`], of a `Box<T>`.
unsafe fn reborrow_box<T>(place: *mut (), mutable: bool) -> *mut () {
    if mutable {
        // SAFETY: the caller's: `place` holds a `Box<T>` that nothing else
        // reaches meanwhile.
        let pointer = unsafe { &mut *place.cast::<Box<T>>() };
        (&raw mut **pointer).cast()
    } else {
        // SAFETY: as above, and nothing writes to it meanwhile.
        let pointer = unsafe { &*place.cast::<Box<T>>() };
        (&raw const **pointer).cast_mut().cast()
    }
}

/// A field of the struct of the family `P`, of the family `F` (D1161.2,
/// D1193.2): where it sits in a `P::Of<'x>`, which no lifetime changes,
/// and the place's name for messages, as `Tree.size`. Only [`member!`] and
/// [`field!`] make one, from the compiler's `offset_of!` and the field's
/// own place, so a token always names one direct field of `P` whose type
/// is `F`'s at every lifetime (D1163.1).
pub struct Member<P, F> {
    offset: usize,
    name: &'static str,
    families: PhantomData<fn() -> (P, F)>,
}

/// A field of the struct `P`, which carries no lifetime, of the type `F`:
/// a [`Member`] of their [`Fixed`] families.
pub type Field<P, F> = Member<Fixed<P>, Fixed<F>>;

impl<P, F> Clone for Member<P, F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<P, F> Copy for Member<P, F> {}

impl<P, F> Member<P, F> {
    /// The place's name, as `Tree.size`.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Where the field sits in its struct, in bytes.
    #[must_use]
    pub const fn offset(&self) -> usize {
        self.offset
    }
}

impl<P: Family, F: Family> Member<P, F> {
    /// The token without its families' types, which names them by their
    /// `TypeId`s alone: what code that can't name the field's type, as a
    /// private one outside its crate, holds a field's frame by (D1194.3,
    /// D1191.1). Its frame is the typed token's (D1163.3).
    #[must_use]
    pub fn keyed(self) -> Keyed {
        Keyed {
            offset: self.offset,
            name: self.name,
            parent: TypeId::of::<P>(),
            field: TypeId::of::<F>(),
            size: size_of::<F::Of<'static>>(),
            align: align_of::<F::Of<'static>>(),
            within: size_of::<P::Of<'static>>(),
        }
    }

    /// The typed token of `keyed`, when it keys its frames by `P` and `F`
    /// and its sizes are theirs: a token rawr's runtime minted from a
    /// record whose families it bound to `P` and `F` (D1197.4). Its field
    /// is the one `keyed` names, a direct field of every `P::Of<'x>` whose
    /// type is `F::Of<'x>`, since every value a frame keyed by `P` holds
    /// is a `P::Of<'_>` and every one a frame keyed by `F` holds is an
    /// `F::Of<'_>` ([`Keyed::recorded`]). `None` for any other token.
    #[must_use]
    pub fn typed(keyed: Keyed) -> Option<Self> {
        let typed = Self {
            offset: keyed.offset,
            name: keyed.name,
            families: PhantomData,
        };
        let expected = typed.keyed();
        (expected.parent == keyed.parent
            && expected.field == keyed.field
            && expected.size == keyed.size
            && expected.align == keyed.align
            && expected.within == keyed.within)
            .then_some(typed)
    }

    /// The token of the field `place` reaches in a `P::Of<'x>` at every
    /// `'x`, at `offset` in it, named `name`. Called by [`member!`] alone.
    ///
    /// # Safety
    ///
    /// `place` is `|value, _| &mut value.field` of one direct field of a
    /// struct, neither a union's field, an enum's payload, a nested path
    /// nor one reached through `Deref`, and `offset` is `offset_of!` of
    /// that field, so the `F::Of<'x>` at `offset` in a `P::Of<'x>` is that
    /// field at every `'x` and its place is aligned.
    #[doc(hidden)]
    #[must_use]
    pub const unsafe fn mint(
        offset: usize,
        name: &'static str,
        place: for<'s, 'x> fn(&'s mut P::Of<'x>, PhantomData<&'x ()>) -> &'s mut F::Of<'x>,
    ) -> Self {
        let _ = place;
        Self {
            offset,
            name,
            families: PhantomData,
        }
    }

    /// The field of `value`.
    pub fn of<'s, 'x>(&self, value: &'s P::Of<'x>) -> &'s F::Of<'x> {
        // SAFETY: the token names a direct field of `P::Of<'x>` at this
        // offset whose type is `F::Of<'x>` (`Member::mint`), so the place
        // is inside the value `value` borrows shared for `'s`, aligned, and
        // holds that field.
        unsafe {
            &*core::ptr::from_ref(value)
                .byte_add(self.offset)
                .cast::<F::Of<'x>>()
        }
    }
}

/// A field token keyed by its families' `TypeId`s, without their types:
/// a typed token makes one ([`Member::keyed`]), and so does rawr's
/// runtime from rustc's recorded layout of a field rawr's own crates
/// can't name ([`Keyed::recorded`], D1197.4). Either way it names one
/// direct field of the struct whose frames are keyed by
/// [`Keyed::parent`], whose own frames are keyed by [`Keyed::field`].
#[derive(Clone, Copy, Debug)]
pub struct Keyed {
    offset: usize,
    name: &'static str,
    parent: TypeId,
    field: TypeId,
    size: usize,
    align: usize,
    within: usize,
}

impl Keyed {
    /// Where the field sits in its struct, in bytes.
    #[must_use]
    pub const fn offset(&self) -> usize {
        self.offset
    }

    /// The place's name, as `Shell.secret`.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// The `TypeId` of the struct's family.
    #[must_use]
    pub const fn parent(&self) -> TypeId {
        self.parent
    }

    /// The `TypeId` of the field's family.
    #[must_use]
    pub const fn field(&self) -> TypeId {
        self.field
    }

    /// The field's size, in bytes.
    #[must_use]
    pub const fn size(&self) -> usize {
        self.size
    }

    /// The field's alignment, in bytes.
    #[must_use]
    pub const fn align(&self) -> usize {
        self.align
    }

    /// The struct's size, in bytes, which holds the field.
    #[must_use]
    pub const fn within(&self) -> usize {
        self.within
    }

    /// The token of a field rustc's layout of its struct records, which
    /// rawr's runtime alone mints, inside `rawr::scope`, from a record it
    /// admitted under the running floor's digest (D1197.4). No safe code
    /// reaches it, so no safe code passes an offset to a constructor:
    ///
    /// ```compile_fail,E0133
    /// use core::any::TypeId;
    /// let parts = rawr_field::Recorded {
    ///     offset: 0,
    ///     name: "Tag.0",
    ///     parent: TypeId::of::<u64>(),
    ///     field: TypeId::of::<u32>(),
    ///     size: 4,
    ///     align: 4,
    ///     within: 8,
    /// };
    /// let _ = rawr_field::Keyed::recorded(parts);
    /// ```
    ///
    /// Nor does a literal of the token:
    ///
    /// ```compile_fail,E0451
    /// use core::any::TypeId;
    /// let _ = rawr_field::Keyed {
    ///     offset: 0,
    ///     name: "Tag.0",
    ///     parent: TypeId::of::<u64>(),
    ///     field: TypeId::of::<u32>(),
    ///     size: 4,
    ///     align: 4,
    ///     within: 8,
    /// };
    /// ```
    ///
    /// # Safety
    ///
    /// Every value a frame keyed by `parts.parent` holds is a struct, of
    /// size `parts.within`, whose bytes at `parts.offset` hold one direct
    /// field of `parts.size` bytes, aligned to `parts.align`, and every
    /// frame keyed by `parts.field` holds a value of that field's type.
    #[doc(hidden)]
    #[must_use]
    pub const unsafe fn recorded(parts: Recorded) -> Self {
        let Recorded {
            offset,
            name,
            parent,
            field,
            size,
            align,
            within,
        } = parts;
        Self {
            offset,
            name,
            parent,
            field,
            size,
            align,
            within,
        }
    }
}

/// What [`Keyed::recorded`] mints a token from: a field as a layout record
/// gives it, with the ids of its struct's family and its own. Only the
/// runtime's admitted records fill one in.
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub struct Recorded {
    /// Where the field sits in its struct, in bytes.
    pub offset: usize,
    /// The place's name, as `Tag.0`.
    pub name: &'static str,
    /// The `TypeId` frames of the struct are keyed by.
    pub parent: TypeId,
    /// The `TypeId` frames of the field are keyed by.
    pub field: TypeId,
    /// The field's size, in bytes.
    pub size: usize,
    /// The field's alignment, in bytes.
    pub align: usize,
    /// The struct's size, in bytes.
    pub within: usize,
}

impl<P: 'static, F: 'static> Field<P, F> {
    /// The token of the field `place` reaches in a `P`, at `offset` in it,
    /// named `name`. Called by [`field!`] alone.
    ///
    /// # Safety
    ///
    /// `place` is `|value| &value.field` of one direct field of `P`, a
    /// struct, neither a union's field, an enum's payload, a nested path
    /// nor one reached through `Deref`, and `offset` is `offset_of!(P,
    /// field)`, so the `F` at `offset` in a `P` is that field and its place
    /// is aligned.
    #[doc(hidden)]
    #[must_use]
    pub const unsafe fn mint_fixed(offset: usize, name: &'static str, place: fn(&P) -> &F) -> Self {
        let _ = place;
        Self {
            offset,
            name,
            families: PhantomData,
        }
    }
}

/// The token of the field `$field` of the struct `$parent`, which carries
/// no lifetime, a [`Field`] (D1163.1). The compiler proves it one direct
/// field: the field's place, `|value| &value.$field`, is bound outside any
/// unsafe block, and `offset_of!` takes one field name. So a union's
/// field, an enum's payload, a misaligned packed field, a nested path and
/// a field behind `Deref` don't compile. A third argument names the place
/// in messages, `Tree.size` by default.
///
/// ```
/// struct Tree { children: Vec<Tree>, size: u32 }
/// let size: rawr_field::Field<Tree, u32> = rawr_field::field!(Tree, size);
/// assert_eq!(size.name(), "Tree.size");
/// ```
///
/// A union's field:
/// ```compile_fail,E0133
/// union Bits { whole: u32, half: u16 }
/// let _ = rawr_field::field!(Bits, whole);
/// ```
///
/// An enum's payload:
/// ```compile_fail,E0609
/// enum Shape { Square(u32) }
/// let _ = rawr_field::field!(Shape, 0);
/// ```
///
/// A misaligned field of a packed struct:
/// ```compile_fail,E0793
/// #[repr(C, packed)]
/// struct Packed { tag: u8, size: u32 }
/// let _ = rawr_field::field!(Packed, size);
/// ```
///
/// A nested path:
/// ```compile_fail
/// struct Inner { size: u32 }
/// struct Outer { inner: Inner }
/// let _ = rawr_field::field!(Outer, inner.size);
/// ```
///
/// A field behind `Deref`:
/// ```compile_fail,E0609
/// struct Inner { size: u32 }
/// let _ = rawr_field::field!(Box<Inner>, size);
/// ```
#[macro_export]
macro_rules! field {
    ($parent:ty, $field:tt) => {
        $crate::field!(
            $parent,
            $field,
            ::core::concat!(::core::stringify!($parent), ".", ::core::stringify!($field))
        )
    };
    ($parent:ty, $field:tt, $name:expr) => {{
        let place: fn(&$parent) -> &_ = |value| &value.$field;
        let offset = ::core::mem::offset_of!($parent, $field);
        let name: &'static str = $name;
        // SAFETY: `place` is the place of `$field` of `$parent`, which the
        // compiler accepted outside this block, so it is one direct field,
        // and `offset_of!` gives that field's offset.
        unsafe { $crate::Field::mint_fixed(offset, name, place) }
    }};
}

/// The token of the field `$field` of the struct of the family `$parent`,
/// whose type is the family `$family`'s at every lifetime, a [`Member`]
/// (D1193.2, D1163.1). The compiler proves it, as [`field!`] does, and
/// proves the field's type exactly `$family`'s, since the place it binds
/// is `&mut`, which no lifetime coerces. A struct that carries a lifetime,
/// as `Shell<'a, M>` does, has one family, declared once with the struct
/// and named by every token of its fields, so every adapter and piece
/// finds the same frames (D1163.3). A last argument names the place in
/// messages, the family's and the field's names by default.
///
/// ```
/// use rawr_field::{Family, Fixed, Member, Mut};
/// struct Bus(Vec<u32>);
/// struct Shell<'a> { bus: &'a mut Bus, status: u8 }
/// struct ShellF;
/// impl Family for ShellF { type Of<'x> = Shell<'x>; }
/// let bus: Member<ShellF, Mut<Fixed<Bus>>> = rawr_field::member!(ShellF, bus: Mut<Fixed<Bus>>);
/// assert_eq!(bus.name(), "ShellF.bus");
/// ```
///
/// A family that gives a field's type at another lifetime than its
/// struct's:
/// ```compile_fail
/// use rawr_field::Family;
/// struct Bus(Vec<u32>);
/// struct Shell<'a> { bus: &'a mut Bus }
/// struct ShellF;
/// impl Family for ShellF { type Of<'x> = Shell<'x>; }
/// struct Always;
/// impl Family for Always { type Of<'x> = &'static mut Bus; }
/// let _ = rawr_field::member!(ShellF, bus: Always);
/// ```
#[macro_export]
macro_rules! member {
    ($parent:ty, $field:tt: $family:ty) => {
        $crate::member!(
            $parent,
            $field: $family,
            ::core::concat!(::core::stringify!($parent), ".", ::core::stringify!($field))
        )
    };
    ($parent:ty, $field:tt: $family:ty, $name:expr) => {{
        let place: for<'s, 'x> fn(
            &'s mut <$parent as $crate::Family>::Of<'x>,
            ::core::marker::PhantomData<&'x ()>,
        ) -> &'s mut <$family as $crate::Family>::Of<'x> = |value, _| &mut value.$field;
        let offset = ::core::mem::offset_of!(<$parent as $crate::Family>::Of<'static>, $field);
        let name: &'static str = $name;
        // SAFETY: `place` is the place of `$field` in the struct of the
        // family `$parent`, of the type `$family` gives at the same
        // lifetime, which the compiler accepted outside this block, so it
        // is one direct field, and `offset_of!` gives that field's offset,
        // which no lifetime changes.
        unsafe { $crate::Member::<$parent, $family>::mint(offset, name, place) }
    }};
}
