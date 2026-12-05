use std::fmt;

/// A resolution error's message, as [`crate::resolve::compile::Kind`] prints it.
pub(super) fn resolution(error: &crate::resolve::Error, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    use std::fmt::Display;

    match error {
        crate::resolve::Error::DuplicateItem {
            name,
            previous_declaration,
            ..
        } => write!(
            f,
            "Duplicate item '{name}'; first declared at {previous_declaration}"
        ),
        crate::resolve::Error::DuplicateImport { name, .. }
        | crate::resolve::Error::Redefined { name, .. } => {
            write!(f, "the name `{name}` is defined multiple times")
        }
        crate::resolve::Error::UnknownType { name, path, .. } => {
            write!(f, "{}", crate::resolve::NotFound::type_named(name, *path))
        }
        error @ (crate::resolve::Error::UnknownImport { .. }
        | crate::resolve::Error::UnknownImports { .. }) => {
            f.write_str(&error.unresolved_import_message().unwrap_or_default())
        }
        crate::resolve::Error::InvalidImport { path, reason, .. } => {
            write!(f, "Invalid compile-time import '{path}': {reason}")
        }
        crate::resolve::Error::InvalidTypeArguments {
            ty,
            expected,
            actual,
            ..
        } => write!(
            f,
            "Invalid type arguments for '{ty}': expected {expected}, found {actual}"
        ),
        crate::resolve::Error::LoweringUnavailable { item, .. } => {
            write!(f, "Item body for '{item}' cannot be lowered yet")
        }
        crate::resolve::Error::ExpansionRequired { owner, .. } => {
            write!(f, "The derives on '{owner}' have not been expanded")
        }
        crate::resolve::Error::MacroExpansionRequired { path, .. } => {
            write!(f, "The call of '{path}!' has not been expanded")
        }
        crate::resolve::Error::InvalidDerive {
            owner,
            capability,
            reason,
            ..
        } => write!(f, "Cannot derive '{capability}' for '{owner}': {reason}"),
        crate::resolve::Error::DuplicateMember { owner, member, .. } if owner.is_empty() => {
            write!(
                f,
                "The name '{member}' is already used for a generic parameter"
            )
        }
        crate::resolve::Error::DuplicateMember { owner, member, .. } => {
            write!(f, "Duplicate member '{owner}::{member}'")
        }
        crate::resolve::Error::UnknownMember { owner, member, .. }
        | crate::resolve::Error::NoItem { owner, member, .. } => {
            write!(f, "Unknown member '{owner}::{member}'")
        }
        crate::resolve::Error::UnknownField {
            owner,
            field,
            pattern,
            ..
        } => f.write_str(&owner.missing(field, *pattern).1),
        crate::resolve::Error::NoField { owner, field, .. } => {
            f.write_str(&crate::resolve::no_field(owner, field))
        }
        crate::resolve::Error::NotInModule { module, item, .. } => {
            write!(f, "Cannot find '{item}' in module '{module}'")
        }
        crate::resolve::Error::PrivateItem { item, name, .. } => {
            write!(f, "{} `{name}` is private", item.noun())
        }
        crate::resolve::Error::OverflowingLiteral { ty, .. } => {
            write!(f, "literal out of range for `{ty}`")
        }
        crate::resolve::Error::KnownPanic { lint, label, .. } => {
            write!(f, "{}: {label}", lint.message())
        }
        crate::resolve::Error::LocalTypeNeeded { ty, note, .. } => {
            write!(f, "{}", crate::resolve::TypeNeeded(ty.as_deref()))?;
            match note {
                Some(note) => write!(f, ": {note}"),
                None => Ok(()),
            }
        }
        crate::resolve::Error::Uninitialized { name, possibly, .. } => write!(
            f,
            "{}",
            crate::resolve::Uninitialized {
                name,
                possibly: *possibly
            }
        ),
        crate::resolve::Error::MemberKind {
            owner,
            member,
            field: true,
            ..
        } => write!(f, "Field '{owner}::{member}' called like a method"),
        crate::resolve::Error::MemberKind {
            owner,
            member,
            field: false,
            ..
        } => write!(f, "Method '{owner}::{member}' read like a field"),
        crate::resolve::Error::UnknownFunction { name, .. } => {
            write!(f, "{}", crate::resolve::NotFound::Function(name))
        }
        crate::resolve::Error::UnknownVariable { name, .. } => {
            write!(f, "{}", crate::resolve::NotFound::Value(name))
        }
        crate::resolve::Error::UnknownMacro { name, .. } => {
            write!(f, "{}", crate::resolve::NotFound::Macro(name))
        }
        crate::resolve::Error::Unimplemented { message, .. } => f.write_str(message),
        crate::resolve::Error::UnsharedStatic { ty, .. } => {
            write!(f, "{}", crate::resolve::Unsatisfied(ty, "Sync"))
        }
        crate::resolve::Error::WrongKind {
            expected,
            found,
            name,
            ..
        } => write!(f, "expected {expected}, found {found} `{name}`"),
        crate::resolve::Error::BorrowConflict { message, code, .. } => {
            write!(f, "{message} ({code})")
        }
        crate::resolve::Error::Outlives(reports) => {
            write!(
                f,
                "{} ({})",
                reports.first().message(),
                reports.first().code()
            )
        }
        crate::resolve::Error::TailTemporary(explanation) => {
            write!(f, "{} (E0597)", explanation.message())
        }
        crate::resolve::Error::ImmutableBorrow { message, .. } => {
            write!(f, "{message} (E0596)")
        }
        crate::resolve::Error::MovedValue {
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
        crate::resolve::Error::InvalidConstruction { owner, reason, .. } => {
            write!(f, "Invalid construction of '{owner}': {reason}")
        }
        crate::resolve::Error::TypeMismatch {
            expected, actual, ..
        }
        | crate::resolve::Error::OpaqueMismatch {
            expected, actual, ..
        }
        | crate::resolve::Error::Unboxed {
            expected, actual, ..
        } => write!(
            f,
            "mismatched types: expected `{expected}`, found `{actual}`"
        ),
        crate::resolve::Error::ArgumentMismatch(mismatch) => write!(
            f,
            "mismatched types: expected `{}`, found `{}`",
            mismatch.expected, mismatch.actual
        ),
        crate::resolve::Error::LetMismatch(mismatch) => write!(
            f,
            "mismatched types: expected `{}`, found `{}`",
            mismatch.expected, mismatch.actual
        ),
        crate::resolve::Error::IfWithoutElse { .. } => f.write_str(crate::resolve::IF_WITHOUT_ELSE),
        crate::resolve::Error::ReturnWithoutValue { .. } => {
            f.write_str(crate::resolve::RETURN_WITHOUT_VALUE)
        }
        crate::resolve::Error::ImmutableBinding { binding, .. } => {
            write!(f, "{}", crate::resolve::AssignTwice(binding))
        }
        crate::resolve::Error::InvalidImplOwner { owner, .. } => {
            write!(f, "Cannot define inherent methods for '{owner}'")
        }
        crate::resolve::Error::DuplicateMethod { owner, method, .. } => {
            write!(f, "Duplicate method '{owner}::{method}'")
        }
        crate::resolve::Error::InvalidMethodCall {
            owner,
            method,
            reason,
            ..
        } => write!(
            f,
            "Invalid call to '{}': {reason}",
            crate::resolve::Qualified(owner, method)
        ),
        crate::resolve::Error::InvalidHostOperation { item, reason, .. } => {
            write!(f, "Invalid host operation '{item}': {reason}")
        }
        crate::resolve::Error::ImportedApplicationRequired { item, .. } => {
            write!(f, "'{item}' needs a proof of which imported method applies")
        }
        crate::resolve::Error::UnusedValue { value, .. } => {
            write!(f, "Unused required value '{value}'")
        }
        crate::resolve::Error::SelfOutsideImpl { parameter, .. } => {
            write!(f, "{}", crate::resolve::SelfOutside(*parameter))
        }
        crate::resolve::Error::ImmutableReceiver { owner, .. } => {
            write!(f, "Cannot mutate '{owner}' through shared receiver '&self'")
        }
        crate::resolve::Error::InvalidMethodSignature {
            owner,
            method,
            reason,
            ..
        } => write!(
            f,
            "Invalid signature for '{}': {reason}",
            crate::resolve::Qualified(owner, method)
        ),
        crate::resolve::Error::MissingCapability {
            owner, capability, ..
        } => write!(f, "{}", crate::resolve::Unsatisfied(owner, capability)),
        crate::resolve::Error::InvalidMatch { owner, reason, .. } => {
            write!(f, "Invalid match for '{owner}': {reason}")
        }
        crate::resolve::Error::UnsupportedNominalSyntax { construct, .. } => {
            write!(f, "{construct}")
        }
        crate::resolve::Error::Syntax { message, .. }
        | crate::resolve::Error::Macro { message, .. } => f.write_str(message),
        crate::resolve::Error::UnlabeledJumpInWhileCondition { .. } => {
            f.write_str("`break` or `continue` with no label in the condition of a `while` loop")
        }
        crate::resolve::Error::AsyncMain { .. } => f.write_str(crate::resolve::ASYNC_MAIN),
        crate::resolve::Error::InvalidAssignee { .. } => {
            f.write_str(crate::resolve::INVALID_ASSIGNEE)
        }
        crate::resolve::Error::UnscopedWrite { owner, .. } => {
            write!(f, "cannot write into `{owner}`")
        }
        crate::resolve::Error::UnscopedMethod {
            kind,
            owner,
            member,
            ..
        } => f.write_str(&crate::resolve::unscoped_method(kind, owner, member)),
        crate::resolve::Error::StdPath { message, .. } => f.write_str(message),
        crate::resolve::Error::UnknownTrait { name, .. } => {
            write!(f, "cannot find trait `{name}` in this scope")
        }
        crate::resolve::Error::NonExhaustive { witnesses, ty, .. } => {
            f.write_str(&crate::resolve::NonExhaustive(witnesses).message(ty))
        }
        crate::resolve::Error::Refutable {
            witnesses, site, ..
        } => write!(f, "{}", crate::resolve::Refutable { witnesses, site }),
        crate::resolve::Error::PatternFields {
            variant,
            expected,
            found,
            ..
        } => write!(
            f,
            "{}",
            crate::resolve::PatternFields {
                variant: *variant,
                expected: *expected,
                found: *found,
            }
        ),
        crate::resolve::Error::UnboundAlternative { name, .. } => {
            write!(f, "{}", crate::resolve::UnboundAlternative(name))
        }
        crate::resolve::Error::ArrayPatternLength {
            fixed,
            length,
            rest,
            ..
        } => write!(
            f,
            "{}",
            crate::resolve::ArrayLength {
                fixed: *fixed,
                length: *length,
                rest: *rest,
            }
        ),
        crate::resolve::Error::PatternMismatch { types, .. } => {
            write!(f, "mismatched types: {}", types.label())
        }
        crate::resolve::Error::SlicePattern { ty, .. } => {
            write!(f, "{}", crate::resolve::SlicePattern(ty))
        }
        crate::resolve::Error::RepeatedRest { slice, .. } => {
            write!(f, "{}", crate::resolve::RepeatedRest(*slice))
        }
        crate::resolve::Error::NotYet { path, .. } => {
            write!(f, "rawr doesn't run `{path}` yet")
        }
        crate::resolve::Error::TypeAnnotationsNeeded { parameter, .. } => write!(
            f,
            "Type annotations needed: cannot infer the type of the type parameter '{parameter}'"
        ),
        crate::resolve::Error::ArgumentCount {
            callee,
            expected,
            found,
            ..
        } => crate::resolve::ArgumentCount {
            callee: *callee,
            expected: *expected,
            found: *found,
        }
        .fmt(f),
        crate::resolve::Error::CannotCompare { lhs, rhs, .. } => {
            crate::resolve::CannotCompare(lhs, rhs).fmt(f)
        }
        crate::resolve::Error::BinaryOperation { operation, .. } => f.write_str(&operation.message),
        crate::resolve::Error::ArgumentSignature {
            closure,
            expected,
            found,
            ..
        } => {
            let message = crate::resolve::ArgumentSignature(*closure);
            let kind = message.kind();
            write!(
                f,
                "{message}: expected {kind} signature '{expected}', found {kind} \
                 signature '{found}'"
            )
        }
    }
}
