//! Rust's concrete integer kinds as the runtime keeps their values, and the
//! kind codes a lowered program passes the runtime to name a kind or the
//! target of an `as`.
//!
//! A kind code below 10 is an integer kind's index in `Kind::KINDS`; the
//! named codes past it are the floats, `char`, `bool`, `String` and the
//! 128-bit kinds.

use crate::INT;

/// The code of `f32`, and of an `as` into it, which rounds.
pub(crate) const F32: INT = 10;

/// The code of `f64`, and of an `as` into it.
pub(crate) const F64: INT = 11;

/// The code of `char`, and of an `as` from a `u8` into it.
pub(crate) const CHAR: INT = 12;

/// The code of an `as` from a `u64`'s or a `usize`'s bits into an `f32`.
pub(crate) const F32_OF_BITS: INT = 13;

/// The code of an `as` from a `u64`'s or a `usize`'s bits into an `f64`.
pub(crate) const F64_OF_BITS: INT = 14;

/// The code of `bool`. No `as` targets a `bool`, so as a cast's code it is
/// `CHAR_OF_CODE`.
pub(crate) const BOOL: INT = 15;

/// The code of a cast from a code point to its `char`, which a char
/// range's items are made by; one between the surrogates fails.
pub(crate) const CHAR_OF_CODE: INT = 15;

/// The code of `String` and `str`.
pub(crate) const STRING: INT = 16;

/// The codes of `i128` and `u128`, past the other kinds' and the floats'
/// and casts' codes.
pub(crate) const WIDE_I128: INT = 17;
pub(crate) const WIDE_U128: INT = 18;

/// Added to a cast's `i128` or `u128` code: the operand is a `u64`'s or a
/// `usize`'s bits.
pub(crate) const UNSIGNED_SOURCE: INT = 32;

/// Rust's concrete integer kinds. All but `i128` and `u128` are an `i64`
/// at runtime: the kind decides the range arithmetic is checked against
/// and what `as` truncates to, and a `u64` or a `usize` is its bits. An
/// `i128` or a `u128` is an `i64` while its value fits one and a boxed
/// Rust `i128` or `u128` past that (`wide::wide_value`), so each value has
/// one runtime form.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Kind {
    I8,
    I16,
    I32,
    I64,
    Isize,
    U8,
    U16,
    U32,
    U64,
    Usize,
    I128,
    U128,
}

impl Kind {
    /// Each kind by name. A kind's index is its code, but for `i128` and
    /// `u128` (`WIDE_I128`, `WIDE_U128`).
    pub(crate) const KINDS: [(&'static str, Self); 12] = [
        ("i8", Self::I8),
        ("i16", Self::I16),
        ("i32", Self::I32),
        ("i64", Self::I64),
        ("isize", Self::Isize),
        ("u8", Self::U8),
        ("u16", Self::U16),
        ("u32", Self::U32),
        ("u64", Self::U64),
        ("usize", Self::Usize),
        ("i128", Self::I128),
        ("u128", Self::U128),
    ];

    /// The kind a code names.
    pub(crate) fn from_code(code: INT) -> Option<Self> {
        match code {
            WIDE_I128 => Some(Self::I128),
            WIDE_U128 => Some(Self::U128),
            0..10 => Some(Self::KINDS[code as usize].1),
            _ => None,
        }
    }

    /// The kind's code, which `from_code` reads back.
    pub(crate) const fn code(self) -> INT {
        match self {
            Self::I8 => 0,
            Self::I16 => 1,
            Self::I32 => 2,
            Self::I64 => 3,
            Self::Isize => 4,
            Self::U8 => 5,
            Self::U16 => 6,
            Self::U32 => 7,
            Self::U64 => 8,
            Self::Usize => 9,
            Self::I128 => WIDE_I128,
            Self::U128 => WIDE_U128,
        }
    }

    /// The kind's name, as Rust writes it.
    pub(crate) const fn name(self) -> &'static str {
        Self::KINDS[self.index()].0
    }

    /// `i128` or `u128`, boxed at runtime past `i64` (`wide::wide_value`).
    pub(crate) const fn wide(self) -> bool {
        matches!(self, Self::I128 | Self::U128)
    }

    /// The values the kind holds at runtime.
    pub(crate) const fn range(self) -> (INT, INT) {
        match self {
            Self::I8 => (i8::MIN as INT, i8::MAX as INT),
            Self::I16 => (i16::MIN as INT, i16::MAX as INT),
            Self::I32 => (i32::MIN as INT, i32::MAX as INT),
            Self::U8 => (0, u8::MAX as INT),
            Self::U16 => (0, u16::MAX as INT),
            Self::U32 => (0, u32::MAX as INT),
            Self::U64 | Self::Usize | Self::U128 => (0, INT::MAX),
            Self::I64 | Self::Isize | Self::I128 => (INT::MIN, INT::MAX),
        }
    }

    pub(crate) const fn signed(self) -> bool {
        matches!(
            self,
            Self::I8 | Self::I16 | Self::I32 | Self::I64 | Self::Isize | Self::I128
        )
    }

    pub(crate) const fn bits(self) -> u32 {
        match self {
            Self::I8 | Self::U8 => 8,
            Self::I16 | Self::U16 => 16,
            Self::I32 | Self::U32 => 32,
            Self::I128 | Self::U128 => 128,
            _ => 64,
        }
    }

    /// A number in the kind's bounds as the runtime keeps it.
    pub(crate) const fn store(self, value: i128) -> INT {
        value as INT
    }

    /// A pattern of the kind's bits as its signed or unsigned number.
    pub(crate) const fn sign(self, pattern: i128) -> i128 {
        let bits = self.bits();
        if self.signed() && pattern >> (bits - 1) & 1 == 1 {
            pattern - (1 << bits)
        } else {
            pattern
        }
    }

    /// The kind's place in `KINDS`.
    const fn index(self) -> usize {
        match self {
            Self::I128 => 10,
            Self::U128 => 11,
            kind => kind.code() as usize,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_reads_back_from_its_code_and_names_its_place() {
        for (name, kind) in Kind::KINDS {
            assert_eq!(Kind::from_code(kind.code()), Some(kind));
            assert_eq!(kind.name(), name);
        }
    }
}
