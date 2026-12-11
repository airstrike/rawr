//! Opaque evidence for one launch-local logical host instantiation.

use super::type_ref::Type;
use crate::Shared;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Unforgeable evidence that a value belongs to one exact logical host type.
///
/// A witness can only be issued while an authenticated runtime item or
/// projection is executing. Cloning a value may clone its witness, but public
/// host code cannot construct or retarget one. The proven type is shared, so
/// cloning a witness never copies the type proof.
#[derive(Clone, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Witness {
    authority: Authority,
    ty: Shared<Type>,
}

/// The authority of one runtime registry: the runner that built its bindings
/// and the script generation it serves.
///
/// Every generation of one runner shares the runner part. A witness matches
/// only its own generation, except through the native checks below, which
/// accept a value from an earlier generation of the same runner.
#[derive(Clone, Copy, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) struct Authority {
    runner: usize,
    generation: usize,
}

fn next() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(1);

    #[allow(deprecated)] // MSRV 1.91 predates `AtomicUsize::try_update`.
    NEXT.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |value| {
        value.checked_add(1)
    })
    .expect("Rawr runtime witness authorities cannot be exhausted")
}

impl Authority {
    pub(super) fn issue() -> Self {
        let issued = next();
        Self {
            runner: issued,
            generation: issued,
        }
    }

    /// The same runner's authority for its next script generation.
    pub(super) fn next_generation(self) -> Self {
        Self {
            runner: self.runner,
            generation: next(),
        }
    }

    pub(super) const fn same_runner(self, other: Self) -> bool {
        self.runner == other.runner
    }
}

impl Witness {
    /// The witness of `ty`, which it shares: a requirement's types are
    /// made shared once, so each call's witnesses copy no type (#1852).
    pub(super) const fn issue(authority: Authority, ty: Shared<Type>) -> Self {
        Self { authority, ty }
    }

    pub(super) fn matches(&self, authority: Authority, ty: &Type) -> bool {
        self.authority == authority && self.ty.same(ty)
    }

    /// Match a native Rust value's witness from any generation of this runner.
    ///
    /// A native value holds no script code, and its Rust code cannot change
    /// inside one runner, so only the runner and the exact type must agree.
    pub(super) fn matches_native(&self, authority: Authority, ty: &Type) -> bool {
        self.authority.same_runner(authority) && self.ty.same(ty)
    }

    pub(super) fn arguments_match(&self, authority: Authority, ty: &Type) -> bool {
        let (own, other) = (self.ty.arguments(), ty.arguments());
        self.authority == authority
            && own.len() == other.len()
            && own.iter().zip(other).all(|(own, other)| own.same(other))
    }

    /// The witness of this type's argument at `index`, under the same
    /// authority: a `Task<T>` witness gives the witness of each `T` its
    /// native task yields. An `Option<T>` has `T` at 0, a `Result<T, E>`
    /// has `T` at 0 and `E` at 1, and an array or slice has its element at 0.
    #[doc(hidden)]
    #[must_use]
    pub fn argument_witness(&self, index: usize) -> Option<Self> {
        let ty = match (&*self.ty, index) {
            (Type::Option(element), 0)
            | (Type::Result(element, _), 0)
            | (Type::Array { element, .. }, 0) => (**element).clone(),
            (Type::Result(_, error), 1) => (**error).clone(),
            (Type::Tuple(members), index) => members.get(index)?.clone(),
            // A closure's parameter, which native code fills.
            (Type::Callable { inputs, .. }, index) => inputs.get(index)?.clone(),
            _ => self.ty.arguments().get(index)?.clone(),
        };
        Some(Self::issue(self.authority, Shared::new(ty)))
    }

    /// Whether this witness names the exact builtin type. Generated native
    /// place descriptors use this before exposing concrete storage (D651).
    #[doc(hidden)]
    #[must_use]
    pub fn is_builtin(&self, expected: &str) -> bool {
        matches!(&*self.ty, Type::Builtin { name, .. } if name.as_str() == expected)
    }

    /// Whether this witness names a tuple of `arity` members, each of
    /// which [`Self::argument_witness`] gives. A generated native place
    /// descriptor of a tuple checks this before it checks the members
    /// (#2807).
    #[doc(hidden)]
    #[must_use]
    pub fn is_tuple(&self, arity: usize) -> bool {
        matches!(&*self.ty, Type::Tuple(members) if members.len() == arity)
    }

    /// Whether native storage has the same exact logical type in this runner,
    /// including when a later script generation reborrows a retained value.
    #[doc(hidden)]
    #[must_use]
    pub fn same_native_type(&self, other: &Self) -> bool {
        self.authority.same_runner(other.authority) && self.ty.same(&other.ty)
    }

    /// Whether this witness names a tuple or an array, whose members or
    /// elements [`Self::argument_witness`] gives: a value of another type
    /// that rawr holds as an array is no member list of it, as an adapter's
    /// output beside the copies it gives back is not.
    #[doc(hidden)]
    #[must_use]
    pub fn holds_members(&self) -> bool {
        matches!(&*self.ty, Type::Tuple(_) | Type::Array { .. })
    }

    /// The element witness of a variable-length sequence, when this is one.
    #[doc(hidden)]
    #[must_use]
    pub fn sequence_element(&self) -> Option<Self> {
        match &*self.ty {
            Type::Array {
                element,
                length: None,
            } => Some(Self::issue(
                self.authority,
                Shared::new((**element).clone()),
            )),
            _ => None,
        }
    }

    /// Whether this witness names the exact imported native definition.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    #[must_use]
    pub fn is_imported(&self, expected: &[u8; 32]) -> bool {
        matches!(&*self.ty, Type::Imported { identity, .. } if identity.as_bytes() == expected)
    }

    /// The exact logical type this witness proves.
    #[cfg(feature = "rust-import")]
    pub(crate) fn ty(&self) -> &Type {
        &self.ty
    }
}

impl fmt::Debug for Witness {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Witness(<private>)")
    }
}

#[cfg(test)]
mod tests {
    use super::{Authority, Shared, Type, Witness};

    #[test]
    fn option_and_result_witnesses_give_their_inner_types() {
        let authority = Authority::issue();
        let option = Witness::issue(authority, Shared::new(Type::option(Type::unit())));
        assert!(option
            .argument_witness(0)
            .unwrap()
            .matches(authority, &Type::unit()));
        assert!(option.argument_witness(1).is_none());

        let ok = Type::option(Type::unit());
        let result = Witness::issue(
            authority,
            Shared::new(Type::result(ok.clone(), Type::unit())),
        );
        assert!(result.argument_witness(0).unwrap().matches(authority, &ok));
        assert!(result
            .argument_witness(1)
            .unwrap()
            .matches(authority, &Type::unit()));

        // A slice's elements, as an imported `&[T]` or `Vec<T>` gives them.
        let slice = Type::Array {
            element: Box::new(ok.clone()),
            length: None,
        };
        let slice = Witness::issue(authority, Shared::new(slice));
        assert!(slice.argument_witness(0).unwrap().matches(authority, &ok));
    }

    #[test]
    fn a_tuple_witness_gives_its_arity_and_members() {
        let authority = Authority::issue();
        let pair = Type::tuple(Box::new([Type::unit(), Type::option(Type::unit())]));
        let pair = Witness::issue(authority, Shared::new(pair));
        assert!(pair.is_tuple(2));
        assert!(!pair.is_tuple(1));
        assert!(pair
            .argument_witness(1)
            .unwrap()
            .matches(authority, &Type::option(Type::unit())));
        let option = Witness::issue(authority, Shared::new(Type::option(Type::unit())));
        assert!(!option.is_tuple(1));
    }
}
