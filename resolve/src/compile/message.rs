use std::fmt;

/// A resolution error's message, as [`crate::compile::Kind`] prints it.
pub(super) fn resolution(error: &crate::Error, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    use std::fmt::Display;

    match error {
        crate::Error::DuplicateItem {
            name,
            previous_declaration,
            ..
        } => write!(
            f,
            "Duplicate item '{name}'; first declared at {previous_declaration}"
        ),
        crate::Error::DuplicateImport { name, .. } | crate::Error::Redefined { name, .. } => {
            write!(f, "the name `{name}` is defined multiple times")
        }
        crate::Error::UnknownType { name, path, .. } => {
            write!(f, "{}", crate::NotFound::type_named(name, *path))
        }
        error @ (crate::Error::UnknownImport { .. } | crate::Error::UnknownImports { .. }) => {
            f.write_str(&error.unresolved_import_message().unwrap_or_default())
        }
        crate::Error::InvalidImport { path, reason, .. } => {
            write!(f, "Invalid compile-time import '{path}': {reason}")
        }
        crate::Error::InvalidTypeArguments {
            ty,
            expected,
            actual,
            ..
        } => write!(
            f,
            "Invalid type arguments for '{ty}': expected {expected}, found {actual}"
        ),
        crate::Error::LoweringUnavailable { item, .. } => {
            write!(f, "Item body for '{item}' cannot be lowered yet")
        }
        crate::Error::ExpansionRequired { owner, .. } => {
            write!(f, "The derives on '{owner}' have not been expanded")
        }
        crate::Error::MacroExpansionRequired { path, .. } => {
            write!(f, "The call of '{path}!' has not been expanded")
        }
        crate::Error::InvalidDerive {
            owner,
            capability,
            reason,
            ..
        } => write!(f, "Cannot derive '{capability}' for '{owner}': {reason}"),
        crate::Error::DuplicateMember { owner, member, .. } if owner.is_empty() => {
            write!(
                f,
                "The name '{member}' is already used for a generic parameter"
            )
        }
        crate::Error::DuplicateMember { owner, member, .. } => {
            write!(f, "Duplicate member '{owner}::{member}'")
        }
        crate::Error::UnknownMember { owner, member, .. }
        | crate::Error::NoItem { owner, member, .. } => {
            write!(f, "Unknown member '{owner}::{member}'")
        }
        crate::Error::UnknownField {
            owner,
            field,
            pattern,
            ..
        } => f.write_str(&owner.missing(field, *pattern).1),
        crate::Error::NoField { owner, field, .. } => f.write_str(&crate::no_field(owner, field)),
        crate::Error::NotInModule { module, item, .. } => {
            write!(f, "Cannot find '{item}' in module '{module}'")
        }
        crate::Error::PrivateItem { item, name, .. } => {
            write!(f, "{} `{name}` is private", item.noun())
        }
        crate::Error::OverflowingLiteral { ty, .. } => {
            write!(f, "literal out of range for `{ty}`")
        }
        crate::Error::KnownPanic { lint, label, .. } => {
            write!(f, "{}: {label}", lint.message())
        }
        crate::Error::LocalTypeNeeded { ty, notes, .. } => {
            write!(f, "{}", crate::TypeNeeded(ty.as_deref()))?;
            match notes.first() {
                Some(note) => write!(f, ": {note}"),
                None => Ok(()),
            }
        }
        crate::Error::Uninitialized { name, possibly, .. } => write!(
            f,
            "{}",
            crate::Uninitialized {
                name,
                possibly: *possibly
            }
        ),
        crate::Error::MemberKind {
            owner,
            member,
            field: true,
            ..
        } => write!(f, "Field '{owner}::{member}' called like a method"),
        crate::Error::MemberKind {
            owner,
            member,
            field: false,
            ..
        } => write!(f, "Method '{owner}::{member}' read like a field"),
        crate::Error::UnknownFunction { name, .. } => {
            write!(f, "{}", crate::NotFound::Function(name))
        }
        crate::Error::UnknownVariable { name, .. } => {
            write!(f, "{}", crate::NotFound::Value(name))
        }
        crate::Error::UnknownMacro { name, .. } => {
            write!(f, "{}", crate::NotFound::Macro(name))
        }
        crate::Error::Unimplemented { message, .. } => f.write_str(message),
        crate::Error::UnsharedStatic { ty, .. } => {
            write!(f, "{}", crate::Unsatisfied(ty, "Sync"))
        }
        crate::Error::WrongKind {
            expected,
            found,
            name,
            ..
        } => write!(f, "expected {expected}, found {found} `{name}`"),
        crate::Error::BorrowConflict { message, code, .. } => {
            write!(f, "{message} ({code})")
        }
        crate::Error::Outlives(reports) => {
            write!(
                f,
                "{} ({})",
                reports.first().message(),
                reports.first().code()
            )
        }
        crate::Error::TailTemporary(explanation) => {
            write!(f, "{} (E0597)", explanation.message())
        }
        crate::Error::ImmutableBorrow { message, .. } => {
            write!(f, "{message} (E0596)")
        }
        crate::Error::MovedValue {
            name,
            moved,
            borrowed,
            partial,
            ..
        } => write!(
            f,
            "{} of {}moved value '{name}'; it was already moved at {moved}",
            if *borrowed { "Borrow" } else { "Use" },
            if *partial { "partially " } else { "" }
        ),
        crate::Error::InvalidConstruction { owner, reason, .. } => {
            write!(f, "Invalid construction of '{owner}': {reason}")
        }
        crate::Error::TypeMismatch {
            expected, actual, ..
        }
        | crate::Error::OpaqueMismatch {
            expected, actual, ..
        }
        | crate::Error::Unboxed {
            expected, actual, ..
        } => write!(
            f,
            "mismatched types: expected `{expected}`, found `{actual}`"
        ),
        crate::Error::ArgumentMismatch(mismatch) => write!(
            f,
            "mismatched types: expected `{}`, found `{}`",
            mismatch.expected, mismatch.actual
        ),
        crate::Error::LetMismatch(mismatch) => write!(
            f,
            "mismatched types: expected `{}`, found `{}`",
            mismatch.expected, mismatch.actual
        ),
        crate::Error::IfWithoutElse { .. } => f.write_str(crate::IF_WITHOUT_ELSE),
        crate::Error::ReturnWithoutValue { .. } => f.write_str(crate::RETURN_WITHOUT_VALUE),
        crate::Error::ImmutableBinding { binding, .. } => {
            write!(f, "{}", crate::AssignTwice(binding))
        }
        crate::Error::InvalidImplOwner { owner, .. } => {
            write!(f, "Cannot define inherent methods for '{owner}'")
        }
        crate::Error::DuplicateMethod { owner, method, .. } => {
            write!(f, "Duplicate method '{owner}::{method}'")
        }
        crate::Error::InvalidMethodCall {
            owner,
            method,
            reason,
            ..
        } => write!(
            f,
            "Invalid call to '{}': {reason}",
            crate::Qualified(owner, method)
        ),
        crate::Error::InvalidHostOperation { item, reason, .. } => {
            write!(f, "Invalid host operation '{item}': {reason}")
        }
        crate::Error::ImportedApplicationRequired { item, .. } => {
            write!(f, "'{item}' needs a proof of which imported method applies")
        }
        crate::Error::UnusedValue { value, .. } => {
            write!(f, "Unused required value '{value}'")
        }
        crate::Error::SelfOutsideImpl { parameter, .. } => {
            write!(f, "{}", crate::SelfOutside(*parameter))
        }
        crate::Error::ImmutableReceiver { owner, .. } => {
            write!(f, "Cannot mutate '{owner}' through shared receiver '&self'")
        }
        crate::Error::InvalidMethodSignature {
            owner,
            method,
            reason,
            ..
        } => write!(
            f,
            "Invalid signature for '{}': {reason}",
            crate::Qualified(owner, method)
        ),
        crate::Error::MissingCapability {
            owner, capability, ..
        } => write!(f, "{}", crate::Unsatisfied(owner, capability)),
        crate::Error::InvalidMatch { owner, reason, .. } => {
            write!(f, "Invalid match for '{owner}': {reason}")
        }
        crate::Error::UnsupportedNominalSyntax { construct, .. } => {
            write!(f, "{construct}")
        }
        crate::Error::Syntax { message, .. } | crate::Error::Macro { message, .. } => {
            f.write_str(message)
        }
        crate::Error::UnlabeledJumpInWhileCondition { .. } => {
            f.write_str("`break` or `continue` with no label in the condition of a `while` loop")
        }
        crate::Error::AsyncMain { .. } => f.write_str(crate::ASYNC_MAIN),
        crate::Error::InvalidAssignee { .. } => f.write_str(crate::INVALID_ASSIGNEE),
        crate::Error::UnscopedWrite { owner, .. } => {
            write!(f, "cannot write into `{owner}`")
        }
        crate::Error::UnscopedMethod {
            kind,
            owner,
            member,
            ..
        } => f.write_str(&crate::unscoped_method(kind, owner, member)),
        crate::Error::StdPath { message, .. } => f.write_str(message),
        crate::Error::UnknownTrait { name, .. } => {
            write!(f, "cannot find trait `{name}` in this scope")
        }
        crate::Error::NonExhaustive { witnesses, ty, .. } => {
            f.write_str(&crate::NonExhaustive(witnesses).message(ty))
        }
        crate::Error::Refutable {
            witnesses, site, ..
        } => write!(f, "{}", crate::Refutable { witnesses, site }),
        crate::Error::PatternFields {
            variant,
            expected,
            found,
            ..
        } => write!(
            f,
            "{}",
            crate::PatternFields {
                variant: *variant,
                expected: *expected,
                found: *found,
            }
        ),
        crate::Error::UnboundAlternative { name, .. } => {
            write!(f, "{}", crate::UnboundAlternative(name))
        }
        crate::Error::ArrayPatternLength {
            fixed,
            length,
            rest,
            ..
        } => write!(
            f,
            "{}",
            crate::ArrayLength {
                fixed: *fixed,
                length: *length,
                rest: *rest,
            }
        ),
        crate::Error::PatternMismatch { types, .. } => {
            write!(f, "mismatched types: {}", types.label())
        }
        crate::Error::SlicePattern { ty, .. } => {
            write!(f, "{}", crate::SlicePattern(ty))
        }
        crate::Error::RepeatedRest { slice, .. } => {
            write!(f, "{}", crate::RepeatedRest(*slice))
        }
        crate::Error::NotYet { path, .. } => {
            write!(f, "rawr doesn't run `{path}` yet")
        }
        crate::Error::NativePrivateField { owner, field, .. } => {
            write!(f, "{}", crate::error::NativePrivateField { owner, field })
        }
        crate::Error::TypeAnnotationsNeeded { parameter, .. } => write!(
            f,
            "Type annotations needed: cannot infer the type of the type parameter '{parameter}'"
        ),
        crate::Error::ArgumentCount {
            callee,
            expected,
            found,
            ..
        } => crate::ArgumentCount {
            callee: *callee,
            expected: *expected,
            found: *found,
        }
        .fmt(f),
        crate::Error::CannotCompare { lhs, rhs, .. } => crate::CannotCompare(lhs, rhs).fmt(f),
        crate::Error::BinaryOperation { operation, .. } => f.write_str(&operation.message),
        crate::Error::ArgumentSignature {
            closure,
            expected,
            found,
            ..
        } => {
            let message = crate::ArgumentSignature(*closure);
            let kind = message.kind();
            write!(
                f,
                "{message}: expected {kind} signature '{expected}', found {kind} \
                 signature '{found}'"
            )
        }
    }
}
