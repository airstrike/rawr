//! Source-qualified failures from static package graph construction.

use std::fmt;
use std::io;
use std::path::PathBuf;

use rawr_resolve::compile;
use rawr_runtime::{diagnostic, ImmutableString, ParseError, Span};

/// Why a failure in a piece of a crate module a compile appended has no
/// position: no source the load read holds it.
const PIECE: &str = "in dependency source this save loaded";

/// Stable package-compilation failure family.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Category {
    /// A Rawr source failed to parse.
    Parse,
    /// The crate's `Cargo.toml` is malformed or incomplete.
    Manifest,
    /// A canonical package or source resource could not be loaded.
    Resource,
    /// A declared file-module graph is invalid.
    Module,
    /// Static names or item headers failed aggregate semantic resolution.
    Resolution,
    /// A resolved package graph failed body lowering or application checking.
    Compilation,
}

/// A typed package-graph failure retaining every exact source label.
#[derive(Debug)]
pub struct Error {
    sources: Box<[diagnostic::Source]>,
    kind: Kind,
    /// The Rust path a failure missed, whether it lies below a wholesale
    /// crate re-export, and whether it names a member of a type. An import
    /// demanding it may resolve it. The failure's own miss comes first,
    /// then what the same pass missed elsewhere (#662).
    rust_demand: Vec<(Box<str>, bool, bool)>,
    /// The encoded imported call a failure needs a proof-backed application
    /// for. Proving it and compiling again may resolve it.
    #[cfg(feature = "rust-import")]
    rust_application: Option<Box<[u8]>>,
    /// The encoded calls of crates' function-like macros the same pass
    /// found with no expansion besides the failure's own (#2151).
    #[cfg(feature = "rust-import")]
    rust_macro_calls: Vec<Box<[u8]>>,
}

#[derive(Debug)]
enum Kind {
    Parse {
        source: usize,
        error: ParseError,
    },
    Manifest {
        source: usize,
        message: ImmutableString,
        span: Span,
    },
    Resource {
        message: ImmutableString,
        source: io::Error,
        primary: Option<Label>,
    },
    Module {
        message: ImmutableString,
        primary: Label,
        secondary: Option<Label>,
        /// The rule the refusal follows, in a `note:` of its own.
        note: Option<ImmutableString>,
    },
    Resolution {
        primary: usize,
        secondary: Option<usize>,
        error: rawr_resolve::Error,
    },
    Compilation {
        evidence: rawr_resolve::LoweringEvidence,
        error: compile::Error,
    },
    #[cfg(feature = "rust-import")]
    Import(super::import::Error),
    #[cfg(feature = "rust-import")]
    ImportDiagnostic(Box<diagnostic::Report>),
    Diagnostic(diagnostic::Error),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Label {
    pub(crate) source: usize,
    pub(crate) span: Span,
}

impl Error {
    pub(crate) fn parse(
        sources: Vec<diagnostic::Source>,
        source: usize,
        error: ParseError,
    ) -> Self {
        Self {
            sources: sources.into_boxed_slice(),
            kind: Kind::Parse { source, error },
            rust_demand: Vec::new(),
            #[cfg(feature = "rust-import")]
            rust_application: None,
            #[cfg(feature = "rust-import")]
            rust_macro_calls: Vec::new(),
        }
    }

    pub(crate) fn manifest(
        sources: Vec<diagnostic::Source>,
        source: usize,
        message: ImmutableString,
        span: Span,
    ) -> Self {
        Self {
            sources: sources.into_boxed_slice(),
            kind: Kind::Manifest {
                source,
                message,
                span,
            },
            rust_demand: Vec::new(),
            #[cfg(feature = "rust-import")]
            rust_application: None,
            #[cfg(feature = "rust-import")]
            rust_macro_calls: Vec::new(),
        }
    }

    pub(crate) fn resource(
        sources: Vec<diagnostic::Source>,
        message: ImmutableString,
        source: io::Error,
        primary: Option<Label>,
    ) -> Self {
        Self {
            sources: sources.into_boxed_slice(),
            kind: Kind::Resource {
                message,
                source,
                primary,
            },
            rust_demand: Vec::new(),
            #[cfg(feature = "rust-import")]
            rust_application: None,
            #[cfg(feature = "rust-import")]
            rust_macro_calls: Vec::new(),
        }
    }

    pub(crate) fn module(
        sources: Vec<diagnostic::Source>,
        message: ImmutableString,
        primary: Label,
        secondary: Option<Label>,
    ) -> Self {
        Self {
            sources: sources.into_boxed_slice(),
            kind: Kind::Module {
                message,
                primary,
                secondary,
                note: None,
            },
            rust_demand: Vec::new(),
            #[cfg(feature = "rust-import")]
            rust_application: None,
            #[cfg(feature = "rust-import")]
            rust_macro_calls: Vec::new(),
        }
    }

    /// This module refusal with `note`, the rule it follows, in a `note:`
    /// line after it. Other errors stay as they are.
    #[must_use]
    pub(crate) fn noted(mut self, rule: impl Into<ImmutableString>) -> Self {
        if let Kind::Module { note, .. } = &mut self.kind {
            *note = Some(rule.into());
        }
        self
    }

    pub(crate) fn diagnostic(source: diagnostic::Error) -> Self {
        Self {
            sources: Box::default(),
            kind: Kind::Diagnostic(source),
            rust_demand: Vec::new(),
            #[cfg(feature = "rust-import")]
            rust_application: None,
            #[cfg(feature = "rust-import")]
            rust_macro_calls: Vec::new(),
        }
    }

    pub(crate) fn resolution(
        sources: Box<[diagnostic::Source]>,
        failure: crate::resolution::Failure,
    ) -> Self {
        Self {
            sources,
            kind: Kind::Resolution {
                primary: failure.primary.index(),
                secondary: failure.secondary.map(crate::source::Id::index),
                error: failure.error,
            },
            rust_demand: Vec::new(),
            #[cfg(feature = "rust-import")]
            rust_application: None,
            #[cfg(feature = "rust-import")]
            rust_macro_calls: Vec::new(),
        }
    }

    pub(crate) fn compilation(
        sources: Box<[diagnostic::Source]>,
        evidence: rawr_resolve::LoweringEvidence,
        error: compile::Error,
    ) -> Self {
        Self {
            sources,
            kind: Kind::Compilation { evidence, error },
            rust_demand: Vec::new(),
            #[cfg(feature = "rust-import")]
            rust_application: None,
            #[cfg(feature = "rust-import")]
            rust_macro_calls: Vec::new(),
        }
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn import(error: super::import::Error) -> Self {
        Self {
            sources: Box::default(),
            kind: Kind::Import(error),
            rust_demand: Vec::new(),
            #[cfg(feature = "rust-import")]
            rust_application: None,
            #[cfg(feature = "rust-import")]
            rust_macro_calls: Vec::new(),
        }
    }

    /// Whether a save changed the program's files while it was compiled,
    /// so a preparation from the saved files supersedes this one.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub const fn source_changed(&self) -> bool {
        matches!(
            self.kind,
            Kind::Import(
                super::import::Error::SnapshotMismatch { .. }
                    | super::import::Error::Snapshot(crate::reload::source::Error::Changed { .. })
            )
        )
    }

    /// How many crate generic instances a round found that the program
    /// runs from source, when it is a `CrateSourcesGrew` round.
    #[cfg(feature = "rust-import")]
    pub(crate) const fn grown_count(&self) -> Option<usize> {
        match &self.kind {
            Kind::Import(super::import::Error::CrateSourcesGrew { count }) => Some(*count),
            _ => None,
        }
    }

    /// Whether a round found crate generic instances the program runs from
    /// source in modules no round loaded yet (D1120.2), so preparing the
    /// program again loads them.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub const fn crate_sources_grew(&self) -> bool {
        matches!(
            self.kind,
            Kind::Import(
                super::import::Error::CrateSourcesGrew { .. }
                    | super::import::Error::RecordsChanged
                    | super::import::Error::PreparedRefused { .. }
            )
        )
    }

    /// How many prepared items a round refused beside the paths its
    /// bindings missed, when it missed some a demand may give (D1127.3):
    /// the round's owner demands them, and calls [`Self::refuse_missed`]
    /// when none is new.
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub const fn prepared_missed(&self) -> Option<usize> {
        match &self.kind {
            Kind::Import(super::import::Error::PreparedMissed { count, .. }) => Some(*count),
            _ => None,
        }
    }

    /// Refuse the prepared items whose bindings missed paths the demand
    /// gave nothing new for (D1127.3). Whether it refused one anew.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[must_use]
    pub fn refuse_missed(&self) -> bool {
        match &self.kind {
            Kind::Import(error) => super::import::refuse_missed(error),
            _ => false,
        }
    }

    /// The file a save changed while the program was compiled, when
    /// [`Self::source_changed`].
    #[cfg(feature = "rust-import")]
    #[must_use]
    pub fn changed_source(&self) -> Option<&std::path::Path> {
        match &self.kind {
            Kind::Import(
                super::import::Error::SnapshotMismatch { path }
                | super::import::Error::Snapshot(crate::reload::source::Error::Changed { path }),
            ) => Some(path),
            _ => None,
        }
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn import_diagnostic(report: diagnostic::Report) -> Self {
        Self {
            sources: Box::default(),
            kind: Kind::ImportDiagnostic(Box::new(report)),
            rust_demand: Vec::new(),
            #[cfg(feature = "rust-import")]
            rust_application: None,
            #[cfg(feature = "rust-import")]
            rust_macro_calls: Vec::new(),
        }
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn with_rust_application(mut self, call: Box<[u8]>) -> Self {
        self.rust_application = Some(call);
        self
    }

    /// The imported call this failure needs a proof-backed application for.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    #[must_use]
    pub fn rust_application(&self) -> Option<rawr_import_vocabulary::surface::application::Call> {
        serde_json::from_slice(self.rust_application.as_deref()?).ok()
    }

    /// Each program item whose crate derives this failure needs rustc to
    /// expand (#593): its text as written and its derives. Checking again
    /// with their expansions kept loads them beside their items.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    #[must_use]
    pub fn rust_expansions(&self) -> Vec<rawr_import_vocabulary::expand::Item> {
        let Kind::Resolution {
            error: rawr_resolve::Error::ExpansionRequired { items, .. },
            ..
        } = &self.kind
        else {
            return Vec::new();
        };
        items
            .iter()
            .filter_map(|expansion| {
                let source = self.sources.get(expansion.source.index())?;
                Some(rawr_import_vocabulary::expand::Item {
                    path: expansion.path.to_string(),
                    text: expansion.item.text(source.text()).to_owned(),
                    derives: expansion
                        .derives
                        .iter()
                        .map(|(written, resolved)| (written.to_string(), resolved.to_string()))
                        .collect(),
                })
            })
            .collect()
    }

    /// Keep `calls`, the encoded calls of crates' macros the same pass
    /// found with no expansion besides this failure's own (#2151).
    #[cfg(feature = "rust-import")]
    pub(crate) fn with_rust_macro_calls(mut self, calls: Vec<Box<[u8]>>) -> Self {
        self.rust_macro_calls = calls;
        self
    }

    /// Every call of a crate's function-like macro this failure needs
    /// rustc to expand, its own first (#1125, #2151). Checking again with
    /// their expansions kept reads each in its call's place.
    #[cfg(feature = "rust-import")]
    #[doc(hidden)]
    #[must_use]
    pub fn rust_macro_calls(&self) -> Vec<rawr_import_vocabulary::expand::call::Call> {
        // A failure for another reason carries the calls its pass found
        // too, which its next round expands with it (D1156.4).
        let mut calls = self.rust_macro_call().into_iter().collect::<Vec<_>>();
        for call in &self.rust_macro_calls {
            if let Ok(call) = serde_json::from_slice(call)
                && !calls.contains(&call)
            {
                calls.push(call);
            }
        }
        calls
    }

    /// The call of a crate's function-like macro this failure needs rustc
    /// to expand (#1125).
    #[cfg(feature = "rust-import")]
    fn rust_macro_call(&self) -> Option<rawr_import_vocabulary::expand::call::Call> {
        let error = match &self.kind {
            Kind::Resolution { error, .. } => error,
            Kind::Compilation { error, .. } => match error.kind() {
                compile::Kind::Resolution(error) => error,
                compile::Kind::Parse(_) => return None,
            },
            _ => return None,
        };
        let rawr_resolve::Error::MacroExpansionRequired { call, .. } = error else {
            return None;
        };
        serde_json::from_slice(call).ok()
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn with_rust_demand(
        mut self,
        path: &str,
        through_alias: bool,
        member: bool,
    ) -> Self {
        self.rust_demand
            .insert(0, (path.into(), through_alias, member));
        self
    }

    /// Keep `misses`, what the same pass missed besides this failure's own
    /// miss, each as [`Self::with_rust_demand`] takes it (#662).
    #[cfg(feature = "rust-import")]
    pub(crate) fn with_rust_misses(mut self, misses: Vec<(String, bool, bool)>) -> Self {
        for (path, through_alias, member) in misses {
            if !self.rust_demand.iter().any(|(known, ..)| **known == *path) {
                self.rust_demand.push((path.into(), through_alias, member));
            }
        }
        self
    }

    /// Every Rust path the failed pass missed, its own first: the path,
    /// whether it lies below a wholesale crate re-export, and the type whose
    /// member it names, as [`Self::rust_demand`], [`Self::rust_miss`] and
    /// [`Self::rust_member_owner`] give the first (#662).
    #[doc(hidden)]
    #[must_use]
    pub fn rust_misses(&self) -> Vec<(&str, bool, Option<&str>)> {
        self.rust_demand
            .iter()
            .map(|(path, through_alias, member)| {
                let owner = member
                    .then(|| path.rsplit_once("::").map(|(owner, _)| owner))
                    .flatten();
                (&**path, *through_alias, owner)
            })
            .collect()
    }

    /// The Rust path this failure missed below a wholesale crate
    /// re-export. Importing again with this path demanded may resolve it.
    #[doc(hidden)]
    #[must_use]
    pub fn rust_demand(&self) -> Option<&str> {
        self.rust_demand
            .first()
            .filter(|(_, through_alias, _)| *through_alias)
            .map(|(path, _, _)| &**path)
    }

    /// The Rust path below a dependency alias this failure
    /// missed (an unknown import, type or member). When that dependency was
    /// extracted from demand, importing again with the path demanded may
    /// resolve it; a dependency extracted whole has no more to give.
    #[doc(hidden)]
    #[must_use]
    pub fn rust_miss(&self) -> Option<&str> {
        self.rust_demand.first().map(|(path, _, _)| &**path)
    }

    /// The type whose member this failure missed (`a::Type` of
    /// `a::Type::member`), when [`Self::rust_miss`] names a member: a member
    /// a trait provides arrives only when demanded by name.
    #[doc(hidden)]
    #[must_use]
    pub fn rust_member_owner(&self) -> Option<&str> {
        self.rust_demand
            .first()
            .filter(|(_, _, member)| *member)
            .and_then(|(path, _, _)| path.rsplit_once("::"))
            .map(|(owner, _)| owner)
    }

    /// Classify this failure without inspecting its display text.
    #[must_use]
    pub const fn category(&self) -> Category {
        match self.kind {
            Kind::Parse { .. } => Category::Parse,
            Kind::Manifest { .. } => Category::Manifest,
            Kind::Resource { .. } | Kind::Diagnostic(_) => Category::Resource,
            Kind::Module { .. } => Category::Module,
            Kind::Resolution { .. } => Category::Resolution,
            Kind::Compilation { .. } => Category::Compilation,
            #[cfg(feature = "rust-import")]
            Kind::Import(_) => Category::Resource,
            #[cfg(feature = "rust-import")]
            Kind::ImportDiagnostic(_) => Category::Resolution,
        }
    }

    /// Whether this is a load's failure at a path its snapshot doesn't hold
    /// (`snapshot::Absent`): a save's snapshot that loaded no program lacks
    /// a file its edit made the program read (D1152.1).
    #[cfg(feature = "rust-import")]
    pub(crate) fn absent_from_snapshot(&self) -> bool {
        matches!(&self.kind, Kind::Resource { source, .. }
            if source.kind() == io::ErrorKind::NotFound
                && source
                    .get_ref()
                    .is_some_and(|inner| inner.is::<super::snapshot::Absent>()))
    }

    /// This failure as the error of compiling one in-memory file whose
    /// inline modules make its graph: every source of that graph keeps the
    /// file's positions, so the error's position is the file's. A module
    /// the file can't supply (`mod util;` inside an inline module) is the
    /// single-file compiler's refusal of a file module.
    pub(crate) fn into_file_error(self) -> compile::Error {
        let refused = |span: Span| {
            compile::Error::from(rawr_resolve::Error::UnsupportedNominalSyntax {
                construct: "file modules require project/package compilation".into(),
                source: span,
            })
        };
        match self.kind {
            Kind::Parse { error, .. } => error.into(),
            Kind::Resolution { error, .. } => error.into(),
            Kind::Compilation { evidence, error } => match evidence {
                rawr_resolve::LoweringEvidence::Original(_) => error,
                rawr_resolve::LoweringEvidence::Generated { span, .. } => error.at(span.start()),
                rawr_resolve::LoweringEvidence::Unmapped(_) => {
                    error.at(rawr_runtime::Position::NONE)
                }
            },
            Kind::Resource { primary, .. } => {
                refused(primary.map_or(Span::NONE, |label| label.span))
            }
            Kind::Module {
                message, primary, ..
            } => compile::Error::from(rawr_resolve::Error::UnsupportedNominalSyntax {
                construct: rawr_resolve::Unsupported::said(message),
                source: primary.span,
            }),
            Kind::Manifest { message, span, .. } => {
                compile::Error::from(rawr_resolve::Error::UnsupportedNominalSyntax {
                    construct: rawr_resolve::Unsupported::said(message),
                    source: span,
                })
            }
            #[cfg(feature = "rust-import")]
            Kind::Import(error) => refused_message(error.to_string()),
            #[cfg(feature = "rust-import")]
            Kind::ImportDiagnostic(report) => refused_message(report.to_string()),
            Kind::Diagnostic(error) => refused_message(error.to_string()),
        }
    }

    /// Transform this semantic failure into the canonical report contract.
    pub fn report(&self) -> Result<diagnostic::Report, diagnostic::Error> {
        match &self.kind {
            Kind::Parse { source, error } => {
                diagnostic::Report::from_parse(self.sources[*source].clone(), error)
            }
            Kind::Manifest {
                source,
                message,
                span,
            } => Ok(diagnostic::Report::error(
                diagnostic::code::ENVIRONMENT_PACKAGE_MANIFEST,
                message.clone(),
            )
            .primary(self.sources[*source].clone(), *span, None)?
            .finish()),
            Kind::Resource {
                message, primary, ..
            } => {
                let builder = diagnostic::Report::error(
                    diagnostic::code::ENVIRONMENT_PACKAGE_RESOURCE,
                    message.clone(),
                );
                Ok(match primary {
                    Some(label) => builder
                        .primary(self.sources[label.source].clone(), label.span, None)?
                        .finish(),
                    None => builder.finish(),
                })
            }
            Kind::Module {
                message,
                primary,
                secondary,
                note,
            } => labels(
                note.iter().fold(
                    diagnostic::Report::error(
                        diagnostic::code::RESOLVE_MODULE_GRAPH,
                        message.clone(),
                    ),
                    |builder, note| builder.note(note.clone()),
                ),
                &self.sources,
                *primary,
                *secondary,
            ),
            Kind::Resolution {
                primary,
                secondary,
                error,
            } => rawr_resolve::report::resolution_report_with_sources(
                self.sources[*primary].clone(),
                secondary.map(|source| self.sources[source].clone()),
                error,
            ),
            // A piece a compile's reveal appended is no source the load
            // read (D1187.3): its failure is reported where the program
            // placed it in the piece's crate file (#2747).
            Kind::Compilation { evidence, error } => match evidence {
                rawr_resolve::LoweringEvidence::Original(source) => {
                    match self.sources.get(source.index()) {
                        Some(file) => error.report(file.clone()),
                        None => Ok(piece(error)),
                    }
                }
                rawr_resolve::LoweringEvidence::Generated { source, span } => {
                    match self.sources.get(source.index()) {
                        Some(file) => error.report_at(file.clone(), *span),
                        None => Ok(piece(error)),
                    }
                }
                rawr_resolve::LoweringEvidence::Unmapped(reason) => {
                    Ok(error.report_unpositioned(reason.clone()))
                }
            },
            #[cfg(feature = "rust-import")]
            Kind::Import(error) => Ok(diagnostic::Report::error(
                diagnostic::code::ENVIRONMENT_PACKAGE_RESOURCE,
                error.to_string(),
            )
            .finish()),
            #[cfg(feature = "rust-import")]
            Kind::ImportDiagnostic(report) => Ok(report.as_ref().clone()),
            Kind::Diagnostic(error) => Err(error.clone()),
        }
    }

    /// [`Self::report`], or the report that says why it can't be kept: what
    /// a runner tells its owner its compile found, as text
    /// ([`diagnostic::Report::encode`]).
    #[must_use]
    pub fn reported(&self) -> diagnostic::Report {
        self.report().unwrap_or_else(|error| {
            diagnostic::Report::error(
                diagnostic::code::ENVIRONMENT_DIAGNOSTIC,
                self.unplaced(&error),
            )
            .finish()
        })
    }

    /// What a report says when [`Self::report`] can't place this failure
    /// at its source: the failure itself, then why it has no position, so
    /// no failure is hidden behind its report's own.
    #[must_use]
    pub fn unplaced(&self, error: &diagnostic::Error) -> String {
        format!("{self} (its position can't be shown: {error})")
    }
}

/// A failure with no position in the file, as the single-file compiler
/// reports it.
/// The report of `error`, a failure in a piece of crate source a compile
/// appended: the one the program kept against the piece's crate file, or
/// one with no position when it kept none.
fn piece(error: &compile::Error) -> diagnostic::Report {
    error
        .kept()
        .cloned()
        .unwrap_or_else(|| error.report_unpositioned(PIECE))
}

fn refused_message(message: String) -> compile::Error {
    compile::Error::from(rawr_resolve::Error::UnsupportedNominalSyntax {
        construct: rawr_resolve::Unsupported::said(message),
        source: Span::NONE,
    })
}

fn labels(
    builder: diagnostic::Builder,
    sources: &[diagnostic::Source],
    primary: Label,
    secondary: Option<Label>,
) -> Result<diagnostic::Report, diagnostic::Error> {
    let mut builder = builder.primary(sources[primary.source].clone(), primary.span, None)?;
    if let Some(secondary) = secondary {
        builder = builder.secondary(
            sources[secondary.source].clone(),
            secondary.span,
            Some("related declaration is here".into()),
        )?;
    }
    Ok(builder.finish())
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.kind {
            Kind::Parse { error, .. } => error.fmt(formatter),
            Kind::Manifest { message, .. }
            | Kind::Resource { message, .. }
            | Kind::Module { message, .. } => message.fmt(formatter),
            Kind::Resolution { error, .. } => error.fmt(formatter),
            Kind::Compilation { error, .. } => error.fmt(formatter),
            #[cfg(feature = "rust-import")]
            Kind::Import(error) => error.fmt(formatter),
            #[cfg(feature = "rust-import")]
            Kind::ImportDiagnostic(report) => report.fmt(formatter),
            Kind::Diagnostic(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            Kind::Parse { error, .. } => Some(error),
            Kind::Resource { source, .. } => Some(source),
            Kind::Diagnostic(error) => Some(error),
            Kind::Resolution { error, .. } => Some(error),
            Kind::Compilation { error, .. } => Some(error),
            #[cfg(feature = "rust-import")]
            Kind::Import(error) => Some(error),
            #[cfg(feature = "rust-import")]
            Kind::ImportDiagnostic(_) => None,
            Kind::Manifest { .. } | Kind::Module { .. } => None,
        }
    }
}

pub(crate) fn resource_message(action: &str, path: PathBuf, source: &io::Error) -> ImmutableString {
    format!("cannot {action} `{}`: {source}", path.display()).into()
}

#[cfg(test)]
mod tests {
    use super::Error;
    use rawr_runtime::diagnostic::Source;
    use rawr_runtime::{ParseError, ParseErrorType, Position};

    #[test]
    fn unmapped_aggregate_failure_does_not_claim_the_entry_or_dependency_source() {
        let sources = vec![
            Source::new("app/src/main.rs", "fn main() {}\n")
                .expect("entry fixture has a stable identity"),
            Source::new("app/src/view.rs", "fn view() {}\n")
                .expect("dependency fixture has a stable identity"),
        ]
        .into_boxed_slice();
        let error = ParseError(
            Box::new(ParseErrorType::UnexpectedEOF),
            Position::new(19, 7),
        );
        let failure = Error::compilation(
            sources,
            rawr_resolve::LoweringEvidence::Unmapped(
                "generated diagnostic has no origin proof".into(),
            ),
            error.into(),
        );

        let report = failure
            .report()
            .expect("unmapped compiler failure remains a valid unpositioned report");

        assert!(report.sources().is_empty());
        assert!(report.labels().is_empty());
        assert_eq!(
            report.notes().collect::<Vec<_>>(),
            vec!["generated diagnostic has no origin proof"]
        );
    }

    #[test]
    fn a_failure_its_source_cannot_place_still_says_what_failed() {
        let sources = vec![Source::new("app/src/main.rs", "fn main() {}\n")
            .expect("entry fixture has a stable identity")];
        let error = ParseError(
            Box::new(ParseErrorType::UnexpectedEOF),
            Position::new(4, 30),
        );
        let failure = Error::parse(sources, 0, error);

        assert!(failure.report().is_err());
        let message = failure.reported().to_string();
        assert!(
            message.contains(&failure.to_string()) && message.contains("4:30"),
            "{message}"
        );
    }
}
