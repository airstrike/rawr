//! A crate's own interpreter (#1387): the generated bindings of the
//! crate's dependencies, installed once in an engine, and a marked file
//! loaded against them, which runs in this process and reloads in it.
//!
//! The bindings are the ones `rawr-import` generates for a runner: each
//! native call the program makes, adapted to the crate that defines it,
//! linked into the same binary as the crate's own code (D608: one iced per
//! project, built by Cargo). Whatever links them implements [`Bindings`]:
//! the runner rawr-import builds does, and `?play`'s universe runner serves
//! each snippet through a [`Universe`] (#434, #515).
//!
//! A [`Universe`] compiles a [`Program`] against those bindings. The
//! program runs on the thread that loaded it, which owns it from then on,
//! as the process's main thread owns a program `rawr run` runs (D533). A
//! [`Reloader`] compiles a new text on any thread, against the same
//! engine, and offers it to that thread, which takes it at its next call
//! from native code into script code (D553.3). Each reload says what it did
//! as an [`Outcome`], with the words `rawr-reload` uses: `queued`,
//! `swapped`, `failed` and `restarting`.
//!
//! A native call the bindings don't cover is the program's compile error,
//! where the program makes it, as on `?play`: the bindings cover what the
//! program called when they were generated.

#[cfg(target_arch = "wasm32")]
pub mod browser;
#[cfg(all(target_arch = "wasm32", feature = "browser-debugger"))]
pub mod debugger;
mod error;
mod outcome;
mod program;
mod runner;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::path::{Path, PathBuf};

pub use error::Error;
pub use outcome::Outcome;
pub use program::{Program, Reloader};
pub use runner::set;

use crate::package;
use crate::package::import::resident;
use rawr_runtime::host::facade::Definition;
use rawr_runtime::host::runtime::Registry;
use rawr_runtime::{host, Access};

/// The generated bindings a binary links: what installs them in an engine
/// and binds their runtime. A generated runner implements it over its own
/// adapters.
pub trait Bindings {
    /// A new engine with the bindings installed, whose programs may reach
    /// `access` (D683.4), owned with the native metadata they were
    /// installed from, and the facades the runtime binds.
    ///
    /// # Errors
    ///
    /// Returns the error installing the bindings gave.
    fn engine(&self, access: Access) -> std::io::Result<(resident::Owner, Box<[Definition]>)>;

    /// The runtime that binds the facades `owner`'s engine was given,
    /// which each generation the engine compiles binds a generation of
    /// (D475.2).
    ///
    /// # Errors
    ///
    /// Returns the error binding the runtime gave.
    fn runtime(
        &self,
        owner: &resident::Owner,
        definitions: &[Definition],
    ) -> Result<Registry, host::runtime::Error>;
}

/// Generated bindings installed in an engine with their runtime bound: what
/// every program it loads compiles against. Made once, as `?play`'s server
/// makes it before it forks for each snippet (#515).
///
/// The program it loads last is the one this thread runs: native code's
/// calls reach one program at a time.
pub struct Universe {
    owner: resident::Owner,
    /// The runtime the first program binds. Each later one binds a next
    /// generation of it.
    runtime: RefCell<Option<Registry>>,
    /// The debugger its programs run under, when one is attached.
    #[cfg(feature = "browser-debugger")]
    inspector: Option<crate::inspect::Inspector>,
}

impl Universe {
    /// Install `bindings` in a new engine and bind their runtime. Its
    /// programs may reach `access`: [`Access::all`] for a program that runs
    /// as Cargo builds it, less for one that isn't the user's own.
    ///
    /// # Errors
    ///
    /// Returns the error installing or binding the bindings gave.
    pub fn new(bindings: &dyn Bindings, access: Access) -> Result<Self, Error> {
        let (owner, definitions) = bindings.engine(access).map_err(Error::Install)?;
        let runtime = bindings
            .runtime(&owner, &definitions)
            .map_err(Error::Runtime)?;
        Ok(Self {
            owner,
            runtime: RefCell::new(Some(runtime)),
            #[cfg(feature = "browser-debugger")]
            inspector: None,
        })
    }

    /// Load the marked file at `path` with its package: the `Cargo.toml`
    /// nearest above it, whose dependencies its `use`s name, and the Rust
    /// files beside and below it, which its `mod`s may name. It compiles
    /// against the bindings, its top-level items are evaluated, and this
    /// thread owns it from now on.
    ///
    /// # Errors
    ///
    /// Returns the error reading its files gave, or the program's compile
    /// error, rendered as rustc renders it.
    pub fn load(&self, path: impl AsRef<Path>) -> Result<Program, Error> {
        let sources = program::Sources::read(path.as_ref())?;
        Program::load(self, sources)
    }

    /// The program whose crate root at `entry` holds `text`, with `files`
    /// for the rest of its package, such as its `Cargo.toml`: one that
    /// isn't on disk, as a `?play` snippet isn't. [`Reloader::reload`]
    /// rereads nothing for it, and [`Reloader::replace`] gives it new text.
    ///
    /// # Errors
    ///
    /// Returns the program's compile error, rendered as rustc renders it.
    pub fn program(
        &self,
        entry: PathBuf,
        text: impl Into<Box<str>>,
        files: Vec<(PathBuf, Box<str>)>,
    ) -> Result<Program, Error> {
        Program::load(self, program::Sources::given(entry, text.into(), files))
    }

    /// The program [`Universe::program`] loads, its `cfg(..)`s reading
    /// `features`: the features and options Cargo resolved for its package
    /// where it really builds, as a page's package is built for wasm32.
    ///
    /// # Errors
    ///
    /// Returns the program's compile error, rendered as rustc renders it.
    pub fn program_with_features(
        &self,
        entry: PathBuf,
        text: impl Into<Box<str>>,
        files: Vec<(PathBuf, Box<str>)>,
        features: rawr_runtime::features::Enabled,
    ) -> Result<Program, Error> {
        let sources = program::Sources::given(entry, text.into(), files).with_features(features);
        Program::load(self, sources)
    }

    /// Send what every program it loads prints to `output`, as
    /// [`Engine::on_output`] does, which a page shows (#1395). Set before
    /// the first program loads, while the engine is the universe's alone;
    /// `false` once a program shares it.
    pub fn on_output(
        &mut self,
        output: impl Fn(rawr_runtime::Output, &str) + Send + Sync + 'static,
    ) -> bool {
        self.owner
            .engine_mut()
            .map(|engine| engine.on_output(output))
            .is_some()
    }

    /// Run every program it loads under `inspector`, from its start: each
    /// generation compiled keeps what reading and evaluating need, and
    /// places its steps for the inspector once it is the one that runs.
    /// Attach before the first program loads, while the engine is the
    /// universe's alone; `false` once a program shares it.
    #[cfg(feature = "browser-debugger")]
    pub fn attach(&mut self, inspector: crate::inspect::Inspector) -> bool {
        let Some(engine) = self.owner.engine_mut() else {
            return false;
        };
        inspector.attach(engine);
        self.inspector = Some(inspector);
        true
    }

    /// The runtime the next program loaded binds: the first one, and a
    /// next generation of it for each one after.
    fn bind_runtime(&self) -> Option<Registry> {
        self.runtime.borrow_mut().take()
    }
}

/// The files [`Universe::load`] reads for the marked file at `path`: the
/// `Cargo.toml` nearest above it and the Rust files beside and below it,
/// in path order. A caller that runs the program somewhere else, as a
/// page does, hands it these as [`Universe::program`]'s files.
///
/// # Errors
///
/// Returns the error reading a file gave.
pub fn package_files(path: &Path) -> Result<Vec<(PathBuf, Box<str>)>, Error> {
    program::Sources::read(path).map(program::Sources::into_files)
}

/// Compile `snapshot` against `owner`'s bindings alone, as a universe
/// runner compiles a snippet: a native call they don't cover is
/// [`Error::Uncovered`], at the place the program makes it.
fn compile(
    owner: &resident::Owner,
    snapshot: &package::snapshot::Snapshot,
) -> Result<crate::reload::Candidate, Error> {
    match owner
        .covered(snapshot, None, false)
        .map_err(Error::compile)?
    {
        Ok(compiled) => {
            let (candidate, _, _) = compiled.into_parts();
            Ok(candidate)
        }
        Err(unbound) => Err(Error::Uncovered(Box::new(unbound.error()))),
    }
}
