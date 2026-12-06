//! 128-bit integers, and numeric literals whose type is not known yet.

use super::op::PreludeOp;
use super::ty::{Float, Int, Ty};
use super::{kind_code, origin, span, ParsedExpr, Parser, INT_METHODS};
use crate::func::FnCallArgs;
use crate::resolve::Error;
use crate::std_value::int::Kind;
use crate::std_value::wide::{
    wide_i128, wide_i128_method, wide_u128, wide_u128_method, wide_value, Wide,
};
use crate::tokenizer::Token;
use crate::{Dynamic, ImmutableString, RawrResult, Span, INT};

/// `value` in `kind`'s bounds, as `TryFrom` asks: `Err(true)` when it is
/// below them, `Err(false)` above.
pub(super) fn fits(value: Wide, kind: Int) -> Result<(), bool> {
    let (negative, magnitude) = match value {
        Wide::Signed(value) => (value < 0, value.unsigned_abs()),
        Wide::Unsigned(value) => (false, value),
    };
    let (low, high): (u128, u128) = match kind {
        Int::U128 => (0, u128::MAX),
        Int::I128 => (1 << 127, i128::MAX as u128),
        kind => {
            let (low, high) = kind.full_range();
            (low.unsigned_abs(), high as u128)
        }
    };
    match (negative, magnitude) {
        (true, magnitude) if magnitude > low => Err(true),
        (false, magnitude) if magnitude > high => Err(false),
        _ => Ok(()),
    }
}

/// `value` as the runtime keeps a value of `kind`, wrapped to it: an
/// `i128` or a `u128` an `i64` when it fits one, else boxed.
pub(super) fn store(value: Wide, kind: Kind) -> Dynamic {
    match kind {
        Kind::I128 => wide_i128(value.signed()),
        Kind::U128 => wide_u128(value.unsigned()),
        kind => {
            let bits = kind.bits();
            let pattern = value.unsigned() & (u128::MAX >> (128 - bits));
            Dynamic::from_int(kind.store(kind.sign(pattern as i128)))
        }
    }
}

/// The number an integer literal's text is (decimal, or `0x`, `0o`, `0b`
/// digits, with an optional `-`); `None` for a float literal's or one past
/// the `i128` and `u128` bounds.
pub(super) fn integer_text(text: &str) -> Option<Wide> {
    let (negative, digits) = match text.strip_prefix('-') {
        Some(digits) => (true, digits),
        None => (false, text),
    };
    let magnitude = match digits.get(..2) {
        Some("0x") => u128::from_str_radix(&digits[2..], 16).ok()?,
        Some("0o") => u128::from_str_radix(&digits[2..], 8).ok()?,
        Some("0b") => u128::from_str_radix(&digits[2..], 2).ok()?,
        _ if digits.bytes().all(|byte| byte.is_ascii_digit()) => digits.parse().ok()?,
        _ => return None,
    };
    if !negative {
        return Some(i128::try_from(magnitude).map_or(Wide::Unsigned(magnitude), Wide::Signed));
    }
    (magnitude <= 1 << 127).then(|| Wide::Signed(0i128.wrapping_sub_unsigned(magnitude)))
}

/// A runtime value of `kind` as the number it is: a `u64`'s or a `usize`'s
/// bits read unsigned.
pub(super) fn kind_value(value: &Dynamic, kind: Kind) -> Wide {
    match (kind, value.as_int()) {
        (Kind::U64 | Kind::Usize, Ok(bits)) => Wide::Unsigned(u128::from(bits as u64)),
        _ => wide_value(value).unwrap_or(Wide::Signed(0)),
    }
}

/// `INT_METHODS`' entry of `args[1]` on an `i128` or a `u128` (`kind`), or
/// `try_from` between such a kind and another, as debug Rust computes it.
pub(super) fn wide_method(kind: Int, operand_kind: Int, args: &mut FnCallArgs) -> RawrResult {
    let code = usize::try_from(args[1].as_int().unwrap_or_default()).unwrap_or(0);
    let (name, operand_type, _) = INT_METHODS.get(code).copied().unwrap_or(("", 'n', 't'));
    if name == "try_from" {
        let source = kind_value(args[0], operand_kind.kind());
        // `TryFromIntError`'s `Debug`, its runtime value.
        return Ok(match fits(source, kind) {
            Ok(()) => crate::result::ok(store(source, kind.kind())),
            Err(below) => crate::result::err(
                ImmutableString::from(if below {
                    "TryFromIntError(NegOverflow)"
                } else {
                    "TryFromIntError(PosOverflow)"
                })
                .into(),
            ),
        });
    }
    let value = kind_value(args[0], kind.kind());
    let operand = match operand_type {
        's' => kind_value(args[2], kind.kind()),
        'u' => kind_value(args[2], Kind::U32),
        _ if matches!(name, "<<" | ">>" | "**") => kind_value(args[2], operand_kind.kind()),
        _ => kind_value(args[2], kind.kind()),
    };
    // A shift amount or an exponent; one past `i128::MAX` overflows anyway.
    let amount = match operand {
        Wide::Signed(amount) => amount,
        Wide::Unsigned(amount) => i128::try_from(amount).unwrap_or(i128::MAX),
    };
    if kind == Int::U128 {
        wide_u128_method(name, value.unsigned(), operand.unsigned(), amount)
    } else {
        wide_i128_method(name, value.signed(), operand.signed(), amount)
    }
}

/// An integer literal past `i64` whose kind inference settles later: its
/// placeholder, written over with its text as an `i128`, a `u128` or a
/// `u64`'s bits (`Parser::wide_constant`).
pub(super) struct PendingWide {
    pub(super) ty: Ty,
    pub(super) value: Wide,
    pub(super) at: Span,
    pub(super) placeholder: String,
    pub(super) texts: [String; 3],
}

/// A float literal or arithmetic result whose kind inference settles
/// later (`Lowering::pending_float_kinds`).
pub(super) struct PendingFloat {
    pub(super) placeholder: String,
    pub(super) ty: Ty,
    pub(super) kind: PendingFloatKind,
}

pub(super) enum PendingFloatKind {
    /// The literal's value.
    Literal(f64),
    /// The name of the `RoundF32` helper the placeholder calls.
    Round(String),
}

impl<'a> Parser<'a> {
    /// `lhs symbol rhs` of the `i128` or `u128` type `ty` through
    /// `INT_METHODS`, of the type `output`.
    pub(super) fn wide_binary(
        &mut self,
        symbol: &str,
        lhs: ParsedExpr,
        rhs: ParsedExpr,
        ty: Ty,
        output: Ty,
    ) -> ParsedExpr {
        let expression = span(lhs.span.start(), rhs.span.end());
        let source = self.int_op(
            symbol,
            lhs.rendered_source(),
            rhs.rendered_source(),
            &ty,
            &ty,
        );
        self.operator_expr(source, output, expression)
    }

    /// An integer literal past `i64` (the tokenizer's float of its text
    /// `text`): of its suffix's kind or the one inference settles on, which
    /// must hold it. `None` for a float literal.
    pub(super) fn wide_literal(
        &mut self,
        text: &str,
        at: Span,
    ) -> Result<Option<ParsedExpr>, Error> {
        let Some(value) = integer_text(text) else {
            return Ok(None);
        };
        let ty = match self.peek() {
            Token::Identifier(name) if Float::named(name.as_str()).is_some() => return Ok(None),
            Token::Identifier(name) if let Some(kind) = Int::named(name.as_str()) => {
                self.next();
                Ty::Int(kind)
            }
            _ => {
                let id = self.inference.fresh_id();
                self.literal_kinds.push((id, true));
                Ty::Int(Int::Var(id))
            }
        };
        self.wide_constant(value, ty, at).map(Some)
    }

    /// The integer `value` of the integer type `ty` as the runtime keeps
    /// it (`PreludeOp::WideLiteral`); a kind inference has not settled is
    /// checked once it has.
    pub(super) fn wide_constant(
        &mut self,
        value: Wide,
        ty: Ty,
        at: Span,
    ) -> Result<ParsedExpr, Error> {
        let digits = format!("{:?}", value.to_string());
        let mut boxed = |kind: Int| {
            let code = kind_code(Ty::Int(kind)).to_string();
            let call = self.prelude_op(
                PreludeOp::WideLiteral,
                [digits.as_str().into(), code.into()],
            );
            call.as_str().to_string()
        };
        // A `u64`'s or a `usize`'s bits are an `i64` literal.
        let bits = format!("({})", value.unsigned() as u64 as INT);
        let source = match ty {
            Ty::Int(Int::Var(_)) => {
                let texts = [boxed(Int::I128), boxed(Int::U128), bits];
                let width = texts.iter().map(String::len).max().unwrap_or_default();
                let placeholder = format!(
                    "{:<width$}",
                    format!(
                        "__rawr_wide_literal_{:08}",
                        self.pending_wide_literals.len()
                    )
                );
                self.pending_wide_literals.push(PendingWide {
                    ty: ty.clone(),
                    value,
                    at,
                    placeholder: placeholder.clone(),
                    texts,
                });
                placeholder
            }
            Ty::Int(kind) if fits(value, kind).is_err() => {
                return Err(self.overflowing(kind, value, at));
            }
            Ty::Int(Int::U64 | Int::Usize) => bits,
            Ty::Int(kind) => boxed(kind),
            _ => {
                return Err(self.unsupported("an integer literal of a type that is not an integer"))
            }
        };
        Ok(self.operator_expr(origin::Fragment::plain(source), ty, at))
    }
}
