//! Rust's `as` and the overflow check of integer arithmetic: a value
//! narrowed or cast to the kind a kind code (`int`) names.

use super::int;
use super::int::Kind;
use super::wide;
use super::wide::{kind_value, wide_i128, wide_u128, wide_value, Wide};
use crate::types::dynamic::Union;
use crate::{Dynamic, EvalAltResult, Position, RawrResult, INT};

/// `\0rawr.number.narrow(value, code, message)`: an integer `value` of
/// the kind `code` names, checked against its range with the overflow
/// `message`, or `value` cast to the kind (an `f32`'s rounding).
pub(crate) fn narrow(value: &mut Dynamic, code: INT, message: &str) -> RawrResult {
    if let Ok(number) = value.as_int()
        && let Some(kind) = Kind::from_code(code)
    {
        let (low, high) = kind.range();
        if !(low..=high).contains(&number) {
            return Err(EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into());
        }
        return Ok(value.take());
    }
    cast(value, code)
}

/// `value as` the kind of `code` (`int`'s codes), Rust's `as`: integers wrap
/// to the width, floats saturate (`NaN` is `0`), `char` and `bool` are their
/// numbers, a `u8` is a `char`, an `f32` is rounded.
pub(crate) fn cast(value: &Dynamic, code: INT) -> RawrResult {
    let fail = |message: &str| -> RawrResult {
        Err(EvalAltResult::ErrorRuntime(message.into(), Position::NONE).into())
    };
    // Into an `i128` or a `u128` (from a `u64`'s or a `usize`'s bits when
    // `UNSIGNED_SOURCE` is added), or out of a boxed one.
    let (code, source) = match code {
        code if code >= int::UNSIGNED_SOURCE => (code - int::UNSIGNED_SOURCE, Kind::U64),
        code => (code, Kind::I64),
    };
    let target = Kind::from_code(code).filter(|kind| kind.wide());
    if let (Some(target), Ok(float)) = (target, value.as_float()) {
        // Rust's `as` saturates, and `NaN` is `0`.
        return Ok(if target == Kind::I128 {
            wide_i128(float as i128)
        } else {
            wide_u128(float as u128)
        });
    }
    if (target.is_some() || matches!(value.0, Union::Variant(..)))
        && let Some(number) = wide_value(value).map(|_| kind_value(value, source))
    {
        return Ok(match (code, Kind::from_code(code)) {
            (_, Some(kind)) => wide::store(number, kind),
            (int::F32, _) => Dynamic::from_float(match number {
                Wide::Signed(value) => value as f32 as crate::FLOAT,
                Wide::Unsigned(value) => value as f32 as crate::FLOAT,
            }),
            (int::CHAR, _) => Dynamic::from(char::from(number.unsigned() as u8)),
            _ => Dynamic::from_float(match number {
                Wide::Signed(value) => value as crate::FLOAT,
                Wide::Unsigned(value) => value as crate::FLOAT,
            }),
        });
    }
    if let Ok(float) = value.as_float() {
        return Ok(match code {
            int::F32 => Dynamic::from_float(float as f32 as crate::FLOAT),
            int::F64 => Dynamic::from_float(float),
            _ if matches!(Kind::KINDS[code as usize].1, Kind::U64 | Kind::Usize) => {
                (float as u64 as INT).into()
            }
            _ => {
                let (low, high) = Kind::KINDS[code as usize].1.range();
                let saturated = if float.is_nan() {
                    0
                } else if float <= low as crate::FLOAT {
                    low
                } else if float >= high as crate::FLOAT {
                    high
                } else {
                    float as INT
                };
                saturated.into()
            }
        });
    }
    let integer = match (value.as_int(), value.as_char(), value.as_bool()) {
        (Ok(integer), ..) => integer,
        (_, Ok(c), _) => INT::from(u32::from(c)),
        (.., Ok(b)) => INT::from(b),
        _ => return fail("an `as` operand is not a number at runtime"),
    };
    Ok(match code {
        int::F32 => Dynamic::from_float(integer as f32 as crate::FLOAT),
        int::F64 => Dynamic::from_float(integer as crate::FLOAT),
        int::CHAR => Dynamic::from(char::from(integer as u8)),
        // A char range's item by its code point.
        int::CHAR_OF_CODE => {
            match u32::try_from(integer).ok().and_then(char::from_u32) {
                Some(c) => Dynamic::from(c),
                None => return fail(
                    "a `char` range across the surrogates U+D800 to U+DFFF is not supported in \
                     Rawr yet",
                ),
            }
        }
        // A `u64`'s or a `usize`'s bits as an `f32` or an `f64`.
        int::F32_OF_BITS => Dynamic::from_float(integer as u64 as f32 as crate::FLOAT),
        int::F64_OF_BITS => Dynamic::from_float(integer as u64 as crate::FLOAT),
        // A `char` or a `bool` into an `i128` or a `u128`.
        _ if target.is_some() => integer.into(),
        _ => {
            let kind = Kind::KINDS[code as usize].1;
            let wrapped = match kind {
                Kind::I8 => integer as i8 as INT,
                Kind::I16 => integer as i16 as INT,
                Kind::I32 => integer as i32 as INT,
                Kind::U8 => integer as u8 as INT,
                Kind::U16 => integer as u16 as INT,
                Kind::U32 => integer as u32 as INT,
                _ => integer,
            };
            wrapped.into()
        }
    })
}
