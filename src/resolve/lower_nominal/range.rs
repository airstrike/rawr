//! std's range types as values: `Range`, `RangeInclusive`, `RangeFrom`,
//! `RangeTo`, `RangeToInclusive` and `RangeFull`. Which std struct a
//! lowered range type is, and the bounds of a range at runtime, which its
//! fields, `contains`, `is_empty`, `==` and the order a set keeps read.

use super::ty::{Float, Ty};
use super::Parser;
use rawr_runtime::std_value::range::{Kind, Open};
use rawr_runtime::{capability, Dynamic};
use std::ops::{RangeFrom, RangeFull, RangeTo, RangeToInclusive};

/// The runtime type of an `open` range's value.
pub(super) fn type_id(open: Open) -> std::any::TypeId {
    use std::any::TypeId;
    match open {
        Open::From => TypeId::of::<RangeFrom<Dynamic>>(),
        Open::To => TypeId::of::<RangeTo<Dynamic>>(),
        Open::ToInclusive => TypeId::of::<RangeToInclusive<Dynamic>>(),
        Open::Full => TypeId::of::<RangeFull>(),
    }
}

/// Which of std's range structs `ty` is, and its element (`()` for a
/// `RangeFull`): `None` for another type.
pub(super) fn parts(ty: &Ty) -> Option<(Kind, Ty)> {
    Some(match ty {
        Ty::Range(element) => (Kind::Range, (**element).clone()),
        Ty::InclusiveRange(kind) => (Kind::Inclusive, Ty::Int(*kind)),
        Ty::FloatRange => (Kind::Inclusive, Ty::Float(Float::F64)),
        Ty::InclusiveOf(element) => (Kind::Inclusive, (**element).clone()),
        Ty::OpenRange(open, element) => (
            match open {
                Open::From => Kind::From,
                Open::To => Kind::To,
                Open::ToInclusive => Kind::ToInclusive,
                Open::Full => Kind::Full,
            },
            (**element).clone(),
        ),
        _ => return None,
    })
}

impl Parser<'_> {
    /// The item of `ty` when it is a range std iterates: a `Range`, a
    /// `RangeInclusive` or a `RangeFrom` of a `Step` type, an integer or a
    /// `char`.
    pub(super) fn stepped_item(&self, ty: &Ty) -> Option<Ty> {
        let (kind, element) = parts(&self.inference.resolve(ty))?;
        let element = self.inference.resolve(&element);
        (matches!(kind, Kind::Range | Kind::Inclusive | Kind::From)
            && matches!(element, Ty::Int(_) | Ty::Char))
        .then_some(element)
    }

    /// What a range type provides beside std's impls of std's traits for
    /// it: an iterator where its element steps, no error, and rawr's facts
    /// as its element has them. `None` for another type.
    pub(super) fn range_provides(&self, ty: &Ty, capability: capability::Kind) -> Option<bool> {
        let (_, element) = parts(ty)?;
        Some(match capability {
            capability::Kind::Iterator => self.stepped_item(ty).is_some(),
            capability::Kind::Error => false,
            capability => self.type_provides(&element, capability),
        })
    }
}
