//! What a runner lends a program's function that native code calls through
//! a slot: the borrows a slot or a script closure takes (D1120.2). The
//! lowering reads it to send a use whose function takes a borrow no slot
//! lends to run from source, before any runner is generated.
//!
//! It is the generator's policy for the types a program names. A
//! generation also knows the facade's own types (its values, the opaque
//! types its functions give and the types its scope names), which no
//! program names without a runner, so this policy reads each of those as a
//! crate type.

use crate::classify::representability::convert;
use crate::surface::identity;

/// Whether a slot lends its function a borrow of `ty`, `&mut` where
/// `mutable`, whatever its output: a use whose slot takes a borrow no slot
/// lends runs from source, as `&i64` of a bound's `Fn(&F::Unit)` at a
/// program `F` whose `Unit` is `i64` (D1120.2).
#[must_use]
pub fn slot_lends(mutable: bool, ty: &convert::Type) -> bool {
    let script = matches!(ty, convert::Type::Script { .. });
    let nominal = matches!(ty, convert::Type::Nominal { .. });
    if mutable && script || !mutable && mirrored(ty) || !mutable && script {
        return true;
    }
    if matches!(ty, convert::Type::Unit) {
        return true;
    }
    if !mutable && nominal && is_duration(ty) && !carries_lifetime(ty) {
        return true;
    }
    if nominal && !is_value(ty) && !carries_lifetime(ty) {
        return true;
    }
    is_copied(ty) && available(ty)
}

/// Whether a script closure that captures, in a slot of its own kind,
/// takes a borrow of `ty`: what a slot lends, and a number, `bool`, `char`
/// or `()`, whose value crosses and, `&mut`, comes back, as `iced::run(|_:
/// &mut (), _: ()| {}, view)` takes its state.
#[must_use]
pub fn closure_lends(mutable: bool, ty: &convert::Type) -> bool {
    slot_lends(mutable, ty) || borrowed_scalar(ty)
}

/// Whether a closure takes a borrow of `ty` by its value: a number,
/// `bool`, `char` or `()`.
fn borrowed_scalar(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Unit => true,
        convert::Type::Builtin(
            convert::Builtin::String | convert::Builtin::Text | convert::Builtin::Str,
        ) => false,
        convert::Type::Builtin(builtin) => builtin.rust_name().is_some(),
        _ => false,
    }
}

/// Whether `ty` is a marked type held as its mirror in rawr's copy of a
/// native root's crate (#1249), which native code may lend a marked
/// function whole (#1484).
fn mirrored(ty: &convert::Type) -> bool {
    matches!(
        ty,
        convert::Type::Script {
            holder: convert::Holder::Mirror,
            ..
        }
    )
}

/// Whether `ty` is std's `Duration`, `Instant`, `Waker` or `Infallible`, or
/// one of std's types Rawr's std holds as its Rust value, which cross by
/// value as Rawr's own.
fn is_duration(ty: &convert::Type) -> bool {
    is_std_time(ty) || is_std_value(ty)
}

/// Whether `ty` is std's `Duration`, `Instant` or `Waker`, or `Infallible`,
/// which no value crosses as.
fn is_std_time(ty: &convert::Type) -> bool {
    matches!(ty, convert::Type::Nominal { definition, .. }
        if *definition == identity::infallible()
            || *definition == identity::duration()
            || *definition == identity::instant()
            || *definition == identity::waker())
}

/// Whether `ty` is one of std's types Rawr's std holds as its Rust value
/// (`classify::std_binding`): native code takes, gives and borrows the
/// value itself (`crossing::Std`).
fn is_std_value(ty: &convert::Type) -> bool {
    matches!(ty, convert::Type::Nominal { definition, arguments }
        if arguments.is_empty() && identity::std_path(definition.as_bytes()).is_some())
}

/// Whether `ty` is Rawr's own value, which crosses as itself.
fn is_value(ty: &convert::Type) -> bool {
    matches!(ty, convert::Type::Nominal { definition, .. } if *definition == identity::value())
}

/// Whether a `&mut` input of `ty` is Rawr's value the call changes and
/// gives back: a copy of an array, as `&mut Vec<u8>`, or of a string, as
/// `&mut String`, or one of std's values Rawr's std holds as itself, as
/// `&mut PathBuf` (#680).
fn is_copied(ty: &convert::Type) -> bool {
    matches!(
        ty,
        convert::Type::Sequence { .. } | convert::Type::Builtin(convert::Builtin::String)
    ) || is_std_value(ty)
}

/// Whether a native place of `ty` holds a copied value: a string, a
/// number, an owned sequence of such values, or a crate type of them that
/// borrows nothing.
fn available(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Builtin(builtin) => {
            *builtin == convert::Builtin::String || builtin.rust_name().is_some()
        }
        convert::Type::Sequence {
            element,
            owned: true,
            length: None,
        } => available(element),
        convert::Type::Nominal { arguments, .. } => {
            !is_std_value(ty) && !carries_lifetime(ty) && arguments.iter().all(available)
        }
        _ => false,
    }
}

/// Whether `ty` borrows, or holds a type that does.
fn carries_lifetime(ty: &convert::Type) -> bool {
    match ty {
        convert::Type::Nominal { arguments, .. } => arguments.iter().any(carries_lifetime),
        convert::Type::Option(element)
        | convert::Type::Range(element)
        | convert::Type::Sequence { element, .. } => carries_lifetime(element),
        convert::Type::Result(ok, err) => carries_lifetime(ok) || carries_lifetime(err),
        convert::Type::Tuple(members) => members.iter().any(carries_lifetime),
        convert::Type::ProfileMessage { payload, .. } => carries_lifetime(payload),
        convert::Type::Borrowed { .. } => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use crate::classify::representability::convert::{Builtin, Type};

    /// A slot lends its function the unit and a place of a copied string,
    /// but no borrow of a number, as `&i64` of `Fn(&F::Unit)` at a `Unit`
    /// of `i64`: such a use runs from source (D1120.2).
    #[test]
    fn a_slot_lends_no_borrow_of_a_number() {
        assert!(super::slot_lends(false, &Type::Unit));
        assert!(super::slot_lends(true, &Type::Builtin(Builtin::String)));
        assert!(!super::slot_lends(false, &Type::Builtin(Builtin::I64)));
        assert!(!super::slot_lends(true, &Type::Builtin(Builtin::Bool)));
    }

    /// A closure that takes `&mut ()`, as `iced::run(|_: &mut (), _: ()|
    /// {}, view)` takes its state, borrows it by its value as it does a
    /// number's.
    #[test]
    fn a_closure_borrows_unit_by_its_value() {
        assert!(super::closure_lends(true, &Type::Unit));
        assert!(super::closure_lends(false, &Type::Builtin(Builtin::I64)));
        assert!(!super::closure_lends(false, &Type::Builtin(Builtin::Str)));
    }
}
