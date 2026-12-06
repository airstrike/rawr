//! Immutable candidates for script-native program replacement.

mod bound;
mod catalog;
pub mod installation;
pub mod scheduler;
pub mod source;

use std::fmt;
use std::sync::Arc;

use crate::program;

pub use bound::BoundCatalog;

/// Immutable metadata proving one completely validated generation.
///
/// The executable payload is deliberately absent. A compiled [`Candidate`]
/// owns that one-shot payload until bootstrap binding consumes it.
pub struct Generation {
    id: program::GenerationId,
    source: source::Graph,
    schemas: program::schema::Manifest,
}

/// One compiled generation awaiting its sole native-runtime binding.
///
/// Only bootstrap can move the private catalog to runtime binding.
pub struct Candidate {
    generation: Arc<Generation>,
    catalog: catalog::Catalog,
    /// Where its steps are, for a debugger registered before it compiled.
    #[cfg(feature = "debugging")]
    located: Option<Arc<crate::inspect::Located>>,
    /// A crate built for its tests: its `#[test]` functions, which run in
    /// place of its `main`.
    tests: Option<Box<[crate::package::Test]>>,
}

impl Candidate {
    /// A generation of any program, a plain one included, compiled from
    /// `snapshot` by `compiler`. It keeps the program's positions, which
    /// place a panic and a debugger's steps, and for a debugger registered
    /// on its engine, the snapshot, which code it evaluates compiles into,
    /// and `parses`, the parses it compiled from, which that code reads.
    #[cfg(feature = "rust-import")]
    pub(crate) fn from_package_plain(
        executable: program::Executable,
        source: source::Graph,
        compiler: crate::package::Compiler<'_>,
        snapshot: &crate::package::snapshot::Snapshot,
        parses: Option<crate::package::Parses>,
    ) -> Self {
        #[cfg(feature = "debugging")]
        let located = executable
            .located()
            .map(|located| located.with_native(compiler.native().cloned()))
            .map(|located| match compiler.engine().is_debugger_registered() {
                true => located.with_snapshot(snapshot.clone(), parses),
                false => located,
            })
            .map(Arc::new);
        #[cfg(not(feature = "debugging"))]
        let _ = (compiler, snapshot, parses);
        let schemas = executable.schemas().clone();
        let candidate = Self::from_catalog(
            catalog::Catalog::from_executable(executable),
            schemas,
            source,
        );
        #[cfg(feature = "debugging")]
        let candidate = Self {
            located,
            ..candidate
        };
        candidate
    }

    /// Where this generation's steps are in its files.
    #[cfg(feature = "debugging")]
    #[must_use]
    pub const fn located(&self) -> Option<&Arc<crate::inspect::Located>> {
        self.located.as_ref()
    }

    // Generation handles deliberately use Arc for stable cross-owner proof
    // identity even when one concrete catalog is confined to the host thread.
    #[allow(clippy::arc_with_non_send_sync)]
    // A candidate is made only by a rust-import build.
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    fn from_catalog(
        catalog: catalog::Catalog,
        schemas: program::schema::Manifest,
        source: source::Graph,
    ) -> Self {
        let id = catalog.generation();
        Self {
            generation: Arc::new(Generation {
                id,
                source,
                schemas,
            }),
            catalog,
            #[cfg(feature = "debugging")]
            located: None,
            tests: None,
        }
    }

    /// This candidate with `tests`, its crate's when it is built for them.
    #[cfg(feature = "rust-import")]
    pub(crate) fn with_tests(self, tests: Option<Box<[crate::package::Test]>>) -> Self {
        Self { tests, ..self }
    }

    /// Take the crate's `#[test]` functions, sorted by name, when it is
    /// built for its tests: they run in place of its `main`.
    pub fn take_tests(&mut self) -> Option<Box<[crate::package::Test]>> {
        self.tests.take()
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn with_top_level(self) -> (Self, crate::AST) {
        let ast = self.catalog.top_level_ast();
        (self, ast)
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn retain_imported(
        mut self,
        receipt: crate::package::import::runner::account::support::Completed,
    ) -> Self {
        self.catalog.retain_imported(receipt);
        self
    }

    /// The items this candidate declares, lifted closures among them.
    #[cfg(feature = "rust-import")]
    pub(crate) fn items(&self) -> impl ExactSizeIterator<Item = &crate::item::Value> {
        self.catalog.items()
    }

    /// The body hash of the async function `key` names, as its state
    /// machine has it: a frame suspended in another body can't resume in
    /// this generation.
    #[cfg(feature = "rust-import")]
    pub(crate) fn machine_body(&self, key: &crate::item::Key) -> Option<u64> {
        self.catalog.machine_body(key)
    }

    /// Whether the closure `step` names is written by an `async fn` or
    /// method of this generation.
    #[cfg(feature = "rust-import")]
    pub(crate) fn in_async_fn(&self, step: &crate::item::Key) -> bool {
        self.catalog.in_async_fn(step)
    }

    /// The keys of the statics this candidate keeps a value of (#2519).
    #[cfg(feature = "rust-import")]
    pub(crate) fn kept_statics(&self) -> std::collections::BTreeSet<crate::ImmutableString> {
        self.catalog.kept_statics()
    }

    /// Return this candidate's immutable metadata proof.
    #[must_use]
    pub const fn generation(&self) -> &Arc<Generation> {
        &self.generation
    }

    /// Return this candidate's unique executable generation identifier.
    #[must_use]
    pub fn id(&self) -> program::GenerationId {
        self.generation.id()
    }

    /// Return the exact canonical source graph consumed by compilation.
    #[must_use]
    pub fn source(&self) -> &source::Graph {
        self.generation.source()
    }

    /// Return every stable nominal schema proof from the resolved program.
    #[must_use]
    pub fn schemas(&self) -> &program::schema::Manifest {
        self.generation.schemas()
    }
}

impl Generation {
    /// Return this current proof's unique executable generation identifier.
    #[must_use]
    pub const fn id(&self) -> program::GenerationId {
        self.id
    }

    /// Return the exact canonical source graph consumed by compilation.
    #[must_use]
    pub const fn source(&self) -> &source::Graph {
        &self.source
    }

    /// Return every stable nominal schema proof from the resolved program.
    #[must_use]
    pub const fn schemas(&self) -> &program::schema::Manifest {
        &self.schemas
    }
}

impl fmt::Debug for Candidate {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Candidate")
            .field("id", &self.id())
            .field("packages", &self.source().packages().len())
            .field("sources", &self.source().sources().len())
            .field("schemas", &self.schemas().len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Generation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Generation")
            .field("id", &self.id())
            .field("packages", &self.source.packages().len())
            .field("sources", &self.source.sources().len())
            .field("schemas", &self.schemas.len())
            .finish_non_exhaustive()
    }
}
