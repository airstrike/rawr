//! Lossless transformations from existing error families.

use crate::{program, EvalAltResult, ParseError, ParseErrorType, Span};

use super::{code, Builder, Error, Report, Source};

impl Report {
    /// Transform one positioned compiler error into the canonical report model.
    ///
    /// # Errors
    ///
    /// Returns an error only when compiler evidence falls outside the supplied
    /// exact source snapshot.
    pub fn from_parse(source: Source, error: &ParseError) -> Result<Self, Error> {
        match error.err_type() {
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
        // rustc reports a syntax error without a code.
        _ => (code::PARSE_SYNTAX, None),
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
    use crate::diagnostic::code;
    use crate::{ParseError, ParseErrorType, Position};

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
}
