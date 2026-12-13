//! Numbers the crate hands out once each, from a private method's own
//! static, as iced_core's `image::Id::unique` counts with `NEXT_ID`. The
//! crate's concrete code counts with it, and so does generic code each
//! program instantiates at its own types.

use std::sync::atomic::{AtomicU64, Ordering};

use crate::tinted::Tint;

/// A number the crate hands out, as iced's `image::Id`, which programs
/// never name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Number(u64);

impl Number {
    /// The next number, from 1. `#[inline]` lets rustc walk its body from
    /// the generic code that calls it, so the static is exported, as rustc
    /// exports a small leaf's at opt-level 3 outside incremental builds.
    #[inline]
    fn unique() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// A tint stamped with a number, as iced's `image::Handle` holds one of
/// `Id::unique`'s.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    tint: Tint,
    number: Number,
}

impl Stamp {
    /// A white stamp, from the crate's own concrete code.
    #[must_use]
    pub fn plain() -> Self {
        Self {
            tint: Tint::from(255),
            number: Number::unique(),
        }
    }

    /// `tint` with the next number, from generic code: a program's own
    /// `Into<Tint>` runs it from source, as iced's `Handle::from_rgba`
    /// runs at the program's `impl Into<Bytes>`.
    pub fn new(tint: impl Into<Tint>) -> Self {
        Self {
            tint: tint.into(),
            number: Number::unique(),
        }
    }

    /// The stamp's tint.
    #[must_use]
    pub fn tint(&self) -> Tint {
        self.tint
    }

    /// The stamp's number.
    #[must_use]
    pub fn number(&self) -> u64 {
        self.number.0
    }
}
