//! Where a compiled program's steps are in its files, which a debugger
//! reads and a panic is placed by (#488).

use std::sync::Arc;

use rawr_runtime::{EvalAltResult, Position};

/// A compiled program's entry source and the compiler's positions, which
/// place a step of the lowered program in its file and line, and a panic
/// at its place.
pub struct Located {
    entry: rawr_runtime::diagnostic::Source,
    positions: Arc<crate::program::Positions>,
    /// The files it was compiled from, when a debugger was registered.
    snapshot: Option<crate::snapshot::Snapshot>,
    /// The parses it compiled from, when its compiler kept them and a
    /// debugger was registered: code evaluated in it reads them.
    parses: Option<crate::Parses>,
    /// The native metadata the compile that placed it lowered against,
    /// which code evaluated in it compiles against too.
    #[cfg(feature = "rust-import")]
    native: Option<crate::import::runner::account::Native>,
}

impl Located {
    // Only a runner's compiler, a rust-import build, keeps one.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) fn new(
        entry: rawr_runtime::diagnostic::Source,
        positions: crate::program::Positions,
    ) -> Self {
        Self {
            entry,
            positions: Arc::new(positions),
            snapshot: None,
            parses: None,
            #[cfg(feature = "rust-import")]
            native: None,
        }
    }

    /// It compiled against `native`, its compiler's native metadata.
    #[cfg(feature = "rust-import")]
    pub(crate) fn with_native(
        self,
        native: Option<crate::import::runner::account::Native>,
    ) -> Self {
        Self { native, ..self }
    }

    /// It compiled from `snapshot`, reading `parses`.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) fn with_snapshot(
        self,
        snapshot: crate::snapshot::Snapshot,
        parses: Option<crate::Parses>,
    ) -> Self {
        Self {
            snapshot: Some(snapshot),
            parses,
            ..self
        }
    }

    /// The program's entry source.
    #[must_use]
    pub const fn entry(&self) -> &rawr_runtime::diagnostic::Source {
        &self.entry
    }

    /// The compiler's positions, which place a step of the lowered
    /// program in its files.
    #[must_use]
    pub const fn positions(&self) -> &Arc<crate::program::Positions> {
        &self.positions
    }

    /// The files it was compiled from, when a debugger was registered.
    #[must_use]
    pub const fn snapshot(&self) -> Option<&crate::snapshot::Snapshot> {
        self.snapshot.as_ref()
    }

    /// The parses it compiled from, when its compiler kept them and a
    /// debugger was registered.
    #[must_use]
    pub const fn parses(&self) -> Option<&crate::Parses> {
        self.parses.as_ref()
    }

    /// The compiler code evaluated in this program compiles with: `engine`,
    /// the engine a pause runs on, lending the native metadata the compile
    /// that placed it lowered against (D1174.2).
    #[must_use]
    pub fn compiler<'engine>(
        &'engine self,
        engine: &'engine rawr_runtime::Engine,
    ) -> crate::Compiler<'engine> {
        let compiler = crate::Compiler::new(engine);
        #[cfg(feature = "rust-import")]
        let compiler = compiler.lending(self.native.as_ref());
        compiler
    }

    /// The file and line of the program's statement at `position` in the
    /// lowered program, or `None` in code the compiler wrote around or
    /// among the program's statements.
    #[must_use]
    pub fn line(&self, position: Position) -> Option<(String, usize)> {
        let (file, span) = self.positions.locate_statement(&self.entry, position)?;
        Some((file.identity().to_owned(), span.start().line()?))
    }

    /// The report of `error`, a run-time failure of the program, at its
    /// place in the program's files, named by `name`; at the entry's alone
    /// in code the compiler wrote.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    pub(crate) fn report(
        &self,
        error: &EvalAltResult,
        name: impl Fn(&rawr_runtime::diagnostic::Source) -> rawr_runtime::diagnostic::Source,
    ) -> Option<rawr_runtime::diagnostic::Report> {
        let (file, span) = match self.positions.locate(&self.entry, error) {
            Some((file, span)) => (file, Some(span)),
            None => (&self.entry, None),
        };
        rawr_runtime::diagnostic::Report::from_evaluation_located(name(file), span, error).ok()
    }
}
