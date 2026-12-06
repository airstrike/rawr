use std::fmt;

use super::message;
use crate::resolve;
use rawr_runtime::diagnostic::{self, Report, Source};
use rawr_runtime::{ImmutableString, ParseError, Position, Span};

/// A failure to compile a program: its parse error or its resolution
/// error, at its position, with the report rustc prints for it when the
/// compiler kept the source it failed on.
#[derive(Clone)]
#[must_use]
pub struct Error {
    kind: Box<Kind>,
    position: Position,
    /// The report [`fmt::Display`] and [`fmt::Debug`] print, when the
    /// compiler kept the source.
    report: Option<Box<Report>>,
}

/// What failed to compile.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum Kind {
    /// The source failed to parse.
    Parse(ParseError),
    /// The parsed program failed resolution, checking or lowering.
    Resolution(resolve::Error),
}

impl From<ParseError> for Error {
    fn from(error: ParseError) -> Self {
        Self::from_parse(error)
    }
}

impl From<resolve::Error> for Error {
    fn from(error: resolve::Error) -> Self {
        Self::from_resolution(error)
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Some(report) = &self.report {
            return f.write_str(diagnostic::render(report).trim_end());
        }
        fmt::Display::fmt(&self.kind, f)?;
        if !self.position.is_none() {
            write!(f, " ({})", self.position)?;
        }
        Ok(())
    }
}

/// The failure's message, with no position.
impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(error) => fmt::Display::fmt(error.err_type(), f),
            Self::Resolution(error) => message::resolution(error, f),
        }
    }
}

impl fmt::Debug for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.report {
            Some(report) => f.write_str(diagnostic::render(report).trim_end()),
            None => f
                .debug_struct("Error")
                .field("kind", &self.kind)
                .field("position", &self.position)
                .finish(),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &*self.kind {
            Kind::Parse(error) => Some(error),
            Kind::Resolution(error) => Some(error),
        }
    }
}

impl Error {
    /// A parse error, at its own position.
    pub fn from_parse(error: ParseError) -> Self {
        let position = error.position();
        Self {
            kind: Box::new(Kind::Parse(error)),
            position,
            report: None,
        }
    }

    /// A resolution error, at the start of its primary span.
    pub fn from_resolution(error: resolve::Error) -> Self {
        let position = error.primary_span().start();
        Self {
            kind: Box::new(Kind::Resolution(error)),
            position,
            report: None,
        }
    }

    /// What failed to compile.
    #[must_use]
    pub fn kind(&self) -> &Kind {
        &self.kind
    }

    /// The report this failure prints, when the compiler kept the source it
    /// failed on.
    #[must_use]
    pub fn kept(&self) -> Option<&Report> {
        self.report.as_deref()
    }

    /// Where the failure is, in the source the compiler read.
    #[must_use]
    pub const fn position(&self) -> Position {
        self.position
    }

    /// The failure's full primary span. A parse error with no span of its
    /// own has a zero-width span at its position.
    #[must_use]
    pub fn primary_span(&self) -> Span {
        match &*self.kind {
            Kind::Parse(error) => error.primary_span(),
            Kind::Resolution(error) => error.primary_span(),
        }
    }

    /// The related declaration's span, when the failure has one.
    #[must_use]
    pub fn secondary_span(&self) -> Option<Span> {
        match &*self.kind {
            Kind::Parse(_) => None,
            Kind::Resolution(error) => error.secondary_span(),
        }
    }

    /// This failure as rustc reports it against `source`, the source the
    /// compiler failed on.
    ///
    /// # Errors
    ///
    /// Returns an error when the failure's evidence falls outside `source`.
    pub fn report(&self, source: Source) -> Result<Report, diagnostic::Error> {
        match &*self.kind {
            Kind::Parse(error) => Report::from_parse(source, error),
            Kind::Resolution(error) => crate::resolve::report::resolution_report(source, error),
        }
    }

    /// This failure as rustc reports it at `span` in `source`, where the
    /// compiler proved its generated position comes from.
    pub(crate) fn report_at(
        &self,
        source: Source,
        span: Span,
    ) -> Result<Report, diagnostic::Error> {
        match &*self.kind {
            Kind::Parse(error) => Report::from_parse_at(source, error, span),
            Kind::Resolution(error) => {
                crate::resolve::report::resolution_report_at(source, error, span)
            }
        }
    }

    /// This failure with no label in any source, and `reason`, why its
    /// position couldn't be proven against one.
    pub(crate) fn report_unpositioned(&self, reason: impl Into<ImmutableString>) -> Report {
        match &*self.kind {
            Kind::Parse(error) => Report::from_parse_unpositioned(error, reason),
            Kind::Resolution(error) => crate::resolve::report::resolution_builder(error)
                .note(reason)
                .finish(),
        }
    }

    /// This failure at `position`.
    pub(crate) fn at(mut self, position: Position) -> Self {
        if let Kind::Parse(error) = &mut *self.kind {
            error.1 = position;
        }
        self.position = position;
        self
    }

    /// Keep this failure as rustc prints it against `text`, the source the
    /// compiler failed on, which `identity` names.
    pub(crate) fn rendered(mut self, identity: &str, text: &str) -> Self {
        if let Ok(source) = Source::new(identity, text)
            && let Ok(report) = self.report(source)
        {
            self.report = Some(Box::new(report));
        }
        self
    }

    /// Keep `report` as what this failure prints.
    pub(crate) fn with_report(mut self, report: Report) -> Self {
        self.report = Some(Box::new(report));
        self
    }
}
