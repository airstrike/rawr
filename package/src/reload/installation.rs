//! One-shot native binding for bootstrap.

use std::fmt;
use std::sync::Arc;

use crate::reload;
use rawr_runtime::{host, program, Dynamic, Engine, Shared};

/// One native-bound generation prepared for initial host bootstrap.
pub struct Bootstrap {
    generation: Arc<reload::Generation>,
    binding: Arc<reload::BoundCatalog>,
    /// Where the generation's steps are in its files, which place a panic.
    #[cfg(feature = "debugging")]
    #[cfg_attr(not(feature = "rust-import"), allow(dead_code))]
    located: Option<Arc<crate::inspect::Located>>,
}

/// A compiled candidate could not cross exact engine-origin or runtime binding.
#[derive(Debug)]
pub enum Error {
    /// The candidate did not originate from the supplied compiler engine.
    Origin(program::Error),
    /// Native facade implementations did not satisfy the candidate contract.
    Runtime(host::runtime::Error),
}

impl reload::Candidate {
    /// Consume this candidate into the distinct initial-host transformation.
    // Bound catalogs share one exact identity across host-owned adapters;
    // they are intentionally not transferred to worker threads.
    #[allow(clippy::arc_with_non_send_sync)]
    pub fn bind(
        self,
        engine: &Shared<Engine>,
        runtime: host::runtime::Registry,
    ) -> Result<Bootstrap, Error> {
        let reload::Candidate {
            generation,
            catalog,
            #[cfg(feature = "debugging")]
            located,
            ..
        } = self;
        let catalog = catalog.bind(engine, runtime)?;
        assert_eq!(
            generation.id(),
            catalog.generation(),
            "a candidate's catalog is built for its generation"
        );
        Ok(Bootstrap {
            generation,
            binding: Arc::new(catalog),
            #[cfg(feature = "debugging")]
            located,
        })
    }
}

impl Bootstrap {
    /// Return the immutable metadata proof for this initial generation.
    #[must_use]
    pub const fn generation(&self) -> &Arc<reload::Generation> {
        &self.generation
    }

    /// Call the root package's `fn main` once. `None` when the package has
    /// no `main`.
    #[doc(hidden)]
    pub fn invoke_main(&self) -> Option<Result<Dynamic, program::Error>> {
        self.binding.invoke_main()
    }

    /// Call the root package's function `name` with `args`. `None` when
    /// the package has no such function.
    #[doc(hidden)]
    pub fn invoke_root(
        &self,
        name: &str,
        args: &mut [Dynamic],
    ) -> Option<Result<Dynamic, program::Error>> {
        self.binding.invoke_root(name, args)
    }

    /// Evaluate the generation's top level with its runtime bound, as its
    /// functions are called.
    ///
    /// # Errors
    ///
    /// Returns the error the evaluation stopped at.
    #[cfg(feature = "rust-import")]
    pub fn evaluate_top_level(&self) -> Result<(), Box<rawr_runtime::EvalAltResult>> {
        self.binding
            .authority()
            .evaluate_top_level(self.binding.runtime().clone())
    }

    /// Make this generation the one native calls run in, on this thread,
    /// which owns the program from now on, and on every other thread
    /// ([`rawr_runtime::island::publish`]). A panic on any of its threads names
    /// its place in the program's files.
    #[cfg(feature = "rust-import")]
    pub fn publish(&self) {
        self.locate_panics();
        rawr_runtime::island::publish(self.program());
    }

    /// Admit this generation, committed beside the running one, as
    /// [`rawr_runtime::island::admit`] does. Once it runs, a panic on any of its
    /// threads names its place in the program's files. One that waits is
    /// admitted again at the next point that admits one.
    #[cfg(feature = "rust-import")]
    pub fn admit(&self) -> rawr_runtime::island::Admission {
        let admission = rawr_runtime::island::admit(self.program());
        if let rawr_runtime::island::Admission::Admitted(_) = admission {
            self.locate_panics();
        }
        admission
    }

    /// Admit this generation, which runs natively crate instances the
    /// running one runs from source, as
    /// [`rawr_runtime::island::admit_flipping`] does: it waits while a
    /// value of theirs lives (D1148.3).
    #[cfg(feature = "rust-import")]
    pub fn admit_flipping(&self) -> rawr_runtime::island::Admission {
        let admission = rawr_runtime::island::admit_flipping(self.program());
        if let rawr_runtime::island::Admission::Admitted(_) = admission {
            self.locate_panics();
        }
        admission
    }

    /// The bound program, as the runtime's islands hold it.
    #[cfg(feature = "rust-import")]
    fn program(&self) -> Shared<dyn program::Bound> {
        self.binding.clone()
    }

    /// Place the panics of this generation's threads in its files, each
    /// named by its path from the package's root, as Cargo names it.
    #[cfg(feature = "rust-import")]
    fn locate_panics(&self) {
        #[cfg(feature = "debugging")]
        if let Some(located) = &self.located {
            let located = Arc::clone(located);
            let root = self
                .generation
                .source()
                .entry_package()
                .root()
                .to_path_buf();
            rawr_runtime::diagnostic::locate_panics_with(move |error| {
                located.report(error, |file| cargo_named(file, &root))
            });
        }
    }
}

/// `file` named by its path from `root`, as a program Cargo builds names
/// it in a panic; by its own path outside `root`.
#[cfg(all(feature = "debugging", feature = "rust-import"))]
fn cargo_named(
    file: &rawr_runtime::diagnostic::Source,
    root: &std::path::Path,
) -> rawr_runtime::diagnostic::Source {
    std::path::Path::new(file.identity())
        .strip_prefix(root)
        .ok()
        .and_then(|relative| {
            rawr_runtime::diagnostic::Source::new(
                relative.to_string_lossy().into_owned(),
                file.text(),
            )
            .ok()
        })
        .unwrap_or_else(|| file.clone())
}

impl fmt::Debug for Bootstrap {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Bootstrap")
            .field("generation", &self.generation.id())
            .finish_non_exhaustive()
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Origin(error) => error.fmt(formatter),
            Self::Runtime(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Origin(error) => Some(error),
            Self::Runtime(error) => Some(error),
        }
    }
}
