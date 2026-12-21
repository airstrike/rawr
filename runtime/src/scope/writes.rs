//! Whole-value writes through a loan: how script code assigns, replaces
//! and swaps the value native code lent it `&mut`, where native code
//! holds it (D1193.1), never in the variable that holds the loan.
//!
//! The site that lends a value knows its type, so it makes the value's
//! [`Writes`] beside the loan (D1193.3). Each operation reaches the value
//! through [`with`](super::with) under the value's one family, so its
//! claims are the ones every other access of the loan takes.

use super::{with, Error, Fixed, Lent, Nonce};
use crate::place::{self, Place};
use crate::{Dynamic, EvalAltResult, Position, RawrResult, RawrResultOf};

/// How a value of a lent type crosses between script code and the place
/// that holds it.
pub trait Owned: 'static {
    /// The lent type.
    type Value: 'static;
    /// What script code's value carried beside the Rust value, as the
    /// witness of its logical type. The value it replaces has the same
    /// type, so it leaves the place with the same proof.
    type Proof;

    /// The Rust value a script value moves into the place.
    fn take(value: Dynamic) -> RawrResultOf<(Self::Value, Self::Proof)>;

    /// The script value of a Rust value moved out of the place.
    fn give(value: Self::Value, proof: Self::Proof) -> RawrResult;
}

/// The whole-value writes of one lent type.
#[derive(Clone, Copy)]
pub struct Writes {
    store: fn(Nonce, Dynamic) -> RawrResultOf<Result<(), Error>>,
    replace: fn(Nonce, Dynamic) -> RawrResultOf<Result<Dynamic, Error>>,
    swap: fn(Nonce, Nonce) -> Result<(), Error>,
    exchange: fn(Nonce, &Place) -> RawrResultOf<Result<(), Error>>,
}

impl Writes {
    /// The writes of the type `O` crosses, lent under its [`Fixed`] family.
    #[must_use]
    pub const fn of<O: Owned>() -> Self {
        Self {
            store: store::<O>,
            replace: replace::<O>,
            swap: swap::<O>,
            exchange: exchange::<O>,
        }
    }
}

/// `*place = value`. The old value drops once the claim ended and the new
/// one is in the place, so a panic in its drop leaves the new value there,
/// as rustc's assignment does.
fn store<O: Owned>(place: Nonce, value: Dynamic) -> RawrResultOf<Result<(), Error>> {
    let (value, _) = O::take(value)?;
    let old = with::<Fixed<O::Value>, _>(place, |slot| std::mem::replace(slot, value));
    Ok(old.map(drop))
}

fn replace<O: Owned>(place: Nonce, value: Dynamic) -> RawrResultOf<Result<Dynamic, Error>> {
    let (value, proof) = O::take(value)?;
    match with::<Fixed<O::Value>, _>(place, |slot| std::mem::replace(slot, value)) {
        Ok(old) => O::give(old, proof).map(Ok),
        Err(error) => Ok(Err(error)),
    }
}

/// Both places are claimed at once, so two loans of one place, or of a
/// value and a part of it, are [`Error::Busy`], as rustc's E0499.
fn swap<O: Owned>(first: Nonce, second: Nonce) -> Result<(), Error> {
    with::<Fixed<O::Value>, _>(first, |first| {
        with::<Fixed<O::Value>, _>(second, |second| std::mem::swap(first, second))
    })?
}

fn exchange<O: Owned>(place: Nonce, other: &Place) -> RawrResultOf<Result<(), Error>> {
    place::reach_as::<O::Value, _>(other, true, |mut other| {
        let other = other.write()?;
        Ok(with::<Fixed<O::Value>, _>(place, |slot| {
            std::mem::swap(slot, other);
        }))
    })
}

impl Lent {
    /// The lent value, written whole by `writes`.
    #[must_use]
    pub const fn with_writes(self, writes: &'static Writes) -> Self {
        Self {
            writes: Some(writes),
            ..self
        }
    }

    /// `*self = value` where native code holds the value, its old value
    /// dropped. A store of the loan's own value stores nothing.
    pub fn store(&self, value: Dynamic) -> RawrResultOf<()> {
        if lent(&value).is_some_and(|other| other.nonce == self.nonce) {
            return Ok(());
        }
        (self.writes()?.store)(self.nonce, value)
            .map_err(|error| self.refused(error))?
            .map_err(|error| self.refused(error))
    }

    /// `std::mem::replace(self, value)`: the old value, moved out.
    pub fn replace(&self, value: Dynamic) -> RawrResult {
        (self.writes()?.replace)(self.nonce, value)
            .map_err(|error| self.refused(error))?
            .map_err(|error| self.refused(error))
    }

    /// `std::mem::swap(self, other)` of two loans.
    pub fn swap(&self, other: &Self) -> RawrResultOf<()> {
        let writes = self.writes()?;
        other.writes()?;
        (writes.swap)(self.nonce, other.nonce).map_err(|error| self.refused(error))
    }

    /// `std::mem::swap(self, other)` of the loan and the native place
    /// `other`, as an element of a crate's `Vec`.
    pub fn exchange(&self, other: &Place) -> RawrResultOf<()> {
        (self.writes()?.exchange)(self.nonce, other)?.map_err(|error| self.refused(error))
    }

    fn writes(&self) -> RawrResultOf<&'static Writes> {
        if !self.writable() {
            return Err(self.refused(Error::ReadOnly));
        }
        self.writes.ok_or_else(|| {
            failure(format!(
                "rawr can't write a whole `{}` through this borrow in native code yet",
                self.name
            ))
        })
    }

    fn refused(&self, error: impl std::fmt::Display) -> Box<EvalAltResult> {
        failure(format!("cannot write to the lent `{}`: {error}", self.name))
    }
}

/// The loan `value` holds, if it is one.
#[must_use]
pub fn lent(value: &Dynamic) -> Option<Lent> {
    value.read_lock::<Lent>().map(|lent| *lent)
}

fn failure(message: String) -> Box<EvalAltResult> {
    EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into()
}

#[cfg(test)]
mod tests;
