//! Lossless transformations from existing error families.

use crate::{program, resolve, EvalAltResult, ParseError, ParseErrorType, Span};

use super::suggestion::{Edit, Style};
use super::{code, Builder, Error, Report, Section, Source, Suggestion};

impl Report {
    /// Transform one positioned compiler error into the canonical report model.
    ///
    /// # Errors
    ///
    /// Returns an error only when compiler evidence falls outside the supplied
    /// exact source snapshot.
    pub fn from_parse(source: Source, error: &ParseError) -> Result<Self, Error> {
        match error.err_type() {
            ParseErrorType::Resolution(error) => resolution_report(source, error),
            ParseErrorType::Unexpected { .. } => unexpected_report(source, error.err_type(), None),
            ParseErrorType::ExperimentalNever(span) => Ok(experimental_never()
                .source(source.clone())
                .primary(source, *span, None)?
                .finish()),
            error_type => {
                let (stable_code, help) = parse_code(error_type);
                let mut builder = Report::error(stable_code, error_type.to_string());
                if let Some(help) = help {
                    builder = builder.help(help);
                }
                attach(builder, source, error.primary_span(), None, None)
            }
        }
    }

    /// Transform a parser error whose compiler-generated position has already
    /// been proven to originate at one exact user-source span.
    pub(crate) fn from_parse_at(
        source: Source,
        error: &ParseError,
        span: Span,
    ) -> Result<Self, Error> {
        match error.err_type() {
            ParseErrorType::Resolution(error) => resolution_report_at(source, error, span),
            ParseErrorType::Unexpected { .. } => {
                unexpected_report(source, error.err_type(), Some(span))
            }
            ParseErrorType::ExperimentalNever(_) => Ok(experimental_never()
                .source(source.clone())
                .primary(source, span, None)?
                .finish()),
            error_type => {
                let (stable_code, help) = parse_code(error_type);
                let mut builder = Report::error(stable_code, error_type.to_string());
                if let Some(help) = help {
                    builder = builder.help(help);
                }
                attach(builder, source, span, None, None)
            }
        }
    }

    /// Retain a compiler failure whose generated position could not be proven
    /// against user source without inventing a source label.
    pub(crate) fn from_parse_unpositioned(
        error: &ParseError,
        reason: impl Into<crate::ImmutableString>,
    ) -> Self {
        let builder = match error.err_type() {
            ParseErrorType::Resolution(error) => resolution_builder(error),
            ParseErrorType::Unexpected {
                message,
                note,
                help,
                ..
            } => unexpected_builder(message, note.as_deref(), help.as_deref()),
            ParseErrorType::ExperimentalNever(_) => experimental_never(),
            error_type => {
                let (stable_code, help) = parse_code(error_type);
                let builder = Report::error(stable_code, error_type.to_string());
                match help {
                    Some(help) => builder.help(help),
                    None => builder,
                }
            }
        };
        builder.note(reason).finish()
    }

    /// Transform a source-qualified aggregate resolution failure.
    pub(crate) fn from_resolution(
        primary: Source,
        secondary: Option<Source>,
        error: &resolve::Error,
    ) -> Result<Self, Error> {
        resolution_report_with_sources(primary, secondary, error)
    }

    /// Transform an evaluator error, recursively retaining its deepest source
    /// position and call/module frames.
    ///
    /// # Errors
    ///
    /// Returns an error only when positioned evaluator evidence falls outside
    /// the supplied source snapshot.
    pub fn from_evaluation(source: Option<Source>, error: &EvalAltResult) -> Result<Self, Error> {
        let builder = evaluation_builder(error);
        let position = deepest_position(error);
        match (source, position.is_none()) {
            (Some(source), false) => Ok(builder
                .primary(source, Span::new(position, position), None)?
                .finish()),
            (Some(source), true) => Ok(builder.source(source).finish()),
            _ => Ok(builder.finish()),
        }
    }

    /// Transform an evaluator error at an exact retained callback declaration.
    ///
    /// This form is used when an aggregate evaluator position is not local to
    /// the callback's source unit. The callback declaration remains exact,
    /// while nested call frames are retained as canonical notes.
    pub fn from_evaluation_at(
        source: Source,
        declaration: Span,
        error: &EvalAltResult,
    ) -> Result<Self, Error> {
        Ok(evaluation_builder(error)
            .primary(source, declaration, Some("callback declared here".into()))?
            .finish())
    }

    /// Transform an evaluator error at `original`, a span in `source` that
    /// [`crate::program::Positions`] gave. With no span, the report names
    /// `source` and no position in it.
    ///
    /// # Errors
    ///
    /// Returns an error only when `original` falls outside `source`.
    #[doc(hidden)]
    pub fn from_evaluation_located(
        source: Source,
        original: Option<Span>,
        error: &EvalAltResult,
    ) -> Result<Self, Error> {
        match original {
            Some(original) => Self::from_evaluation_mapped(source, original, error),
            None => Ok(evaluation_builder(error).source(source).finish()),
        }
    }

    /// Transform an evaluator error at a compiler-proven original source span.
    pub(crate) fn from_evaluation_mapped(
        source: Source,
        original: Span,
        error: &EvalAltResult,
    ) -> Result<Self, Error> {
        Ok(evaluation_builder(error)
            .primary(source, original, None)?
            .finish())
    }

    /// Transform an authority/invocation error into one canonical report.
    ///
    /// # Errors
    ///
    /// Returns an error only when nested evaluator evidence is out of bounds.
    pub fn from_program(source: Option<Source>, error: &program::Error) -> Result<Self, Error> {
        if let program::Error::Evaluation { error, .. } = error {
            return Self::from_evaluation(source, error);
        }
        let stable_code = match error {
            program::Error::Construction { .. } => code::FRAMEWORK_CONSTRUCTION,
            program::Error::EngineOriginMismatch
            | program::Error::MissingItem { .. }
            | program::Error::Mismatch { .. }
            | program::Error::InvalidArity { .. }
            | program::Error::ApplicationBoundary { .. } => code::FRAMEWORK_AUTHORITY,
            program::Error::Evaluation { .. } => unreachable!(),
        };
        let builder = Report::error(stable_code, error.to_string());
        Ok(finish_with_source(builder, source))
    }

    /// Transform an authority/invocation error at its exact retained callback declaration.
    pub fn from_program_at(
        source: Source,
        declaration: Span,
        error: &program::Error,
    ) -> Result<Self, Error> {
        if let program::Error::Evaluation { error, .. } = error {
            return Self::from_evaluation_at(source, declaration, error);
        }
        Self::from_program(Some(source), error)
    }

    /// Transform a project/environment discovery failure.
    #[must_use]
    pub fn from_project(error: &crate::project::Error) -> Self {
        use crate::project::Error as ProjectError;

        let (stable_code, help) = match error {
            ProjectError::CurrentDirectory(..) => (
                code::ENVIRONMENT_CURRENT_DIRECTORY,
                "pass an explicit `.rs` file or crate directory",
            ),
            ProjectError::InputNotFound { .. } => (
                code::ENVIRONMENT_INPUT_NOT_FOUND,
                "check the path, or create a starter with `rawr new <path>`",
            ),
            ProjectError::NotFound { .. } => (
                code::ENVIRONMENT_PROJECT_NOT_FOUND,
                "pass a `.rs` file or a marked crate directory, or run `rawr new <path>`",
            ),
            ProjectError::Ambiguous { .. } => (
                code::ENVIRONMENT_PROJECT_AMBIGUOUS,
                "pass one exact candidate directory or `.rs` file",
            ),
            ProjectError::Unreadable { .. } => (
                code::ENVIRONMENT_UNREADABLE,
                "check resource permissions and ensure Rawr source is valid UTF-8",
            ),
            ProjectError::UnsupportedInput { .. } => (
                code::ENVIRONMENT_UNSUPPORTED_INPUT,
                "pass a directory, a `.rs` file or a `Cargo.toml`",
            ),
            ProjectError::Legacy { .. } => (
                code::ENVIRONMENT_UNSUPPORTED_INPUT,
                "run `rawr new <path>` to see the layout of a Rawr crate",
            ),
            ProjectError::MissingSource { .. } => (
                code::ENVIRONMENT_MISSING_SOURCE,
                "create `src/main.rs` with `// rawr` as its first line, or pass a `.rs` file",
            ),
            ProjectError::Unmarked { .. } => (
                code::ENVIRONMENT_MISSING_SOURCE,
                "add `// rawr` as the first line of the crate root, or of a module it declares, to run it with Rawr",
            ),
            ProjectError::Cargo { .. } => (
                code::ENVIRONMENT_UNREADABLE,
                "fix what Cargo reports; `cargo metadata` and `cargo build` read the package as Rawr does",
            ),
            ProjectError::AmbiguousBinary { .. } | ProjectError::NoBinary { .. } => (
                code::ENVIRONMENT_MISSING_SOURCE,
                "pass `--bin <name>` or the binary's `.rs` file",
            ),
            ProjectError::EscapesRoot { .. } => (
                code::ENVIRONMENT_ESCAPES_ROOT,
                "move the resource inside the project root or replace the escaping symlink",
            ),
        };
        Report::error(stable_code, error.to_string())
            .help(help)
            .finish()
    }
}

/// Syntax Rust does not have, with rustc's label under the token, its note
/// and its help, at `span` when the token's position was mapped there.
fn unexpected_report(
    source: Source,
    error: &ParseErrorType,
    span: Option<Span>,
) -> Result<Report, Error> {
    let ParseErrorType::Unexpected {
        message,
        label,
        note,
        help,
        span: own,
    } = error
    else {
        unreachable!("only syntax Rust does not have is reported here");
    };
    let mut builder = unexpected_builder(message, note.as_deref(), help.as_deref());
    let span = span.unwrap_or(*own);
    builder = builder.source(source.clone());
    if !span.is_none() {
        let label = Some(label).filter(|label| !label.is_empty());
        builder = builder.primary(source, span, label.map(|label| label.clone().into()))?;
    }
    Ok(builder.finish())
}

/// The report for syntax Rust does not have, with rustc's note and help and
/// no label yet. Names Rawr keeps under another spelling read as Rust's.
fn unexpected_builder(message: &str, note: Option<&str>, help: Option<&str>) -> Builder {
    let mut builder = Report::error(
        code::PARSE_SYNTAX,
        crate::tokenizer::raw_names(message).into_owned(),
    );
    if let Some(note) = note {
        builder = builder.note(note.to_owned());
    }
    if let Some(help) = help {
        builder = builder.help(help.to_owned());
    }
    builder
}

/// rustc's E0658 for the never type `!` where only a function's output may
/// name it, with its note and no label yet.
fn experimental_never() -> Builder {
    Report::error(
        code::std_path(crate::types::never::CODE),
        crate::types::never::MESSAGE,
    )
    .note(crate::types::never::NOTE)
}

fn parse_code(error: &ParseErrorType) -> (code::Code, Option<&'static str>) {
    match error {
        ParseErrorType::UnexpectedEOF => (
            code::PARSE_SYNTAX,
            Some("finish the incomplete expression or declaration"),
        ),
        ParseErrorType::UnknownEnum(..)
        | ParseErrorType::UnknownEnumVariant(..)
        | ParseErrorType::WrongEnumVariantArity(..) => (code::RESOLVE_ENUM_PATTERN, None),
        ParseErrorType::MalformedReceiver(..) => (code::RESOLVE_RECEIVER, None),
        ParseErrorType::MalformedTypeTuple(..) => (code::RESOLVE_TYPE_SHAPE, None),
        ParseErrorType::Resolution(..) => unreachable!(),
        // rustc reports a syntax error without a code.
        _ => (code::PARSE_SYNTAX, None),
    }
}

pub(crate) fn resolution_report(source: Source, error: &resolve::Error) -> Result<Report, Error> {
    resolution_report_with_sources(source, None, error)
}

pub(crate) fn resolution_report_at(
    source: Source,
    error: &resolve::Error,
    primary: Span,
) -> Result<Report, Error> {
    Ok(sourced_builder(error, &source, primary)
        .source(source.clone())
        .primary(
            source.clone(),
            primary,
            primary_label(error, &source, primary),
        )?
        .finish())
}

/// The builder for `error`, which reads `source` where rustc's error for it
/// depends on how the source names the item.
fn sourced_builder(error: &resolve::Error, source: &Source, primary: Span) -> Builder {
    // rustc's E0425 names what the path is used as: a call's function, or
    // a value.
    if let resolve::Error::NotInModule { module, item, .. } = error {
        let kind = match (
            called(source, primary, item),
            item.starts_with(char::is_uppercase),
        ) {
            (true, false) => "function",
            (true, true) => "function, tuple struct or tuple variant",
            (false, _) => "value",
        };
        return Report::error(
            code::RESOLVE_NOT_IN_MODULE,
            format!(
                "cannot find {kind} `{item}` in module `{}`",
                written_module(source, primary, module)
            ),
        );
    }
    // A type path through a module a `use` binds names the module's own
    // path, as rustc resolves it; rustc writes the module as the source
    // does.
    if let resolve::Error::UnknownType {
        name,
        reference,
        path: false,
        imports,
    } = error
        && let Some((module, item)) = name.rsplit_once("::")
    {
        return resolution_builder(&resolve::Error::UnknownType {
            name: format!("{}::{item}", written_type_module(source, primary, module)).into(),
            reference: *reference,
            path: false,
            imports: imports.clone(),
        });
    }
    if let resolve::Error::NoItem {
        member,
        receiver,
        unsatisfied: Some(_),
        ..
    } = error
    {
        return Report::error(
            code::RESOLVE_NO_METHOD,
            format!(
                "the method `{member}` exists for {} `{}`, but its trait bounds were not \
                 satisfied",
                receiver.kind,
                receiver.found.as_ref().unwrap_or(&receiver.declared)
            ),
        );
    }
    if let Some(missing) = Missing::of(error, source, primary) {
        let builder = Report::error(
            code::RESOLVE_NO_METHOD,
            format!(
                "no {} named `{}` found for {} `{}` in the current scope",
                missing.item, missing.member, missing.receiver.kind, missing.receiver.declared
            ),
        );
        // The impls that have it, for other instances of the type, or a
        // std method of a similar name, whose place in std's source the
        // report doesn't show.
        return match error {
            resolve::Error::NoItem {
                receiver,
                similar: None,
                ..
            } if !receiver.found_for.is_empty() => {
                builder.note(found_for(missing.item, &receiver.found_for))
            }
            resolve::Error::NoItem {
                similar: Some(similar),
                ..
            } if similar.shown != resolve::Shown::Replaced && similar.declared == Span::NONE => {
                builder.help(similar_help(similar))
            }
            _ => builder,
        };
    }
    let resolve::Error::UnknownMember { owner, member, .. } = error else {
        return resolution_builder(error);
    };
    // `r#type` as the source writes it, not Rawr's spelling of it.
    let member = crate::tokenizer::raw_names(member);
    let member = member.as_ref();
    let Some(kind) = member_kind(source, primary, member) else {
        return resolution_builder(error);
    };
    let builder = match kind {
        Member::Field => Report::error(
            code::RESOLVE_NO_FIELD,
            format!("no field `{member}` on type `{}`", short(owner)),
        ),
        Member::Method => Report::error(
            code::RESOLVE_NO_METHOD,
            format!(
                "no method named `{member}` found for `{}` in the current scope",
                short(owner)
            ),
        ),
        Member::Associated => {
            let item = if member.starts_with(char::is_uppercase) {
                ENUM_ITEM
            } else {
                TYPE_ITEM
            };
            Report::error(
                code::RESOLVE_NO_METHOD,
                format!(
                    "no {item} named `{member}` found for `{}` in the current scope",
                    short(owner)
                ),
            )
        }
    };
    // rustc adds no help to these: the name is misspelled or the item
    // isn't there.
    builder
}

/// The module's path as the source writes it before the name at `at`,
/// as rustc names it: `label` for `label::describe`, which resolves to the
/// program's `crate::label`. `module` when the source has no path there.
fn written_module<'a>(source: &'a Source, at: Span, module: &'a str) -> &'a str {
    let start = at.start();
    let (Some(line), Some(column)) = (start.line(), start.position()) else {
        return module;
    };
    let Some(text) = source.text().split('\n').nth(line.saturating_sub(1)) else {
        return module;
    };
    let end = text
        .char_indices()
        .nth(column.saturating_sub(1))
        .map_or(text.len(), |(index, _)| index);
    let Some(before) = text[..end].strip_suffix("::") else {
        return module;
    };
    let begin = before
        .rfind(|character: char| {
            !(character.is_alphanumeric() || character == '_' || character == ':')
        })
        .map_or(0, |index| index + 1);
    match &before[begin..] {
        "" => module,
        written => written,
    }
}

/// The module of the type path at `at` as the source writes it: before its
/// last segment where `at` spans the whole path on one line, else before
/// the name `at` spans ([`written_module`]).
fn written_type_module<'a>(source: &'a Source, at: Span, module: &'a str) -> &'a str {
    let (start, end) = (at.start(), at.end());
    let (Some(line), Some(first), Some(last)) = (start.line(), start.position(), end.position())
    else {
        return module;
    };
    let text = source
        .text()
        .split('\n')
        .nth(line.saturating_sub(1))
        .filter(|_| end.line() == Some(line));
    let index = |text: &str, column: usize| {
        text.char_indices()
            .nth(column.saturating_sub(1))
            .map_or(text.len(), |(index, _)| index)
    };
    match text
        .and_then(|text| text.get(index(text, first)..index(text, last)))
        .and_then(|written| written.rsplit_once("::"))
    {
        Some((written, _)) if !written.is_empty() => written,
        _ => written_module(source, at, module),
    }
}

/// Whether the name at `at` in `source` is called: `(` follows it.
fn called(source: &Source, at: Span, name: &str) -> bool {
    let start = at.start();
    let (Some(line), Some(column)) = (start.line(), start.position()) else {
        return false;
    };
    let Some(text) = source.text().split('\n').nth(line.saturating_sub(1)) else {
        return false;
    };
    text.chars()
        .skip(column.saturating_sub(1) + name.chars().count())
        .find(|character| !character.is_whitespace())
        .is_some_and(|next| next == '(')
}

/// `span`, a name's use, through the name `name`: a span that is the
/// point where the name starts covers it whole.
fn named(span: Span, name: &str) -> Span {
    let start = span.start();
    match (
        start.line(),
        start.position(),
        u16::try_from(name.chars().count()),
    ) {
        (Some(line), Some(column), Ok(length)) if span.end() == start && length > 0 => {
            let line = u16::try_from(line).unwrap_or(u16::MAX);
            let column = u16::try_from(column).unwrap_or(u16::MAX);
            Span::new(
                start,
                crate::Position::new(line, column.saturating_add(length)),
            )
        }
        _ => span,
    }
}

/// Where the program writes the bound `error`, rustc's E0277, says a
/// call's argument doesn't meet.
fn bound_place(error: &resolve::Error) -> Option<&resolve::Bound> {
    match error {
        resolve::Error::MissingCapability {
            required_by:
                Some(resolve::Required {
                    place: Some(place), ..
                }),
            ..
        } => Some(place),
        _ => None,
    }
}

/// rustc's note naming the self types `found_for` of the impls that have
/// an E0599's missing `item` (`method`): "the method was found for
/// `LocalKey<Cell<T>>`", or a list of them, four at most (five where
/// there are five) and a count of the rest.
fn found_for(item: &str, found_for: &[crate::ImmutableString]) -> String {
    if let [one] = found_for {
        return format!("the {item} was found for `{one}`");
    }
    let limit = if found_for.len() == 5 { 5 } else { 4 };
    let mut note = format!("the {item} was found for");
    for ty in found_for.iter().take(limit) {
        note.push_str(&format!("\n- `{ty}`"));
    }
    if found_for.len() > limit {
        note.push_str(&format!("\nand {} more types", found_for.len() - limit));
    }
    note
}

/// rustc's note on an E0277 whose type `owner` implements a trait named as
/// the unmet `capability` is: "`A` implements similarly named trait
/// `std::fmt::Write`, but not `std::io::Write`".
fn similar_trait(error: &resolve::Error, owner: &str, capability: &str) -> Option<String> {
    let similar = bound_place(error)?.similar.as_ref()?;
    Some(format!(
        "`{owner}` implements similarly named trait `{similar}`, but not `{capability}`"
    ))
}

/// Whether `error`, rustc's E0277, is a `value.into()` whose target has no
/// `From` impl for the value: its one requirement is the `Into` std's
/// blanket impl would give the value.
fn into_bound(error: &resolve::Error) -> bool {
    match error {
        resolve::Error::MissingCapability {
            capability, chain, ..
        } => {
            capability.starts_with("From<")
                && matches!(chain.requirements(), [requirement]
                    if requirement.site.is_none() && requirement.trait_name.starts_with("Into<"))
        }
        _ => false,
    }
}

/// The placeholder that formats the value `error`, rustc's E0277, says
/// lacks a trait.
fn formatting(error: &resolve::Error) -> Option<&resolve::Placeholder> {
    match error {
        resolve::Error::MissingCapability {
            formatted: Some(placeholder),
            ..
        } => Some(placeholder),
        _ => None,
    }
}

/// rustc's note after a value's missing `Display` in a format string.
const DEBUG_INSTEAD: &str =
    "in format strings you may be able to use `{:?}` (or {:#?} for pretty-print) instead";

/// rustc's last note on a static whose type isn't `Sync`.
const SHARED_STATIC: &str = "shared static variables must have a type that implements `Sync`";

/// What rustc's help on a missing auto trait says it is missing within.
enum AutoWithin<'a> {
    /// A closure, which rustc names by its place: no help is written.
    Closure,
    /// The outermost type the chain notes the missing trait within.
    Type(Option<&'a str>),
}

/// Where the auto trait an unmet bound's `chain` ends in is missing
/// within: the outermost type that holds the one lacking it, before the
/// chain needs another trait.
fn auto_within<'a>(chain: &'a [resolve::Requirement], lacking: &str) -> AutoWithin<'a> {
    if chain
        .iter()
        .any(|requirement| matches!(requirement.site.as_deref(), Some(resolve::Site::Closure(_))))
    {
        return AutoWithin::Closure;
    }
    AutoWithin::Type(
        chain
            .iter()
            .take_while(|requirement| {
                requirement.trait_name == lacking
                    && matches!(requirement.site.as_deref(), Some(resolve::Site::Within(_)))
            })
            .last()
            .map(|holder| holder.ty.as_str()),
    )
}

/// rustc's note on a type that holds one that doesn't implement a trait.
fn appears_within(holder: &str) -> String {
    format!("required because it appears within the type `{holder}`")
}

/// An unknown member's span, which covers its name as rustc underlines it;
/// an unmet bound's argument and a wrong argument count's callee.
fn member_span(error: &resolve::Error) -> Span {
    let primary = error.primary_span();
    // An unmet bound is at the argument that has to meet it.
    if let Some(place) = bound_place(error) {
        return place.argument;
    }
    // A value a placeholder names itself is formatted at the placeholder.
    if let Some(placeholder) = formatting(error).filter(|placeholder| placeholder.inline) {
        return placeholder.at;
    }
    // rustc's E0061 is at the callee, its arguments labelled beside it.
    if let resolve::Error::ArgumentCount {
        arguments: Some(arguments),
        ..
    } = error
    {
        return arguments.callee;
    }
    let (resolve::Error::UnknownMember { member, .. }
    | resolve::Error::NoItem { member, .. }
    | resolve::Error::MemberKind { member, .. }
    | resolve::Error::NotInModule { item: member, .. }) = error
    else {
        return primary;
    };
    named(primary, &crate::tokenizer::raw_names(member))
}

/// A type as rustc names one the script imported: each path's last
/// segment, so a slice or a borrow of an imported type keeps its `[`,
/// `]` and `&` around the name (`&[Theme]`).
fn short(owner: &str) -> std::borrow::Cow<'_, str> {
    if owner.contains('<') || !owner.contains("::") {
        return owner.into();
    }
    let mut shortened = String::with_capacity(owner.len());
    let mut path = 0;
    for (at, character) in owner.char_indices() {
        if character.is_alphanumeric() || character == '_' || character == ':' {
            continue;
        }
        let segment = &owner[path..at];
        shortened.push_str(segment.rsplit("::").next().unwrap_or(segment));
        shortened.push(character);
        path = at + character.len_utf8();
    }
    let segment = &owner[path..];
    shortened.push_str(segment.rsplit("::").next().unwrap_or(segment));
    shortened.into()
}

/// What rustc's E0599 calls an associated item an enum misses.
const ENUM_ITEM: &str = "variant, associated function, or constant";

/// What it calls one another type misses.
const TYPE_ITEM: &str = "associated function or constant";

/// The item rustc's E0599 says the program's own struct or enum, or a
/// reference to one, misses: what it calls the item, the item and the
/// type.
struct Missing<'a> {
    item: &'static str,
    member: std::borrow::Cow<'a, str>,
    receiver: &'a resolve::Receiver,
}

impl<'a> Missing<'a> {
    /// The item `error` misses at `at` in `source`: a method, or an
    /// associated item `Type::member` names.
    fn of(error: &'a resolve::Error, source: &Source, at: Span) -> Option<Self> {
        let (member, receiver) = match error {
            resolve::Error::NoItem {
                member, receiver, ..
            }
            | resolve::Error::MemberKind {
                member,
                field: true,
                receiver: Some(receiver),
                ..
            } => (member, receiver),
            _ => return None,
        };
        let member = crate::tokenizer::raw_names(member);
        let item = match member_kind(source, at, &member) {
            Some(Member::Associated) if receiver.kind == "enum" => ENUM_ITEM,
            Some(Member::Associated) => TYPE_ITEM,
            _ => "method",
        };
        Some(Self {
            item,
            member,
            receiver,
        })
    }
}

/// Each declared type an impl's unmet bounds name, with its bounds as
/// rustc's label lists them: sorted, `Opaque: Clone`.
fn unmet_by_type(unsatisfied: &resolve::UnmetBounds) -> Vec<(Span, Vec<String>)> {
    let mut types: Vec<(Span, Vec<String>)> = Vec::new();
    for unmet in &unsatisfied.bounds {
        let Some(declared) = unmet.declared else {
            continue;
        };
        let bound = format!("`{}: {}`", unmet.ty, unmet.trait_name);
        match types.iter_mut().find(|(span, _)| *span == declared) {
            Some((_, bounds)) => bounds.push(bound),
            None => types.push((declared, vec![bound])),
        }
    }
    for (_, bounds) in &mut types {
        bounds.sort();
    }
    types
}

/// `a`, `a or b`, `a, b or c`, as rustc's labels list alternatives.
fn or_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

/// How source names a member: `value.member()`, `value.member` or
/// `Type::member`.
enum Member {
    Method,
    Field,
    Associated,
}

/// `None` for a struct literal or a pattern, which rustc reports apart.
fn member_kind(source: &Source, at: Span, member: &str) -> Option<Member> {
    let start = at.start();
    let line = start.line()?;
    let column = start.position()?;
    let text = source.text().split('\n').nth(line.saturating_sub(1))?;
    let characters: Vec<char> = text.chars().collect();
    let column = column.saturating_sub(1).min(characters.len());
    let before: String = characters[..column].iter().collect();
    let before = before.trim_end();
    if before.ends_with("::") {
        return Some(Member::Associated);
    }
    if !before.ends_with('.') {
        return None;
    }
    let end = (column + member.chars().count()).min(characters.len());
    let after: String = characters[end..].iter().collect();
    let after = after.trim_start();
    Some(if after.starts_with('(') || after.starts_with("::") {
        Member::Method
    } else {
        Member::Field
    })
}

fn resolution_report_with_sources(
    source: Source,
    secondary_source: Option<Source>,
    error: &resolve::Error,
) -> Result<Report, Error> {
    let builder = sourced_builder(error, &source, error.primary_span());
    let secondary_message = error.secondary_span().map(|_| match error {
        resolve::Error::MovedValue { partial: true, .. } => "value partially moved here".into(),
        resolve::Error::MovedValue { .. } => "value moved here".into(),
        resolve::Error::BorrowConflict { .. } => "borrow made here".into(),
        resolve::Error::InvalidAssignee { .. } => "cannot assign to this expression".into(),
        resolve::Error::UnboundAlternative { .. } => "variable not in all patterns".into(),
        resolve::Error::RepeatedRest { .. } => "previously used here".into(),
        resolve::Error::PatternMismatch {
            origin: Some(origin),
            ..
        } => origin.label().into(),
        resolve::Error::ArgumentCount { callee, .. } => callee.defined_here().into(),
        resolve::Error::ArgumentMismatch(_) => "arguments to this function are incorrect".into(),
        resolve::Error::LetMismatch(_) => "expected due to this".into(),
        resolve::Error::ImmutableBinding { binding, .. } => {
            format!("first assignment to `{binding}`").into()
        }
        resolve::Error::PrivateItem { item, .. } => item.defined_here().into(),
        resolve::Error::Uninitialized { .. } => {
            "binding declared here but left uninitialized".into()
        }
        resolve::Error::LocalTypeNeeded { .. } => "type must be known at this point".into(),
        resolve::Error::DuplicateImport {
            name,
            previous_declaration,
            ..
        } => format!(
            "previous import of the {} `{name}` here",
            previous_declaration.kind
        )
        .into(),
        resolve::Error::UnknownMacro { .. } => {
            "a macro with the same name exists, but it appears later".into()
        }
        resolve::Error::Macro {
            fragment: Some((_, label)),
            ..
        } => label.clone(),
        resolve::Error::Redefined {
            name,
            import,
            imported_first: true,
            ..
        } => format!("previous import of the {} `{name}` here", import.kind).into(),
        resolve::Error::Redefined {
            name, definition, ..
        } => {
            let source = secondary_source.as_ref().unwrap_or(&source);
            format!(
                "previous definition of the {} `{name}` here",
                super::definition::kind(source, *definition)
            )
            .into()
        }
        _ => crate::ImmutableString::from("first declaration or related definition is here"),
    });
    let mut builder = builder.source(source.clone());
    if !error.primary_span().is_none() {
        let label = primary_label(error, &source, error.primary_span());
        // E0255 marks a definition after the import by its header.
        let at = match error {
            resolve::Error::Redefined {
                imported_first: true,
                definition,
                ..
            } => super::definition::span(&source, *definition),
            _ => member_span(error),
        };
        builder = builder.primary(source.clone(), at, label)?;
    }
    if let resolve::Error::MovedValue {
        name,
        cause: Some(cause),
        ..
    } = error
        && let resolve::MovedPlace::Local(declaration) = cause.moved
    {
        builder = builder.secondary(
            source.clone(),
            declaration,
            Some(
                format!(
                    "move occurs because `{name}` has type `{}`, which does not implement the \
                     `Copy` trait",
                    cause.ty
                )
                .into(),
            ),
        )?;
    }
    if let resolve::Error::ReturnWithoutValue {
        output,
        written: Some(written),
        ..
    } = error
    {
        builder = builder.secondary(
            source.clone(),
            *written,
            Some(format!("expected `{output}` because of this return type").into()),
        )?;
    }
    // rustc explains where the temporary that keeps the borrow is made
    // and dropped.
    if let resolve::Error::TailTemporary(explanation) = error {
        for (span, label) in explanation.labels() {
            builder = builder.secondary(source.clone(), span, Some(label.into()))?;
        }
    }
    // rustc marks the lifetimes it names.
    if let resolve::Error::Outlives(reports) = error {
        for (span, label) in reports.first().lifetimes() {
            if !span.is_none() {
                builder = builder.secondary(source.clone(), span, Some(label.into()))?;
            }
        }
    }
    // rustc labels the last of a tuple pattern's declared fields.
    if let resolve::Error::PatternFields {
        variant,
        expected,
        found,
        fields,
        ..
    } = error
    {
        let declared = resolve::PatternFields {
            variant: *variant,
            expected: *expected,
            found: *found,
        }
        .declared();
        for (index, field) in fields.iter().enumerate() {
            let label = (index + 1 == fields.len()).then(|| declared.clone().into());
            builder = builder.secondary(source.clone(), *field, label)?;
        }
    }
    // Each unresolved member of one `use` is marked as the first is.
    let imports = match error {
        resolve::Error::UnknownImports { imports } => imports.as_ref(),
        _ => std::slice::from_ref(error),
    };
    for (index, import) in imports.iter().enumerate() {
        if index > 0 {
            let label = primary_label(import, &source, import.primary_span());
            builder = builder.also_primary(source.clone(), import.primary_span(), label)?;
        }
        if let resolve::Error::UnknownImport {
            path,
            missing: missing @ resolve::Unresolved::Item { segment, .. },
            reference,
        } = import
            && segment != reference
        {
            builder = builder.secondary(
                source.clone(),
                *segment,
                missing.label(path).map(Into::into),
            )?;
        }
    }
    // rustc marks the definition of the type that misses the item.
    if let Some(missing) = Missing::of(error, &source, error.primary_span())
        && let Some(definition) = missing.receiver.definition
    {
        builder = builder.secondary(
            source.clone(),
            super::definition::header(&source, definition),
            Some(
                format!(
                    "{} `{}` not found for this {}",
                    missing.item, missing.member, missing.receiver.kind
                )
                .into(),
            ),
        )?;
    }
    // rustc marks each type that misses a bound the method's impl needs.
    if let resolve::Error::NoItem {
        unsatisfied: Some(unsatisfied),
        ..
    } = error
    {
        for (declared, bounds) in unmet_by_type(unsatisfied) {
            builder = builder.secondary(
                source.clone(),
                super::definition::header(&source, declared),
                Some(format!("doesn't satisfy {}", or_list(&bounds)).into()),
            )?;
        }
    }
    // rustc labels each operand with its type, and an assignment's left
    // operand with the operator it can't use.
    if let resolve::Error::BinaryOperation { operation, .. } = error {
        for (span, label) in &operation.labels {
            builder = builder.secondary(source.clone(), *span, Some(label.clone()))?;
        }
    }
    if let resolve::Error::ArgumentCount {
        arguments: Some(arguments),
        call,
        ..
    } = error
    {
        for (span, label) in super::arguments::labels(arguments, &source, call.end()) {
            builder = builder.secondary(source.clone(), span, Some(label))?;
        }
    }
    if let Some(callee) = bound_place(error).and_then(|place| place.callee) {
        builder = builder.secondary(
            source.clone(),
            callee,
            Some("required by a bound introduced by this call".into()),
        )?;
    }
    if let Some(placeholder) = formatting(error).filter(|placeholder| !placeholder.inline) {
        builder = builder.secondary(
            source.clone(),
            placeholder.at,
            Some("required by this formatting parameter".into()),
        )?;
    }
    let secondary_source = secondary_source.unwrap_or_else(|| source.clone());
    let detail = match error {
        resolve::Error::PrivateItem {
            detail: Some(detail),
            ..
        } => Some(&**detail),
        _ => None,
    };
    match detail {
        // A constructor's fields, beside the use.
        Some(resolve::Detail::Constructor(resolve::Fields {
            fields: Some(fields),
            ..
        })) => {
            builder = builder.secondary(
                secondary_source.clone(),
                *fields,
                Some(
                    resolve::Private::TupleStructConstructor
                        .defined_here()
                        .into(),
                ),
            )?;
        }
        // The item past a private module, when no public path reaches it.
        Some(resolve::Detail::Through(resolve::Beyond {
            item,
            name,
            reference,
            reexport: None,
            ..
        })) => {
            let label = format!("{} `{name}` is not publicly re-exported", item.noun());
            builder = builder.secondary(source.clone(), *reference, Some(label.into()))?;
        }
        _ => {}
    }
    if let Some(secondary) = error.secondary_span().filter(|span| !span.is_none()) {
        builder = match sectioned(error, &secondary_source, secondary) {
            Some(section) => {
                let builder = builder.section(section)?;
                match detail {
                    Some(resolve::Detail::Import(referent)) => {
                        builder.section(referent_section(referent, &secondary_source))?
                    }
                    _ => builder,
                }
            }
            None => {
                // E0624 labels the private function whole, and E0255 the
                // definition's header.
                let secondary = match error {
                    resolve::Error::PrivateItem { item, .. } if item.code() == "E0624" => {
                        super::definition::span(&secondary_source, secondary)
                    }
                    resolve::Error::Redefined {
                        imported_first: false,
                        ..
                    } => super::definition::span(&secondary_source, secondary),
                    _ => secondary,
                };
                builder.secondary(secondary_source.clone(), secondary, secondary_message)?
            }
        };
    }
    for section in sections(error, &source) {
        builder = builder.section(section)?;
    }
    if let Some(suggestion) = suggestion(error, &source)? {
        builder = builder.suggestion(suggestion);
    }
    for suggestion in binding_suggestions(error, &source)? {
        builder = builder.suggestion(suggestion);
    }
    if let Some(suggestion) = direct_suggestion(error, &source)? {
        builder = builder.suggestion(suggestion);
    }
    if let Some(suggestion) = detail
        .map(|detail| private_suggestion(detail, &source, &secondary_source))
        .transpose()?
        .flatten()
    {
        builder = builder.suggestion(suggestion);
    }
    // rustc's further lifetime errors of the function, each its own, and
    // its help after them.
    if let resolve::Error::Outlives(reports) = error {
        for report in reports.rest() {
            let one = resolve::outlives::Reports::alone(report.clone());
            let follower = resolution_report_with_sources(
                source.clone(),
                Some(secondary_source.clone()),
                &resolve::Error::Outlives(Box::new(one)),
            )?;
            builder = builder.follower(follower);
        }
        if let Some((message, helps)) = reports.afterword() {
            let helps = helps.into_iter().map(Into::into).collect();
            builder = builder.afterword(super::Afterword::new(message, helps));
        }
    }
    Ok(builder.finish())
}

/// The code rustc suggests for a private item, `detail` beside it, used in
/// `source` and declared in `declared`: the path the use could name the
/// item by instead, or `pub ` before each private field of a tuple
/// struct's constructor.
fn private_suggestion(
    detail: &resolve::Detail,
    source: &Source,
    declared: &Source,
) -> Result<Option<Suggestion>, Error> {
    let (message, edits) = match detail {
        resolve::Detail::Import(resolve::Referent {
            item,
            instead: Some(resolve::Instead::Item(path)),
            written,
            ..
        }) => (
            format!("consider importing this {} instead", item.noun()),
            vec![Edit::new(source.clone(), *written, path.as_str())?],
        ),
        resolve::Detail::Import(resolve::Referent {
            instead: Some(resolve::Instead::Import(path)),
            written,
            ..
        }) => (
            format!(
                "import `{}` directly",
                path.rsplit("::").next().unwrap_or(path)
            ),
            vec![Edit::new(source.clone(), *written, path.as_str())?],
        ),
        resolve::Detail::Through(resolve::Beyond {
            item,
            reexport: Some(path),
            written,
            ..
        }) => (
            format!(
                "consider importing this {} through its public re-export instead",
                item.noun()
            ),
            vec![Edit::new(source.clone(), *written, path.as_str())?],
        ),
        resolve::Detail::Constructor(resolve::Fields { private, count, .. }) => {
            let field = if *count == 1 { "field" } else { "fields" };
            let edits = private
                .iter()
                .map(|at| Edit::new(declared.clone(), Span::new(*at, *at), "pub "))
                .collect::<Result<Vec<_>, _>>()?;
            (
                format!("consider making the {field} publicly accessible"),
                edits,
            )
        }
        _ => return Ok(None),
    };
    Ok(Suggestion::of(message, Style::Verbose, edits))
}

/// The note rustc gives `at`, the place in `source` that `error` relates
/// to, as a section of its own, where it puts no label at that place
/// beside the error's own.
fn sectioned(error: &resolve::Error, source: &Source, at: Span) -> Option<Section> {
    let note = match error {
        // The parameters the call gives nothing are marked beside the
        // callee's name.
        resolve::Error::ArgumentCount {
            callee, arguments, ..
        } => {
            let section = Section::note(callee.defined_here()).primary(source.clone(), at, None);
            let declared = arguments
                .iter()
                .flat_map(|arguments| super::arguments::declared(arguments));
            return Some(declared.fold(section, |section, parameter| {
                section.secondary(source.clone(), parameter, None)
            }));
        }
        // An import's note shows its path as written.
        resolve::Error::PrivateItem {
            item: item @ resolve::Private::Import(_),
            name,
            ..
        } => {
            let note = format!("the {} `{name}` is defined here...", item.noun());
            return Some(Section::note(note).primary(source.clone(), at, None));
        }
        // E0603 shows a unit struct through its `;`.
        resolve::Error::PrivateItem {
            item: item @ (resolve::Private::Struct | resolve::Private::UnitStruct),
            name,
            ..
        } => {
            let note = format!("the {} `{name}` is defined here", item.noun());
            let item = super::definition::span(source, at);
            let (line, column) = (item.end().line(), item.end().position());
            let semicolon = line.zip(column).is_some_and(|(line, column)| {
                let text = source.text();
                text[super::render::offset(text, line, column)..].starts_with(';')
            });
            let mut end = item.end();
            if semicolon {
                end.advance();
            }
            let item = Span::new(item.start(), end);
            return Some(Section::note(note).primary(source.clone(), item, None));
        }
        // E0603's note shows the item whole; E0624 labels the function
        // beside the call.
        resolve::Error::PrivateItem { item, name, .. } if item.code() == "E0603" => {
            format!("the {} `{name}` is defined here", item.noun())
        }
        _ => return None,
    };
    Some(Section::note(note).primary(source.clone(), super::definition::span(source, at), None))
}

/// rustc's note on the item a private import binds, in `source`, the
/// import's: the item whole, which the use could import directly when it
/// sees it.
fn referent_section(referent: &resolve::Referent, source: &Source) -> Section {
    let note = format!(
        "...and refers to the {} `{}` which is defined here",
        referent.item.noun(),
        referent.name
    );
    let label = referent
        .visible
        .then(|| crate::ImmutableString::from("you could import this directly"));
    Section::note(note).primary(
        source.clone(),
        super::definition::span(source, referent.declaration),
        label,
    )
}

/// The notes rustc gives `error` with places of their own, in `source`.
/// rustc's note on the program's type a pattern on `ty` misses values of,
/// at its name and each variant it misses, then the matched value's type.
fn defined_here(ty: &str, uncovered: &resolve::Uncovered, source: &Source) -> Section {
    // rustc names the type below the matched value's references.
    let mut defined = ty;
    while let Some(target) = defined
        .strip_prefix("&mut ")
        .or_else(|| defined.strip_prefix('&'))
    {
        defined = target;
    }
    let section = Section::note(format!("`{defined}` defined here")).primary(
        source.clone(),
        uncovered.name,
        None,
    );
    uncovered
        .variants
        .iter()
        .fold(section, |section, variant| {
            section.secondary(source.clone(), *variant, Some("not covered".into()))
        })
        .followed(format!("the matched value is of type `{ty}`"))
}

fn sections(error: &resolve::Error, source: &Source) -> Vec<Section> {
    match error {
        // What the argument makes the call's type, and the function's
        // definition with the parameter marked.
        resolve::Error::ArgumentMismatch(mismatch) => {
            let mut sections = Vec::new();
            if mismatch.generic {
                let help = format!(
                    "the return type of this call is `{}` due to the type of the argument passed",
                    mismatch.actual
                );
                let influences = format!(
                    "this argument influences the return type of `{}`",
                    mismatch.function
                );
                sections.push(
                    Section::help(help)
                        .primary(source.clone(), mismatch.call, None)
                        .secondary(source.clone(), mismatch.argument, Some(influences.into())),
                );
            }
            if let Some((name, parameter)) = mismatch.definition {
                sections.push(
                    Section::note(resolve::Callee::Function.defined_here())
                        .primary(source.clone(), name, None)
                        .secondary(source.clone(), parameter, None),
                );
            }
            sections
        }
        // The impl's bounds the receiver misses, where the impl writes
        // them, and its self type.
        resolve::Error::NoItem {
            unsatisfied: Some(unsatisfied),
            ..
        } => {
            let mut named = unsatisfied
                .bounds
                .iter()
                .map(|unmet| format!("`{}: {}`", unmet.ty, unmet.trait_name))
                .collect::<Vec<_>>();
            named.sort();
            let message = match &named[..] {
                [one] => format!("trait bound {one} was not satisfied"),
                many => format!(
                    "the following trait bounds were not satisfied:\n{}",
                    many.join("\n")
                ),
            };
            let section =
                unsatisfied
                    .bounds
                    .iter()
                    .fold(Section::note(message), |section, unmet| {
                        section.primary(
                            source.clone(),
                            unmet.bound,
                            Some("unsatisfied trait bound introduced here".into()),
                        )
                    });
            vec![section.secondary(source.clone(), unsatisfied.owner, None)]
        }
        // Each type the program declares that holds what isn't `Sync`, at
        // its name, followed by the lines after it.
        resolve::Error::UnsharedStatic { appears, .. } => {
            let mut sections = Vec::<Section>::new();
            for (holder, site) in appears {
                match site {
                    Some(site) => sections.push(Section::note(appears_within(holder)).primary(
                        source.clone(),
                        *site,
                        None,
                    )),
                    None => {
                        if let Some(section) = sections.pop() {
                            sections.push(section.followed(appears_within(holder)));
                        }
                    }
                }
            }
            if let Some(section) = sections.pop() {
                sections.push(section.followed(SHARED_STATIC));
            }
            sections
        }
        // A similar item the call can't take in place, at its definition.
        resolve::Error::NoItem {
            similar: Some(similar),
            ..
        } if similar.shown != resolve::Shown::Replaced && similar.declared != Span::NONE => {
            vec![Section::help(similar_help(similar)).primary(
                source.clone(),
                super::definition::span(source, similar.declared),
                None,
            )]
        }
        // The enum's name, and each variant no arm covers.
        resolve::Error::NonExhaustive {
            ty,
            uncovered: Some(uncovered),
            uninhabited_target,
            ..
        } => {
            let section = defined_here(ty, uncovered, source);
            vec![if *uninhabited_target {
                section.followed(resolve::INHABITED_REFERENCES)
            } else {
                section
            }]
        }
        resolve::Error::Refutable {
            ty,
            uncovered: Some(uncovered),
            ..
        } => vec![defined_here(ty, uncovered, source)],
        // E0364 notes the re-export it refuses at that re-export.
        resolve::Error::StdPath {
            code: "E0364",
            note: Some(note),
            reference,
            ..
        } => vec![Section::note(note.clone()).primary(source.clone(), *reference, None)],
        // The parameter that takes the value, which rustc suggests making
        // a borrow; the type of a value that isn't `Clone`, which rustc
        // notes could derive it, with the move a clone would keep the
        // value through.
        resolve::Error::MovedValue {
            moved,
            cause: Some(cause),
            ..
        } => {
            let parameter = cause.parameter.iter().map(|parameter| {
                Section::note(format!(
                    "consider changing this parameter type in {} `{}` to borrow instead if \
                     owning the value isn't necessary",
                    parameter.kind, parameter.function
                ))
                .primary(
                    source.clone(),
                    parameter.ty,
                    Some("this parameter takes ownership of the value".into()),
                )
                .secondary(
                    source.clone(),
                    parameter.name,
                    Some(format!("in this {}", parameter.kind).into()),
                )
            });
            let derivable = match &cause.cloning {
                resolve::Cloning::Derivable { ty, name } => Some(
                    Section::note(format!(
                        "if `{ty}` implemented `Clone`, you could clone the value"
                    ))
                    .primary(
                        source.clone(),
                        super::definition::span(source, *name),
                        Some("consider implementing `Clone` for this type".into()),
                    )
                    .secondary(
                        source.clone(),
                        *moved,
                        Some("you could clone this value".into()),
                    ),
                ),
                resolve::Cloning::Clone | resolve::Cloning::Reborrow | resolve::Cloning::None => {
                    None
                }
            };
            parameter.chain(derivable).collect()
        }
        // `Display`'s help at the type's definition, then a bound the
        // program writes.
        resolve::Error::MissingCapability {
            owner,
            capability,
            declared,
            required_by,
            chain,
            ..
        } => {
            // rustc's help at the definition for each trait no derive
            // gives, at a bound a call's argument doesn't meet.
            let at_definition = capability == "Display"
                || into_bound(error)
                || (bound_place(error).is_some() && !resolve::derivable(capability));
            let help = declared.filter(|_| at_definition).map(|declared| {
                let written = if capability == "Display" {
                    "std::fmt::Display"
                } else {
                    capability.as_str()
                };
                let help = Section::help(format!(
                    "the trait `{written}` is not implemented for `{owner}`"
                ))
                .primary(
                    source.clone(),
                    super::definition::span(source, declared),
                    None,
                );
                let help = match similar_trait(error, owner, capability) {
                    Some(note) => help.followed(note),
                    None => help,
                };
                match formatting(error) {
                    Some(_) => help.followed(DEBUG_INSTEAD),
                    None if into_bound(error) => super::requirement::lines(chain.requirements())
                        .into_iter()
                        .fold(help, Section::followed),
                    None => help,
                }
            });
            let bound = match required_by {
                Some(resolve::Required {
                    item,
                    place: Some(place),
                }) => Some(
                    Section::note(format!("required by a bound in `{item}`")).primary(
                        source.clone(),
                        place.bound,
                        Some(format!("required by this bound in `{item}`").into()),
                    ),
                ),
                _ => None,
            };
            let chain =
                super::requirement::sections(chain.requirements(), owner, capability, source);
            help.into_iter().chain(chain).chain(bound).collect()
        }
        // The program's own type an operator's trait has no impl for.
        resolve::Error::BinaryOperation { operation, .. } => operation
            .missing
            .iter()
            .map(|missing| {
                let capability = missing.written();
                Section::note(format!(
                    "an implementation of `{capability}` might be missing for `{}`",
                    missing.owner
                ))
                .primary(
                    source.clone(),
                    super::definition::header(source, missing.declared),
                    Some(format!("must implement `{capability}`").into()),
                )
            })
            .collect(),
        // An arm's `&mut` pattern of one binding on a `&` value: rustc
        // notes the `mut` binding it may have meant.
        resolve::Error::PatternMismatch { types, pattern, .. } => types
            .binding
            .iter()
            .filter(|binding| binding.arm)
            .map(|binding| {
                Section::note(format!(
                    "to declare a mutable binding use: `mut {}`",
                    binding.name
                ))
                .primary(source.clone(), *pattern, None)
            })
            .collect(),
        _ => Vec::new(),
    }
}

/// rustc's help after the imports it offers for a path whose first
/// segment names nothing (#808): "if you import `Duration`, refer to it
/// directly", dropping the segments before it.
fn direct_suggestion(error: &resolve::Error, source: &Source) -> Result<Option<Suggestion>, Error> {
    let resolve::Error::UnknownType { imports, .. } = error else {
        return Ok(None);
    };
    let Some(direct) = imports
        .direct
        .as_ref()
        .filter(|_| !imports.candidates.is_empty())
    else {
        return Ok(None);
    };
    Ok(Some(Suggestion::new(
        format!("if you import `{}`, refer to it directly", direct.name),
        Style::Verbose,
        Edit::new(source.clone(), direct.prefix, "")?,
    )))
}

/// rustc's suggestions for a binding assigned twice, in `source`: `mut`,
/// and `ref mut` for one a pattern matched against a value declares; and
/// `mut` for a local borrowed `&mut`.
fn binding_suggestions(error: &resolve::Error, source: &Source) -> Result<Vec<Suggestion>, Error> {
    if let resolve::Error::ImmutableBorrow { declared, .. } = error {
        if declared.is_none() {
            return Ok(Vec::new());
        }
        let before = Span::new(declared.start(), declared.start());
        return Ok(vec![Suggestion::new(
            "consider changing this to be mutable",
            Style::Verbose,
            Edit::new(source.clone(), before, "mut ")?,
        )]);
    }
    let resolve::Error::ImmutableBinding {
        declared, matched, ..
    } = error
    else {
        return Ok(Vec::new());
    };
    if declared.is_none() {
        return Ok(Vec::new());
    }
    let before = Span::new(declared.start(), declared.start());
    let mutable = Suggestion::new(
        "consider making this binding mutable",
        Style::Verbose,
        Edit::new(source.clone(), before, "mut ")?,
    );
    let borrow = matched
        .then(|| Edit::new(source.clone(), before, "ref mut "))
        .transpose()?
        .map(|edit| {
            Suggestion::new(
                "to modify the original value, take a borrow instead",
                Style::Verbose,
                edit,
            )
        });
    Ok([mutable].into_iter().chain(borrow).collect())
}

/// rustc's suggestion of `code`, under `message`, on a line of its own
/// above the one `at` is on in `source`, indented as `at` is.
fn above(
    message: &str,
    code: &str,
    at: crate::Position,
    source: &Source,
) -> Result<Option<Suggestion>, Error> {
    let (Some(line), Some(column)) = (at.line(), at.position()) else {
        return Ok(None);
    };
    let indent: String = source
        .text()
        .split('\n')
        .nth(line.saturating_sub(1))
        .map(|line| line.chars().take(column.saturating_sub(1)).collect())
        .unwrap_or_default();
    let start = crate::Position::new(u16::try_from(line).unwrap_or(u16::MAX), 1);
    let edit = Edit::new(
        source.clone(),
        Span::new(start, start),
        format!("{indent}{code}\n"),
    )?;
    Ok(Some(Suggestion::new(message, Style::Verbose, edit)))
}

/// rustc's suggestion to import one of `imports` in `source`: each item's
/// `use` on a line of its own above the line rustc puts it at, as
/// indented, the items as alternatives.
fn imported(imports: &resolve::Imports, source: &Source) -> Result<Option<Suggestion>, Error> {
    let (Some(message), Some(at)) = (imports.message(), imports.placement) else {
        return Ok(None);
    };
    let mut suggestion: Option<Suggestion> = None;
    for candidate in &imports.candidates {
        let Some(way) = above(&message, &format!("use {};", candidate.path), at, source)? else {
            continue;
        };
        suggestion = Some(match suggestion {
            Some(suggestion) => suggestion.alternative(way.edits().to_vec()),
            None => way,
        });
    }
    Ok(suggestion)
}

/// The code rustc suggests for `error`, in `source`.
/// rustc's help naming `similar`, which the call can't take in place:
/// "there is a method `go` with a similar name, but with different
/// arguments".
fn similar_help(similar: &resolve::Similar) -> String {
    let suffix = match similar.shown {
        resolve::Shown::DifferentArguments => ", but with different arguments",
        _ => "",
    };
    format!("{}{suffix}", similar_message(similar))
}

/// rustc's help naming `similar`: "there is a method `go` with a similar
/// name".
fn similar_message(similar: &resolve::Similar) -> String {
    let article = if similar.kind.starts_with('a') {
        "an"
    } else {
        "a"
    };
    format!(
        "there is {article} {} `{}` with a similar name",
        similar.kind, similar.name
    )
}

fn suggestion(error: &resolve::Error, source: &Source) -> Result<Option<Suggestion>, Error> {
    let suggestion = |message: &str, style, span: Span, replacement: &str| {
        Edit::new(source.clone(), span, replacement)
            .map(|edit| Some(Suggestion::new(message, style, edit)))
    };
    // An insertion where `span` starts, and one where it ends.
    let before = |span: Span| Span::new(span.start(), span.start());
    let after = |span: Span| Span::new(span.end(), span.end());
    match error {
        resolve::Error::TailTemporary(explanation) => {
            let (message, places) = explanation.help();
            let mut edits = Vec::with_capacity(places.len());
            for (span, text) in places {
                edits.push(Edit::new(source.clone(), span, &text)?);
            }
            Ok(Suggestion::of(&message, Style::Verbose, edits))
        }
        resolve::Error::Outlives(reports) => match reports.first().suggestion() {
            Some(suggested) => {
                let lifetime = suggested.lifetime;
                let mut edits = Vec::with_capacity(suggested.places.len());
                for place in &suggested.places {
                    let (span, text) = match *place {
                        // A blank before what follows unless one is there.
                        resolve::outlives::Place::Spaced(ampersand) => {
                            let at = ampersand.end();
                            let mut next = at;
                            next.advance();
                            let spaced = Span::new(at, next)
                                .text(source.text())
                                .starts_with(char::is_whitespace);
                            let blank = if spaced { "" } else { " " };
                            (after(ampersand), format!("'{lifetime}{blank}"))
                        }
                        resolve::outlives::Place::After(ampersand) => {
                            (after(ampersand), format!("'{lifetime} "))
                        }
                        resolve::outlives::Place::Over(placeholder) => {
                            (placeholder, format!("'{lifetime}"))
                        }
                        resolve::outlives::Place::Parameter { at, listed: true } => {
                            (at, format!("'{lifetime}, "))
                        }
                        resolve::outlives::Place::Parameter { at, listed: false } => {
                            (at, format!("<'{lifetime}>"))
                        }
                    };
                    edits.push(Edit::new(source.clone(), span, text)?);
                }
                edits.sort_by_key(|edit| edit.span().start());
                Ok(Suggestion::of(&suggested.message, Style::Verbose, edits))
            }
            None => Ok(None),
        },
        // The derives the first type that misses them takes.
        resolve::Error::NoItem {
            unsatisfied: Some(unsatisfied),
            ..
        } => {
            let Some((owner, declared, mut derived)) =
                unsatisfied.bounds.iter().find_map(|unmet| {
                    let declared = unmet.declared?;
                    let derived = unsatisfied
                        .bounds
                        .iter()
                        .filter(|other| other.ty == unmet.ty && other.derive)
                        .map(|other| other.trait_name.as_str())
                        .collect::<Vec<_>>();
                    (!derived.is_empty()).then_some((&unmet.ty, declared, derived))
                })
            else {
                return Ok(None);
            };
            derived.sort_unstable();
            let derived = derived.join(", ");
            above(
                &format!("consider annotating `{owner}` with `#[derive({derived})]`"),
                &format!("#[derive({derived})]"),
                super::definition::span(source, declared).start(),
                source,
            )
        }
        resolve::Error::NoItem {
            similar: Some(similar),
            ..
        } if similar.shown == resolve::Shown::Replaced => suggestion(
            &similar_message(similar),
            Style::Verbose,
            member_span(error),
            &similar.name,
        ),
        resolve::Error::MemberKind {
            field: true,
            arguments: Some(arguments),
            ..
        } => suggestion("remove the arguments", Style::Inline, *arguments, ""),
        resolve::Error::MemberKind { field: false, .. } => suggestion(
            "use parentheses to call the method",
            Style::Verbose,
            after(member_span(error)),
            "()",
        ),
        resolve::Error::UnknownField {
            reference,
            hint: resolve::FieldHint::Similar(similar),
            ..
        } => suggestion(
            "a field with a similar name exists",
            Style::Verbose,
            *reference,
            similar,
        ),
        resolve::Error::WrongKind {
            annotation: Some(between),
            ..
        } => suggestion(
            "you might have meant to use `:` for type annotation",
            Style::Verbose,
            *between,
            ": ",
        ),
        resolve::Error::WrongKind {
            expected: "function",
            found: "macro",
            name,
            reference,
            ..
        } => suggestion(
            "use `!` to invoke the macro",
            Style::Verbose,
            after(named(*reference, name)),
            "!",
        ),
        resolve::Error::Unboxed {
            help: Some(resolve::Boxing::New),
            expression,
            ..
        } => Ok(Some(
            Suggestion::new(
                "store this in the heap by calling `Box::new`",
                Style::Verbose,
                Edit::new(source.clone(), before(*expression), "Box::new(")?,
            )
            .edit(Edit::new(source.clone(), after(*expression), ")")?),
        )),
        resolve::Error::Unboxed {
            help: Some(resolve::Boxing::Into(from)),
            expression,
            ..
        } => suggestion(
            &format!(
                "call `Into::into` on this expression to convert `{from}` into `Box<dyn \
                 std::error::Error>`"
            ),
            Style::Verbose,
            after(*expression),
            ".into()",
        ),
        resolve::Error::MovedValue {
            moved,
            cause: Some(cause),
            ..
        } if cause.cloning == resolve::Cloning::Clone => suggestion(
            "consider cloning the value if the performance cost is acceptable",
            Style::Verbose,
            after(*moved),
            ".clone()",
        ),
        resolve::Error::MovedValue {
            name,
            moved,
            cause: Some(cause),
            ..
        } if cause.cloning == resolve::Cloning::Reborrow => suggestion(
            &format!("consider creating a fresh reborrow of `{name}` here"),
            Style::Verbose,
            before(*moved),
            "&mut *",
        ),
        resolve::Error::ArgumentCount {
            arguments: Some(arguments),
            call,
            ..
        } => super::arguments::suggestion(arguments, source, call.end()),
        // rustc names the second import `Other` and its name, or
        // `other_` and a lowercase one.
        resolve::Error::DuplicateImport {
            name,
            declaration: import,
            ..
        }
        | resolve::Error::Redefined { name, import, .. } => {
            let other = if name.starts_with(char::is_uppercase) {
                format!("Other{name}")
            } else {
                format!("other_{name}")
            };
            suggestion(
                "you can use `as` to change the binding name of the import",
                Style::Verbose,
                import.rename,
                &format!(" as {other}"),
            )
        }
        resolve::Error::UnknownFunction { imports, .. }
        | resolve::Error::UnknownVariable { imports, .. }
        | resolve::Error::UnknownType { imports, .. }
        | resolve::Error::UnknownTrait { imports, .. } => imported(imports, source),
        resolve::Error::UnscopedMethod {
            member,
            path,
            placement: Some(at),
            ..
        } => {
            let name = path.rsplit("::").next().unwrap_or(path);
            above(
                &format!(
                    "trait `{name}` which provides `{member}` is implemented but not in scope; \
                     perhaps you want to import it"
                ),
                &format!("use {path};"),
                *at,
                source,
            )
        }
        resolve::Error::UnscopedWrite {
            placement: Some(at),
            writer,
            ..
        } => above(
            "trait `Write` which provides `write_fmt` is implemented but not in scope; perhaps \
             you want to import it",
            &format!("use {writer};"),
            *at,
            source,
        ),
        resolve::Error::NonExhaustive {
            witnesses, arms, ..
        } => {
            let (message, pattern) = resolve::NonExhaustive(witnesses).help();
            super::arm::suggestion(arms, &pattern, message, source)
        }
        resolve::Error::Refutable {
            witnesses, site, ..
        } => {
            let Some((message, edits)) = resolve::Refutable { witnesses, site }.suggestion() else {
                return Ok(None);
            };
            let edits = edits
                .into_iter()
                .map(|(at, code)| Edit::new(source.clone(), Span::new(at, at), code))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Suggestion::of(message, Style::Verbose, edits))
        }
        resolve::Error::LocalTypeNeeded {
            name,
            ty,
            annotation: Some(annotation),
            ..
        } => {
            let specified = match (&annotation.parameter, ty) {
                (Some(parameter), _) => {
                    format!(", where the type for type parameter `{parameter}` is specified")
                }
                (None, Some(_)) => ", where the placeholders `_` are specified".to_owned(),
                (None, None) => String::new(),
            };
            suggestion(
                &format!("consider giving `{name}` an explicit type{specified}"),
                Style::Verbose,
                annotation.at,
                &format!(": {}", annotation.ty),
            )
        }
        resolve::Error::Uninitialized {
            assign: Some(assignment),
            ..
        } => suggestion(
            "consider assigning a value",
            Style::Verbose,
            assignment.at,
            &assignment.code,
        ),
        resolve::Error::ReturnWithoutValue {
            at,
            value: Some(value),
            ..
        } => suggestion(
            "give the `return` a value of the expected type",
            Style::Verbose,
            after(*at),
            &format!(" {value}"),
        ),
        // The derive goes on its own line above the type, as indented.
        resolve::Error::MissingCapability {
            owner,
            capability,
            derive: true,
            declared: Some(declared),
            ..
        } if resolve::derivable(capability) => above(
            &format!("consider annotating `{owner}` with `#[derive({capability})]`"),
            &format!("#[derive({capability})]"),
            super::definition::span(source, *declared).start(),
            source,
        ),
        // A derivable trait of the type with itself: `PartialOrd` derives
        // with `PartialEq`, its supertrait. The arithmetic and bit traits
        // don't derive, and a derive gives no impl for another type.
        resolve::Error::BinaryOperation { operation, .. } => match &operation.missing {
            Some(missing) if missing.operand.is_none() => {
                let derived = match missing.capability.as_str() {
                    "PartialEq" => "PartialEq",
                    "PartialOrd" => "PartialEq, PartialOrd",
                    _ => return Ok(None),
                };
                above(
                    &format!(
                        "consider annotating `{}` with `#[derive({derived})]`",
                        missing.owner
                    ),
                    &format!("#[derive({derived})]"),
                    super::definition::header(source, missing.declared).start(),
                    source,
                )
            }
            _ => Ok(None),
        },
        resolve::Error::SlicePattern {
            sliceable: true,
            subject: Some(subject),
            ..
        } => suggestion(
            "consider slicing here",
            Style::Verbose,
            after(*subject),
            "[..]",
        ),
        // An arm's `&mut` is removed, so the binding binds by the default
        // binding mode; a `let`'s binding is declared `mut` in its place.
        resolve::Error::PatternMismatch { types, pattern, .. } => match &types.binding {
            Some(binding) if binding.arm => suggestion(
                "consider removing `&mut` from the pattern",
                Style::Verbose,
                Span::new(pattern.start(), binding.span.start()),
                "",
            ),
            Some(binding) => suggestion(
                "to declare a mutable variable use",
                Style::Inline,
                *pattern,
                &format!("mut {}", binding.name),
            ),
            None => Ok(None),
        },
        _ => Ok(None),
    }
}

/// The label under the primary span, where rustc writes one.
fn primary_label(
    error: &resolve::Error,
    source: &Source,
    primary: Span,
) -> Option<crate::ImmutableString> {
    match error {
        resolve::Error::Syntax { label, .. } | resolve::Error::Macro { label, .. } => {
            Some(label.clone()).filter(|label| !label.is_empty())
        }
        resolve::Error::UnknownMacro {
            name,
            scope: resolve::MacroScope::Later(_),
            ..
        } => Some(format!("consider moving the definition of `{name}` before this call").into()),
        resolve::Error::UnlabeledJumpInWhileCondition { keyword, .. } => {
            Some(format!("unlabeled `{keyword}` in the condition of a `while` loop").into())
        }
        resolve::Error::AsyncMain { .. } => Some(resolve::ASYNC_MAIN.into()),
        resolve::Error::DuplicateImport { name, .. }
        | resolve::Error::Redefined {
            name,
            imported_first: false,
            ..
        } => Some(format!("`{name}` reimported here").into()),
        resolve::Error::Redefined { name, .. } => Some(format!("`{name}` redefined here").into()),
        resolve::Error::StdPath { label, .. } => label.clone(),
        resolve::Error::UnknownTrait { .. } => Some("not found in this scope".into()),
        resolve::Error::UnscopedMethod { owner, .. } => {
            Some(format!("method not found in `{owner}`").into())
        }
        resolve::Error::ImmutableBorrow { .. } => Some("cannot borrow as mutable".into()),
        resolve::Error::Outlives(reports) => Some(reports.first().label().into()),
        resolve::Error::TailTemporary(_) => Some(resolve::tail::Explanation::label().into()),
        resolve::Error::NonExhaustive { witnesses, .. } => resolve::NonExhaustive(witnesses)
            .scrutinee_label()
            .map(Into::into),
        resolve::Error::Refutable {
            witnesses, site, ..
        } => Some(resolve::Refutable { witnesses, site }.label().into()),
        resolve::Error::PatternFields {
            variant,
            expected,
            found,
            ..
        } => Some(
            resolve::PatternFields {
                variant: *variant,
                expected: *expected,
                found: *found,
            }
            .label()
            .into(),
        ),
        resolve::Error::UnboundAlternative { name, .. } => {
            Some(resolve::UnboundAlternative(name).label().into())
        }
        resolve::Error::ArrayPatternLength {
            fixed,
            length,
            rest,
            ..
        } => Some(
            resolve::ArrayLength {
                fixed: *fixed,
                length: *length,
                rest: *rest,
            }
            .label()
            .into(),
        ),
        resolve::Error::PatternMismatch { types, .. } => Some(types.label().into()),
        resolve::Error::SlicePattern { ty, .. } => Some(resolve::SlicePattern(ty).label().into()),
        resolve::Error::RepeatedRest { slice, .. } => {
            Some(resolve::RepeatedRest(*slice).label().into())
        }
        resolve::Error::CannotCompare { lhs, rhs, .. } => {
            Some(format!("no implementation for `{lhs} == {rhs}`").into())
        }
        resolve::Error::ArgumentSignature { .. } => Some("found signature defined here".into()),
        resolve::Error::PrivateItem { item, .. } => Some(format!("private {}", item.noun()).into()),
        resolve::Error::NotInModule { module, .. } => {
            Some(format!("not found in `{}`", written_module(source, primary, module)).into())
        }
        // rustc names the module a qualified type isn't in.
        resolve::Error::UnknownType {
            name, path: false, ..
        } if let Some((module, _)) = name.rsplit_once("::") => Some(
            format!(
                "not found in `{}`",
                written_type_module(source, primary, module)
            )
            .into(),
        ),
        resolve::Error::UnknownVariable { .. }
        | resolve::Error::UnknownFunction { .. }
        | resolve::Error::UnknownType { path: false, .. } => Some("not found in this scope".into()),
        // A missing item's label is at its last segment, apart from the
        // whole import.
        resolve::Error::UnknownImport {
            missing: resolve::Unresolved::Item { segment, .. },
            reference,
            ..
        } if segment != reference => None,
        resolve::Error::UnknownImport { path, missing, .. } => missing.label(path).map(Into::into),
        resolve::Error::UnknownImports { imports } => primary_label(&imports[0], source, primary),
        resolve::Error::UnknownType {
            name, path: true, ..
        } => Some(
            resolve::NotFound::type_named(name, true)
                .undeclared()
                .into(),
        ),
        resolve::Error::OpaqueMismatch {
            expected,
            actual,
            opaque,
            ..
        } => {
            let (expected, actual) = resolve::forced_trim::pair(expected, actual);
            Some(opaque.label(&expected, &actual).into())
        }
        resolve::Error::ArgumentMismatch(mismatch) => {
            Some(mismatch_label(&mismatch.expected, &mismatch.actual).into())
        }
        resolve::Error::LetMismatch(mismatch) => {
            Some(mismatch_label(&mismatch.expected, &mismatch.actual).into())
        }
        resolve::Error::TypeMismatch {
            expected, actual, ..
        }
        | resolve::Error::Unboxed {
            expected, actual, ..
        } => Some(mismatch_label(expected, actual).into()),
        resolve::Error::IfWithoutElse { expected, .. } => Some(
            format!(
                "expected {}, found `()`",
                resolve::Described(&resolve::forced_trim::trimmed(expected))
            )
            .into(),
        ),
        resolve::Error::ReturnWithoutValue { .. } => Some("return type is not `()`".into()),
        resolve::Error::KnownPanic { label, .. } => Some(label.clone()),
        resolve::Error::SelfOutsideImpl { parameter, .. } => {
            Some(resolve::SelfOutside(*parameter).label().into())
        }
        resolve::Error::UnknownField {
            owner,
            pattern,
            hint,
            ..
        } => Some(owner.label(*pattern, hint).into()),
        // rustc's `:` help stands in for the label.
        resolve::Error::WrongKind {
            annotation: Some(_),
            ..
        } => None,
        resolve::Error::WrongKind { expected, .. } => Some(format!("not a {expected}").into()),
        resolve::Error::Unimplemented { label, .. } => Some(label.clone()),
        resolve::Error::UnsharedStatic { ty, .. } => {
            Some(resolve::Unsatisfied(ty, "Sync").to_string().into())
        }
        // At `into`, the program's own type's help at its definition.
        resolve::Error::MissingCapability {
            owner,
            capability,
            declared,
            ..
        } if into_bound(error) => Some(
            match declared {
                Some(_) => "unsatisfied trait bound".to_owned(),
                None => format!("the trait `{capability}` is not implemented for `{owner}`"),
            }
            .into(),
        ),
        // At an argument a bound needs, as the trait's own wording has it.
        // rustc's help at the definition says what a derive doesn't give.
        resolve::Error::MissingCapability {
            owner,
            capability,
            declared,
            ..
        } if bound_place(error).is_some() => Some(
            match capability.as_str() {
                "Display" => "unsatisfied trait bound".to_owned(),
                "PartialEq" => format!("no implementation for `{owner} == {owner}`"),
                _ if declared.is_some() && !resolve::derivable(capability) => {
                    "unsatisfied trait bound".to_owned()
                }
                _ => format!("the trait `{capability}` is not implemented for `{owner}`"),
            }
            .into(),
        ),
        // At the formatted value, as std's `Debug` and `Display` word it.
        resolve::Error::MissingCapability {
            owner, capability, ..
        } if formatting(error).is_some() => Some(
            match capability.as_str() {
                "Debug" => format!(
                    "`{owner}` cannot be formatted using `{{:?}}` because it doesn't implement \
                     `Debug`"
                ),
                "Display" => format!("`{owner}` cannot be formatted with the default formatter"),
                // What the impl the value formats by needed of it.
                _ => format!("the trait `{capability}` is not implemented for `{owner}`"),
            }
            .into(),
        ),
        // At a std method whose `where` clause the type misses, as
        // `LocalKey<Cell<T>>::take`'s `T: Default`.
        resolve::Error::MissingCapability {
            owner,
            capability,
            required_by: Some(resolve::Required { place: None, .. }),
            ..
        } if resolve::derivable(capability) => {
            Some(format!("the trait `{capability}` is not implemented for `{owner}`").into())
        }
        resolve::Error::ImmutableBinding { .. } => {
            Some("cannot assign twice to immutable variable".into())
        }
        resolve::Error::MemberKind { field: true, .. } => Some("field, not a method".into()),
        resolve::Error::NoItem {
            receiver,
            unsatisfied: Some(_),
            ..
        } => Some(
            format!(
                "method cannot be called on `{}` due to unsatisfied trait bounds",
                receiver.found.as_ref().unwrap_or(&receiver.declared)
            )
            .into(),
        ),
        resolve::Error::NoItem {
            receiver, similar, ..
        } => {
            let item = Missing::of(error, source, primary).map_or("method", |missing| missing.item);
            // rustc drops a method's label where it suggests a similar one.
            let found = receiver.found.as_ref()?;
            (item != "method" || similar.is_none())
                .then(|| format!("{item} not found in `{found}`").into())
        }
        resolve::Error::MovedValue {
            previous_iteration: true,
            ..
        } => Some("value moved here, in previous iteration of loop".into()),
        resolve::Error::MovedValue {
            borrowed, partial, ..
        } => Some(
            format!(
                "value {} here after {}move",
                if *borrowed { "borrowed" } else { "used" },
                if *partial { "partial " } else { "" }
            )
            .into(),
        ),
        resolve::Error::Uninitialized {
            name,
            possibly: false,
            ..
        } => Some(format!("`{name}` used here but it isn't initialized").into()),
        resolve::Error::Uninitialized { name, .. } => {
            Some(format!("`{name}` used here but it is possibly-uninitialized").into())
        }
        // rustc's E0609, at the field.
        resolve::Error::NoField { .. } => Some("unknown field".into()),
        resolve::Error::UnknownMember { member, .. }
            if matches!(
                member_kind(source, primary, &crate::tokenizer::raw_names(member)),
                Some(Member::Field)
            ) =>
        {
            Some("unknown field".into())
        }
        _ => None,
    }
}

/// rustc's E0308 label for `expected` and `actual`, which names each type
/// forced trimmed (`forced_trim::pair`): "expected `()`, found `Range<i32>`".
fn mismatch_label(expected: &str, actual: &str) -> String {
    let (expected, actual) = resolve::forced_trim::pair(expected, actual);
    format!(
        "expected {}, found {}",
        resolve::Described(&expected),
        resolve::Described(&actual)
    )
}

pub(crate) fn resolution_builder(error: &resolve::Error) -> Builder {
    // A member used as the other kind, which rustc reports apart.
    match error {
        resolve::Error::MemberKind {
            owner,
            member,
            field: true,
            ..
        } => {
            return Report::error(
                code::RESOLVE_NO_METHOD,
                format!(
                    "no method named `{member}` found for `{}` in the current scope",
                    short(owner)
                ),
            );
        }
        resolve::Error::MemberKind {
            owner,
            member,
            field: false,
            ..
        } => {
            return Report::error(
                code::RESOLVE_METHOD_VALUE,
                format!(
                    "attempted to take value of method `{member}` on type `{}`",
                    short(owner)
                ),
            );
        }
        _ => {}
    }
    let stable_code = match error.category() {
        resolve::Category::DuplicateItem => code::RESOLVE_DUPLICATE_ITEM,
        resolve::Category::DuplicateImport => code::RESOLVE_DUPLICATE_IMPORT,
        resolve::Category::Redefined => code::RESOLVE_REDEFINED,
        resolve::Category::UnknownType => match error {
            resolve::Error::UnknownType { path: true, .. } => code::RESOLVE_FAILED_PATH,
            resolve::Error::UnknownType { name, .. } if name.as_str() == "Self" => {
                code::RESOLVE_SELF_OUTSIDE
            }
            _ => code::RESOLVE_UNKNOWN_TYPE,
        },
        resolve::Category::UnknownImport => code::RESOLVE_UNKNOWN_IMPORT,
        resolve::Category::InvalidImport => code::RESOLVE_INVALID_IMPORT,
        resolve::Category::InvalidTypeArguments => code::RESOLVE_TYPE_ARGUMENTS,
        resolve::Category::LoweringUnavailable => code::RESOLVE_LOWERING,
        resolve::Category::InvalidDerive => code::RESOLVE_DERIVE,
        resolve::Category::DuplicateMember => match error {
            resolve::Error::DuplicateMember { owner, .. } if owner.is_empty() => {
                code::RESOLVE_DUPLICATE_GENERIC
            }
            _ => code::RESOLVE_DUPLICATE_MEMBER,
        },
        resolve::Category::UnknownMember => match error {
            resolve::Error::UnknownField {
                owner,
                field,
                pattern,
                ..
            } => code::std_path(owner.missing(field, *pattern).0),
            resolve::Error::NoField { .. } => code::RESOLVE_NO_FIELD,
            _ => code::RESOLVE_UNKNOWN_MEMBER,
        },
        resolve::Category::NotInModule => code::RESOLVE_NOT_IN_MODULE,
        resolve::Category::UnknownFunction => code::RESOLVE_UNKNOWN_FUNCTION,
        resolve::Category::UnknownVariable => code::RESOLVE_UNKNOWN_VARIABLE,
        resolve::Category::UnknownMacro => code::RESOLVE_UNKNOWN_MACRO,
        resolve::Category::WrongKind => code::RESOLVE_WRONG_KIND,
        resolve::Category::Unimplemented => code::RESOLVE_CAPABILITY,
        resolve::Category::MovedValue => code::RESOLVE_MOVED_VALUE,
        resolve::Category::BorrowConflict => match error {
            resolve::Error::BorrowConflict { code, .. } => code::borrow(code),
            resolve::Error::Outlives(reports) => code::borrow(reports.first().code()),
            resolve::Error::TailTemporary(_) => code::borrow("E0597"),
            resolve::Error::ImmutableBorrow { .. } => code::BORROW_NOT_MUTABLE,
            _ => unreachable!("a borrow conflict's category"),
        },
        resolve::Category::InvalidConstruction => code::RESOLVE_CONSTRUCTION,
        resolve::Category::TypeMismatch => code::RESOLVE_TYPE_MISMATCH,
        resolve::Category::IfWithoutElse => code::RESOLVE_IF_WITHOUT_ELSE,
        resolve::Category::ReturnWithoutValue => code::RESOLVE_RETURN_UNIT,
        resolve::Category::ImmutableBinding => code::RESOLVE_IMMUTABLE_BINDING,
        resolve::Category::InvalidImplOwner => code::RESOLVE_IMPL_OWNER,
        resolve::Category::DuplicateMethod => code::RESOLVE_DUPLICATE_METHOD,
        resolve::Category::InvalidMethodCall => code::RESOLVE_METHOD_CALL,
        resolve::Category::InvalidHostOperation => code::RESOLVE_HOST_OPERATION,
        resolve::Category::UnusedValue => code::RESOLVE_UNUSED_VALUE,
        resolve::Category::SelfOutsideImpl => match error {
            resolve::Error::SelfOutsideImpl {
                parameter: true, ..
            } => code::RESOLVE_SELF_PARAMETER,
            _ => code::RESOLVE_SELF,
        },
        resolve::Category::ImmutableReceiver => code::RESOLVE_RECEIVER_MUTATION,
        resolve::Category::InvalidMethodSignature => code::RESOLVE_METHOD_SIGNATURE,
        resolve::Category::MissingCapability => code::RESOLVE_CAPABILITY,
        resolve::Category::InvalidMatch => match error {
            resolve::Error::ArrayPatternLength { rest: false, .. } => code::RESOLVE_ARRAY_LENGTH,
            resolve::Error::ArrayPatternLength { rest: true, .. } => {
                code::RESOLVE_ARRAY_LEAST_LENGTH
            }
            resolve::Error::SlicePattern { .. } => code::RESOLVE_SLICE_PATTERN,
            _ => code::RESOLVE_MATCH,
        },
        resolve::Category::NonExhaustive => code::RESOLVE_NON_EXHAUSTIVE,
        resolve::Category::Refutable => code::RESOLVE_REFUTABLE,
        resolve::Category::PatternFields => code::RESOLVE_PATTERN_FIELDS,
        resolve::Category::UnboundAlternative => code::RESOLVE_UNBOUND_ALTERNATIVE,
        resolve::Category::UnsupportedNominalSyntax => code::RESOLVE_UNSUPPORTED_SYNTAX,
        resolve::Category::Syntax => code::PARSE_SYNTAX,
        resolve::Category::UnlabeledJumpInWhileCondition => code::RESOLVE_JUMP_IN_WHILE_CONDITION,
        resolve::Category::AsyncMain => code::RESOLVE_ASYNC_MAIN,
        resolve::Category::UnscopedWrite | resolve::Category::UnscopedMethod => {
            code::RESOLVE_NO_METHOD
        }
        resolve::Category::InvalidAssignee => match error {
            resolve::Error::InvalidAssignee { compound: true, .. } => {
                code::RESOLVE_INVALID_COMPOUND_ASSIGNEE
            }
            _ => code::RESOLVE_INVALID_ASSIGNEE,
        },
        resolve::Category::StdPath => match error {
            resolve::Error::StdPath { code, .. } => code::std_path(code),
            resolve::Error::UnknownTrait { .. } => code::RESOLVE_UNKNOWN_TRAIT,
            _ => unreachable!("a std path's category"),
        },
        resolve::Category::NotYet => code::RESOLVE_NOT_YET,
        resolve::Category::TypeAnnotationsNeeded => code::RESOLVE_TYPE_ANNOTATIONS,
        resolve::Category::CannotCompare => code::RESOLVE_CANNOT_COMPARE,
        resolve::Category::BinaryOperation => match error {
            resolve::Error::BinaryOperation { operation, .. } => code::std_path(operation.code()),
            _ => unreachable!("a binary operation's category"),
        },
        resolve::Category::ArgumentSignature => code::RESOLVE_ARGUMENT_SIGNATURE,
        resolve::Category::ArgumentCount => match error {
            resolve::Error::ArgumentCount {
                callee: resolve::Callee::Closure,
                ..
            } => code::RESOLVE_CLOSURE_ARGUMENT_COUNT,
            _ => code::RESOLVE_ARGUMENT_COUNT,
        },
        resolve::Category::OverflowingLiteral => code::RESOLVE_OVERFLOWING_LITERAL,
        resolve::Category::KnownPanic => code::RESOLVE_KNOWN_PANIC,
        resolve::Category::Uninitialized => code::RESOLVE_UNINITIALIZED,
        resolve::Category::LocalTypeNeeded => match error {
            resolve::Error::LocalTypeNeeded { code, .. } => code::type_needed(code),
            _ => unreachable!("a needed type's category"),
        },
        resolve::Category::PrivateItem => match error {
            resolve::Error::PrivateItem { item, .. } => code::private(*item),
            _ => unreachable!("a private item's category"),
        },
    };
    // Names Rawr keeps under another spelling read as Rust's.
    let message = resolution_message(error);
    let builder = Report::error(
        stable_code,
        crate::tokenizer::raw_names(&message).into_owned(),
    );
    match error {
        resolve::Error::Syntax {
            help: Some(help), ..
        } => builder.help(help.clone()),
        resolve::Error::Macro { note, help, .. } => {
            let builder = match note {
                Some(note) => builder.note(note.clone()),
                None => builder,
            };
            match help {
                Some(help) => builder.help(help.clone()),
                None => builder,
            }
        }
        resolve::Error::TailTemporary(_) => builder.note(resolve::tail::Explanation::note()),
        resolve::Error::Outlives(reports) => {
            let builder = match reports.first().help() {
                Some(help) => builder.help(help),
                None => builder,
            };
            match reports.first().variance() {
                Some(variance) => variance
                    .notes()
                    .into_iter()
                    .fold(builder, |builder, note| builder.note(note))
                    .closing_help(resolve::outlives::Variance::HELP),
                None => builder,
            }
        }
        resolve::Error::DuplicateItem { .. }
        | resolve::Error::DuplicateMember { .. }
        | resolve::Error::DuplicateMethod { .. } => {
            builder.help("rename or remove one of the duplicate declarations")
        }
        resolve::Error::DuplicateImport {
            name, namespace, ..
        }
        | resolve::Error::Redefined {
            name, namespace, ..
        } => builder.note(format!(
            "`{name}` must be defined only once in the {namespace} namespace of this module"
        )),
        // rustc's help where a path starts at no crate or module in scope.
        resolve::Error::UnknownType {
            name, path: true, ..
        } if matches!(
            resolve::NotFound::type_named(name, true),
            resolve::NotFound::Module(_)
        ) =>
        {
            builder.help(unlinked_crate_help(name))
        }
        resolve::Error::UnknownImport {
            path,
            missing: resolve::Unresolved::Unlinked,
            ..
        } => builder.help(unlinked_crate_help(path)),
        resolve::Error::StdPath {
            code,
            note: Some(note),
            ..
        } if *code != "E0364" => builder.note(note.clone()),
        resolve::Error::UnknownField { hint, .. } if let Some(note) = hint.note() => {
            builder.note(note)
        }
        resolve::Error::NoField {
            field, available, ..
        } if let Some(note) = resolve::available_fields(field, available) => builder.note(note),
        // After the enum's note, when it has one (`sections`).
        // Each `#[non_exhaustive]` enum the first witness's `_` stands for
        // follows the type, as rustc notes it.
        resolve::Error::NonExhaustive {
            ty,
            uncovered: None,
            sealed,
            uninhabited_target,
            ..
        } => {
            let builder = sealed.iter().fold(
                builder.note(format!("the matched value is of type `{ty}`")),
                |builder, name| {
                    builder.note(format!(
                        "`{name}` is marked as non-exhaustive, so a wildcard `_` is necessary \
                         to match exhaustively"
                    ))
                },
            );
            if *uninhabited_target {
                builder.note(resolve::INHABITED_REFERENCES)
            } else {
                builder
            }
        }
        // The matched type follows the type's note, when it has one
        // (`sections`).
        resolve::Error::Refutable {
            witnesses,
            ty,
            site,
            uncovered,
            ..
        } => {
            let refutable = resolve::Refutable { witnesses, site };
            let builder = refutable
                .notes()
                .iter()
                .fold(builder, |builder, note| builder.note(*note));
            if uncovered.is_some() {
                builder
            } else {
                builder.note(format!("the matched value is of type `{ty}`"))
            }
        }
        resolve::Error::PatternFields {
            help: Some(help), ..
        } => builder.help(help.clone()),
        resolve::Error::LetMismatch(mismatch) if let Some(note) = mismatch.note() => {
            builder.note(note)
        }
        resolve::Error::PatternMismatch { types, .. } => match types.note() {
            Some(note) => builder.note(note),
            None => builder,
        },

        resolve::Error::Unboxed {
            help: Some(resolve::Boxing::New),
            ..
        } => builder.note(resolve::Boxing::HEAP_NOTE),
        resolve::Error::UnscopedWrite { .. } => {
            builder.note("must implement `io::Write`, `fmt::Write`, or have a `write_fmt` method")
        }
        resolve::Error::UnscopedMethod { .. } => {
            builder.help("items from traits can only be used if the trait is in scope")
        }

        resolve::Error::UnknownMacro {
            scope: resolve::MacroScope::Elsewhere,
            ..
        } => builder.help("have you added the `#[macro_use]` on the module/import?"),
        resolve::Error::IfWithoutElse { .. } => builder
            .note("`if` expressions without `else` evaluate to `()`")
            .help("consider adding an `else` block that evaluates to the expected type"),
        resolve::Error::SelfOutsideImpl {
            parameter: true, ..
        } => builder.note("associated functions are those in `impl` or `trait` definitions"),
        resolve::Error::Unimplemented {
            help: Some(help), ..
        } => builder.help(help.clone()),
        resolve::Error::UnsupportedNominalSyntax { construct, .. } => match construct.help() {
            Some(help) => builder.help(help),
            None => builder,
        },
        // The notes on types that hold it with a site are sections.
        resolve::Error::UnsharedStatic {
            ty,
            within,
            note,
            appears,
            ..
        } => {
            let builder = builder.help(match within {
                Some(within) => {
                    format!("within `{within}`, the trait `Sync` is not implemented for `{ty}`")
                }
                None => format!("the trait `Sync` is not implemented for `{ty}`"),
            });
            let builder = note
                .iter()
                .fold(builder, |builder, note| builder.note(note.clone()));
            let builder = appears
                .iter()
                .map_while(|(holder, site)| site.is_none().then(|| appears_within(holder)))
                .fold(builder, Builder::note);
            if appears.iter().any(|(_, site)| site.is_some()) {
                builder
            } else {
                builder.note(SHARED_STATIC)
            }
        }
        resolve::Error::MovedValue {
            cause: Some(cause), ..
        } => match &cause.moved {
            resolve::MovedPlace::Part(part) => builder.note(format!(
                "partial move occurs because `{part}` has type `{}`, which does not \
                     implement the `Copy` trait",
                cause.ty
            )),
            resolve::MovedPlace::Local(_) => builder,
        },
        resolve::Error::MissingCapability {
            owner,
            capability,
            derive,
            declared,
            required_by,
            chain,
            ..
        } => {
            // A type the program declares in this file shows the derive as
            // a suggestion there, and a bound's `Display` help at its
            // definition.
            let builder = match capability.as_str() {
                "Display" if declared.is_some() => builder,
                "Display" => {
                    let builder = builder.help(format!(
                        "the trait `std::fmt::Display` is not implemented for `{owner}`"
                    ));
                    match formatting(error) {
                        Some(_) => builder.note(DEBUG_INSTEAD),
                        None => builder,
                    }
                }
                "Debug" if formatting(error).is_some() => builder.help(format!(
                    "the trait `Debug` is not implemented for `{owner}`"
                )),
                "PartialEq" => builder.help(format!(
                    "the trait `PartialEq` is not implemented for `{owner}`"
                )),
                "Sized" => builder.help(format!(
                    "the trait `Sized` is not implemented for `{owner}`"
                )),
                "Send" | "Sync" => match auto_within(chain.requirements(), capability) {
                    AutoWithin::Closure => builder,
                    AutoWithin::Type(Some(holder)) => builder.help(format!(
                        "within `{holder}`, the trait `{capability}` is not implemented for \
                         `{owner}`"
                    )),
                    AutoWithin::Type(None) => builder.help(format!(
                        "the trait `{capability}` is not implemented for `{owner}`"
                    )),
                },
                _ => builder,
            };
            // The similarly named trait, after the help at the definition
            // when there is one (`sections`).
            let builder = match similar_trait(error, owner, capability) {
                Some(note) if declared.is_none() => builder.note(note),
                _ => builder,
            };
            // `Debug`'s own note for a type the program declares.
            let builder = if capability == "Debug" && *derive {
                builder.note(format!(
                    "add `#[derive(Debug)]` to `{owner}` or manually `impl Debug for {owner}`"
                ))
            } else {
                builder
            };
            // A std target's `From` impls, which rustc lists for an `into`
            // none of them takes.
            let builder = match into_bound(error) && declared.is_none() && !*derive {
                true => match super::implemented::help(owner, "core::convert::From") {
                    Some(help) => builder.help(help),
                    None => builder,
                },
                false => builder,
            };
            // An `into`'s requirement follows the help at the definition
            // (`sections`) when there is one.
            let builder = if into_bound(error) && declared.is_some() {
                builder
            } else {
                super::requirement::lines(chain.requirements())
                    .into_iter()
                    .fold(builder, Builder::note)
            };
            let builder = match required_by {
                Some(resolve::Required { item, place: None }) => {
                    builder.note(format!("required by a bound in `{item}`"))
                }
                _ => builder,
            };
            if *derive && resolve::derivable(capability) && declared.is_none() {
                builder.help(format!(
                    "consider annotating `{owner}` with `#[derive({capability})]`"
                ))
            } else {
                builder
            }
        }
        resolve::Error::CannotCompare {
            lhs, rhs, required, ..
        } => {
            let builder = builder.help(format!(
                "the trait `PartialEq<{rhs}>` is not implemented for `{lhs}`"
            ));
            match required {
                Some((lhs, rhs)) => builder.note(format!(
                    "required for `{lhs}` to implement `PartialEq<{rhs}>`"
                )),
                None => builder,
            }
        }
        resolve::Error::ArgumentSignature {
            closure,
            expected,
            found,
            ..
        } => {
            let kind = resolve::ArgumentSignature(*closure).kind();
            builder.note(format!(
                "expected {kind} signature `{expected}`\n   found {kind} signature `{found}`"
            ))
        }
        resolve::Error::LocalTypeNeeded {
            note: Some(note), ..
        } => builder.note(note.clone()),
        resolve::Error::KnownPanic { lint, .. } => {
            builder.note(format!("`#[deny({})]` on by default", lint.name()))
        }
        resolve::Error::OverflowingLiteral { note, help, .. } => {
            let builder = match help {
                Some(help) => builder.help(help.clone()),
                None => builder,
            };
            builder
                .note(note.clone())
                .note("`#[deny(overflowing_literals)]` on by default")
        }
        resolve::Error::ArgumentCount {
            expected,
            found,
            arguments: None,
            ..
        } => builder.help(match (found < expected, expected.abs_diff(*found)) {
            (true, 1) => "provide the argument",
            (true, _) => "provide the arguments",
            (false, 1) => "remove the extra argument",
            (false, _) => "remove the extra arguments",
        }),
        _ => builder,
    }
}

fn attach(
    mut builder: Builder,
    source: Source,
    primary: Span,
    secondary: Option<Span>,
    secondary_message: Option<&str>,
) -> Result<Report, Error> {
    builder = builder.source(source.clone());
    if !primary.is_none() {
        builder = builder.primary(source.clone(), primary, None)?;
    }
    if let Some(secondary) = secondary.filter(|span| !span.is_none()) {
        builder = builder.secondary(source, secondary, secondary_message.map(Into::into))?;
    }
    Ok(builder.finish())
}

fn finish_with_source(builder: Builder, source: Option<Source>) -> Report {
    match source {
        Some(source) => builder.source(source).finish(),
        None => builder.finish(),
    }
}

fn evaluation_leaf<'a>(error: &'a EvalAltResult, notes: &mut Vec<String>) -> &'a EvalAltResult {
    match error {
        EvalAltResult::ErrorInFunctionCall(function, source, inner, ..) => {
            let leaf = evaluation_leaf(inner, notes);
            let mut note = format!(
                "in call to function `{}`",
                crate::naming::function_display_name(function)
            );
            if !source.is_empty() {
                note.push_str(&format!(" from `{source}`"));
            }
            notes.push(note);
            leaf
        }
        EvalAltResult::ErrorInModule(module, inner, ..) => {
            let leaf = evaluation_leaf(inner, notes);
            if module.is_empty() {
                notes.push("in module".into());
            } else {
                notes.push(format!("in module `{module}`"));
            }
            leaf
        }
        leaf => leaf,
    }
}

fn evaluation_builder(error: &EvalAltResult) -> Builder {
    let mut notes = Vec::new();
    let leaf = evaluation_leaf(error, &mut notes);
    let stable_code = match leaf {
        EvalAltResult::ErrorRuntime(..) => code::RUNTIME_THROW,
        _ => code::RUNTIME_EVALUATION,
    };
    notes.into_iter().fold(
        Report::error(stable_code, evaluation_message(leaf)),
        Builder::note,
    )
}

fn evaluation_message(error: &EvalAltResult) -> String {
    match error {
        EvalAltResult::ErrorRuntime(value, ..) if value.is_unit() => "runtime error".into(),
        EvalAltResult::ErrorRuntime(value, ..) => format!("runtime error: {value}"),
        EvalAltResult::ErrorParsing(error, ..) => format!("syntax error: {error}"),
        // Rust's wording for an index past the end.
        EvalAltResult::ErrorArrayBounds(len, index, ..) if *index >= 0 => {
            format!("index out of bounds: the len is {len} but the index is {index}")
        }
        _ => error.to_string(),
    }
}

/// rustc's help for a path whose first segment, `name`, names no crate or
/// module in scope.
fn unlinked_crate_help(name: &str) -> String {
    format!(
        "if you wanted to use a crate named `{name}`, use `cargo add {name}` to add it to your \
         `Cargo.toml`"
    )
}

fn resolution_message(error: &resolve::Error) -> String {
    match error {
        resolve::Error::DuplicateItem { name, .. } => format!("duplicate item `{name}`"),
        resolve::Error::DuplicateImport { name, .. } | resolve::Error::Redefined { name, .. } => {
            format!("the name `{name}` is defined multiple times")
        }
        resolve::Error::UnknownType { name, path, .. } => {
            resolve::NotFound::type_named(name, *path).to_string()
        }
        resolve::Error::UnknownImport { .. } | resolve::Error::UnknownImports { .. } => error
            .unresolved_import_message()
            .expect("an unresolved import has rustc's message"),
        resolve::Error::InvalidImport { path, reason, .. } => {
            format!("invalid import `{path}`: {reason}")
        }
        resolve::Error::InvalidTypeArguments {
            ty,
            expected,
            actual,
            ..
        } => format!("invalid type arguments for `{ty}`: expected {expected}, found {actual}"),
        resolve::Error::LoweringUnavailable { item, .. } => {
            format!("item body for `{item}` cannot be lowered yet")
        }
        resolve::Error::InvalidDerive {
            owner,
            capability,
            reason,
            ..
        } => format!("cannot derive `{capability}` for `{owner}`: {reason}"),
        resolve::Error::ExpansionRequired { owner, .. } => {
            format!("the derives on `{owner}` have not been expanded")
        }
        resolve::Error::MacroExpansionRequired { path, .. } => {
            format!("the call of `{path}!` has not been expanded")
        }
        resolve::Error::DuplicateMember { owner, member, .. } if owner.is_empty() => {
            format!("the name `{member}` is already used for a generic parameter")
        }
        resolve::Error::DuplicateMember { owner, member, .. } => {
            format!("duplicate member `{owner}::{member}`")
        }
        resolve::Error::UnknownMember { owner, member, .. }
        | resolve::Error::NoItem { owner, member, .. } => {
            format!("unknown member `{owner}::{member}`")
        }
        resolve::Error::NoField { owner, field, .. } => resolve::no_field(owner, field),
        resolve::Error::NotInModule { module, item, .. } => {
            format!("cannot find `{item}` in module `{module}`")
        }
        resolve::Error::PrivateItem { item, name, .. } => {
            format!("{} `{name}` is private", item.noun())
        }
        resolve::Error::MemberKind { owner, member, .. } => {
            format!("member `{owner}::{member}` used as the other kind")
        }
        resolve::Error::UnknownFunction { name, .. } => {
            resolve::NotFound::Function(name).to_string()
        }
        resolve::Error::UnknownVariable { name, .. } => resolve::NotFound::Value(name).to_string(),
        resolve::Error::UnknownMacro { name, .. } => resolve::NotFound::Macro(name).to_string(),
        resolve::Error::WrongKind {
            expected,
            found,
            name,
            ..
        } => format!("expected {expected}, found {found} `{name}`"),
        resolve::Error::Unimplemented { message, .. } => message.to_string(),
        resolve::Error::UnsharedStatic { ty, .. } => resolve::Unsatisfied(ty, "Sync").to_string(),
        resolve::Error::MovedValue {
            name,
            borrowed,
            partial,
            ..
        } => format!(
            "{} of {}moved value: `{name}`",
            if *borrowed { "borrow" } else { "use" },
            if *partial { "partially " } else { "" }
        ),
        resolve::Error::BorrowConflict { message, .. }
        | resolve::Error::ImmutableBorrow { message, .. } => message.to_string(),
        resolve::Error::Outlives(reports) => reports.first().message(),
        resolve::Error::TailTemporary(explanation) => explanation.message().to_owned(),
        resolve::Error::InvalidConstruction { owner, reason, .. } => {
            format!("invalid construction of `{owner}`: {reason}")
        }
        resolve::Error::TypeMismatch { .. }
        | resolve::Error::ArgumentMismatch(_)
        | resolve::Error::LetMismatch(_)
        | resolve::Error::OpaqueMismatch { .. }
        | resolve::Error::Unboxed { .. } => "mismatched types".into(),
        resolve::Error::IfWithoutElse { .. } => resolve::IF_WITHOUT_ELSE.into(),
        resolve::Error::ReturnWithoutValue { .. } => resolve::RETURN_WITHOUT_VALUE.into(),
        resolve::Error::ImmutableBinding { binding, .. } => {
            resolve::AssignTwice(binding).to_string()
        }
        resolve::Error::InvalidImplOwner { owner, .. } => {
            format!("cannot define inherent methods for `{owner}`")
        }
        resolve::Error::DuplicateMethod { owner, method, .. } => {
            format!("duplicate method `{owner}::{method}`")
        }
        resolve::Error::InvalidMethodCall {
            owner,
            method,
            reason,
            ..
        } => format!(
            "invalid call to `{}`: {reason}",
            resolve::Qualified(owner, method)
        ),
        resolve::Error::InvalidHostOperation { item, reason, .. } => {
            format!("cannot use `{item}` here: {reason}")
        }
        resolve::Error::ImportedApplicationRequired { item, .. } => {
            format!("`{item}` needs a proof of which imported method applies in its scope")
        }
        resolve::Error::UnusedValue { value, .. } => {
            format!("unused `{value}` must be returned, bound, or explicitly consumed")
        }
        resolve::Error::SelfOutsideImpl { parameter, .. } => {
            resolve::SelfOutside(*parameter).to_string()
        }
        resolve::Error::ImmutableReceiver { owner, .. } => {
            format!("cannot mutate `{owner}` through shared receiver `&self`")
        }
        resolve::Error::InvalidMethodSignature {
            owner,
            method,
            reason,
            ..
        } => format!(
            "invalid signature for `{}`: {reason}",
            resolve::Qualified(owner, method)
        ),
        resolve::Error::MissingCapability {
            owner, capability, ..
        } => resolve::Unsatisfied(owner, capability).to_string(),
        resolve::Error::InvalidMatch { owner, reason, .. } => {
            format!("invalid match for `{owner}`: {reason}")
        }
        resolve::Error::UnsupportedNominalSyntax { construct, .. } => {
            construct.message().to_owned()
        }
        resolve::Error::Syntax { message, .. } | resolve::Error::Macro { message, .. } => {
            message.to_string()
        }
        resolve::Error::UnlabeledJumpInWhileCondition { .. } => {
            "`break` or `continue` with no label in the condition of a `while` loop".to_string()
        }
        resolve::Error::AsyncMain { .. } => resolve::ASYNC_MAIN.to_string(),
        resolve::Error::UnscopedWrite { owner, .. } => format!("cannot write into `{owner}`"),
        resolve::Error::UnscopedMethod {
            kind,
            owner,
            member,
            ..
        } => resolve::unscoped_method(kind, owner, member),
        resolve::Error::InvalidAssignee { .. } => resolve::INVALID_ASSIGNEE.to_string(),
        resolve::Error::StdPath { message, .. } => message.to_string(),
        resolve::Error::UnknownField {
            owner,
            field,
            pattern,
            ..
        } => owner.missing(field, *pattern).1,
        resolve::Error::UnknownTrait { name, .. } => {
            format!("cannot find trait `{name}` in this scope")
        }
        resolve::Error::NonExhaustive { witnesses, ty, .. } => {
            resolve::NonExhaustive(witnesses).message(ty)
        }
        resolve::Error::Refutable {
            witnesses, site, ..
        } => resolve::Refutable { witnesses, site }.to_string(),
        resolve::Error::PatternFields {
            variant,
            expected,
            found,
            ..
        } => resolve::PatternFields {
            variant: *variant,
            expected: *expected,
            found: *found,
        }
        .to_string(),
        resolve::Error::UnboundAlternative { name, .. } => {
            resolve::UnboundAlternative(name).to_string()
        }
        resolve::Error::ArrayPatternLength {
            fixed,
            length,
            rest,
            ..
        } => resolve::ArrayLength {
            fixed: *fixed,
            length: *length,
            rest: *rest,
        }
        .to_string(),
        resolve::Error::PatternMismatch { .. } => "mismatched types".to_string(),
        resolve::Error::SlicePattern { ty, .. } => resolve::SlicePattern(ty).to_string(),
        resolve::Error::RepeatedRest { slice, .. } => resolve::RepeatedRest(*slice).to_string(),
        resolve::Error::NotYet { path, .. } => format!("rawr doesn't run `{path}` yet"),
        resolve::Error::TypeAnnotationsNeeded { parameter, .. } => {
            format!("type annotations needed: cannot infer the type of the type parameter `{parameter}`")
        }
        resolve::Error::ArgumentCount {
            callee,
            expected,
            found,
            ..
        } => resolve::ArgumentCount {
            callee: *callee,
            expected: *expected,
            found: *found,
        }
        .to_string(),
        resolve::Error::CannotCompare { lhs, rhs, .. } => {
            resolve::CannotCompare(lhs, rhs).to_string()
        }
        resolve::Error::BinaryOperation { operation, .. } => operation.message.to_string(),
        resolve::Error::ArgumentSignature { closure, .. } => {
            resolve::ArgumentSignature(*closure).to_string()
        }
        resolve::Error::OverflowingLiteral { ty, .. } => {
            format!("literal out of range for `{ty}`")
        }
        resolve::Error::KnownPanic { lint, .. } => lint.message().to_string(),
        resolve::Error::Uninitialized { name, possibly, .. } => resolve::Uninitialized {
            name,
            possibly: *possibly,
        }
        .to_string(),
        resolve::Error::LocalTypeNeeded { ty, .. } => {
            resolve::TypeNeeded(ty.as_deref()).to_string()
        }
    }
}

fn deepest_position(error: &EvalAltResult) -> crate::Position {
    match error {
        EvalAltResult::ErrorInFunctionCall(.., inner, outer)
        | EvalAltResult::ErrorInModule(.., inner, outer) => deepest_position(inner).or_else(*outer),
        leaf => leaf.position(),
    }
}

#[cfg(test)]
mod tests {
    use super::Report;
    use crate::diagnostic::{code, Source};
    use crate::{resolve, ParseError, ParseErrorType, Position, Span};

    /// A slice or a borrow of an imported type keeps its brackets and its
    /// `&` around the type's last segment (#2064).
    #[test]
    fn a_missing_members_owner_keeps_its_slice_brackets() {
        assert_eq!(super::short("&[styling::Theme]"), "&[Theme]");
        assert_eq!(super::short("[iced::Theme]"), "[Theme]");
        assert_eq!(super::short("iced::Theme"), "Theme");
        assert_eq!(super::short("(a::B, c::D)"), "(B, D)");
    }

    #[test]
    fn translated_resolution_uses_only_proven_primary_evidence() {
        let generated_declaration = Span::new(Position::new(91, 3), Position::new(91, 9));
        let generated_previous = Span::new(Position::new(12, 3), Position::new(12, 9));
        let error = ParseError(
            Box::new(ParseErrorType::Resolution(resolve::Error::DuplicateItem {
                name: "view".into(),
                declaration: generated_declaration,
                previous_declaration: generated_previous,
            })),
            generated_declaration.start(),
            Default::default(),
        );
        let translated = Span::new(Position::new(2, 8), Position::new(2, 12));
        let source = Source::new("src/lib.rs", "fn one() {}\nfn view() {}\n")
            .expect("test source has a stable identity");

        let report = Report::from_parse_at(source, &error, translated)
            .expect("translated primary evidence belongs to the source");

        assert_eq!(report.code(), code::RESOLVE_DUPLICATE_ITEM);
        assert_eq!(report.message(), "duplicate item `view`");
        assert_eq!(
            report.help(),
            Some("rename or remove one of the duplicate declarations")
        );
        assert_eq!(report.labels().len(), 1);
        assert_eq!(report.labels()[0].span(), translated);
    }

    /// A type path through a module a `use` binds misses at the module's
    /// own path, which rawr demands; the report writes the module as the
    /// source does, as rustc's E0425 does, whether the error spans the
    /// whole path or its last segment (#694, #1202).
    #[test]
    fn a_type_missing_from_a_used_module_names_the_module_as_written() {
        let text = "use model::extension;\n\
                    fn f(update: extension::registry::Gone) {\n    \
                    let names: extension::registry::Missing = g();\n}\n";
        let source = Source::new("src/home.rs", text).expect("test source has a stable identity");
        for (span, item) in [
            (
                Span::new(Position::new(2, 35), Position::new(2, 39)),
                "Gone",
            ),
            (
                Span::new(Position::new(3, 16), Position::new(3, 44)),
                "Missing",
            ),
        ] {
            let error = ParseError(
                Box::new(ParseErrorType::Resolution(resolve::Error::UnknownType {
                    name: format!("model::extension::registry::{item}").into(),
                    reference: span,
                    path: false,
                    imports: Box::default(),
                })),
                span.start(),
                Default::default(),
            );
            let report = Report::from_parse_at(source.clone(), &error, span)
                .expect("the error's span belongs to the source");
            assert_eq!(
                report.message(),
                format!("cannot find type `{item}` in module `extension::registry`")
            );
            assert_eq!(
                report.labels()[0].message(),
                Some("not found in `extension::registry`")
            );
        }
    }

    /// A construct rawr doesn't run says so on rustc's `error:` line, and
    /// how to write it so it runs on a `help:` line of its own; a token the
    /// lowering doesn't read where it stands says what it reads (#1112).
    #[test]
    fn an_unsupported_constructs_hint_is_its_help_line() {
        let source = Source::new(
            "src/main.rs",
            "fn main() {\n    static mut N: i32 = 0;\n}\n",
        )
        .expect("test source has a stable identity");
        let at = Span::new(Position::new(2, 12), Position::new(2, 15));
        let report = |construct: resolve::Unsupported| {
            let error = ParseError(
                Box::new(ParseErrorType::Resolution(
                    resolve::Error::UnsupportedNominalSyntax {
                        construct,
                        source: at,
                    },
                )),
                at.start(),
                Default::default(),
            );
            crate::diagnostic::render(
                &Report::from_parse(source.clone(), &error)
                    .expect("the error's span belongs to the source"),
            )
        };
        let hinted = report(
            resolve::Unsupported::construct("a `static mut`")
                .with_help("keep the value in your state"),
        );
        assert!(
            hinted.starts_with("error: a `static mut` is not supported\n"),
            "{hinted}"
        );
        assert!(
            hinted.ends_with("  = help: keep the value in your state\n"),
            "{hinted}"
        );
        let token = report(resolve::Unsupported::token(
            "':' after a static's name",
            "mut",
        ));
        assert!(
            token.starts_with("error: `mut` is not supported here\n"),
            "{token}"
        );
        assert!(
            token.ends_with("  = help: rawr expects ':' after a static's name here\n"),
            "{token}"
        );
    }

    #[test]
    fn unmapped_generated_error_retains_context_without_a_fabricated_label() {
        let error = ParseError(
            Box::new(ParseErrorType::UnexpectedEOF),
            Position::new(9, 4),
            Default::default(),
        );
        let report =
            Report::from_parse_unpositioned(&error, "generated diagnostic has no origin proof");

        assert_eq!(report.code(), code::PARSE_SYNTAX);
        assert!(report.labels().is_empty());
        assert!(report.sources().is_empty());
        assert_eq!(
            report.notes().collect::<Vec<_>>(),
            vec!["generated diagnostic has no origin proof"]
        );
    }

    /// A missing trait reads as rustc's E0277, and suggests `#[derive]`
    /// only for a derivable trait on the program's own type (#718).
    #[test]
    fn a_missing_trait_reads_as_rustcs_unsatisfied_bound() {
        let source = Source::new(
            "src/main.rs",
            "fn main() { let x: Point = \"\".parse(); }\n",
        )
        .expect("test source has a stable identity");
        let at = Span::new(Position::new(1, 28), Position::new(1, 37));
        let missing = |capability: &str, derive: bool| resolve::Error::MissingCapability {
            owner: "Point".into(),
            capability: capability.into(),
            operation: at,
            derive,
            declared: None,
            required_by: None,
            formatted: None,
            chain: crate::resolve::Chain::default(),
        };

        let report = Report::from_resolution(source.clone(), None, &missing("FromStr", true))
            .expect("the span is in the source");
        assert_eq!(report.code(), code::RESOLVE_CAPABILITY);
        assert_eq!(report.code().as_str(), "E0277");
        assert_eq!(
            report.message(),
            "the trait bound `Point: FromStr` is not satisfied"
        );
        assert_eq!(report.help(), None);

        let report = Report::from_resolution(source.clone(), None, &missing("Debug", true))
            .expect("the span is in the source");
        assert_eq!(report.message(), "`Point` doesn't implement `Debug`");
        assert_eq!(
            report.help(),
            Some("consider annotating `Point` with `#[derive(Debug)]`")
        );

        let report = Report::from_resolution(source, None, &missing("Clone", false))
            .expect("the span is in the source");
        assert_eq!(report.help(), None);
    }
}
