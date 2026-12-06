//! Where a runner build compiles (D1153.3): its env's build directory for
//! the project's toolchain generation, the global env's, which every
//! project in it shares, or a `.renv`'s; or the project's own, for a local
//! env that Cargo's settings place.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use rawr_location::env::{BuildDir, Env, Generation};
use sha2::{Digest as _, Sha256};

use crate::node;

/// The Cargo build directory a runner build compiles in.
pub(super) enum Directory {
    /// The env's, global or a `.renv`'s, for the project's generation.
    Env(BuildDir),
    /// The project's own, the one `cargo build` uses: a local env's that
    /// Cargo's settings place, or a project's whose compiler isn't known.
    Project(PathBuf),
}

/// The profile a runner builds with: Cargo's default, as its build names
/// none.
const PROFILE: &str = "dev";

impl Directory {
    /// The directory of the runner build of `context`'s project with the
    /// compiler its Cargo selects, whose `rustc -vV` is `version`, and the
    /// variables
    /// `environment`, which hold the flags the build passes: its env's for
    /// their generation, the rustc commit, the effective rustflags and the
    /// profile, unless Cargo's settings place the project's env.
    pub(super) fn new(
        context: &crate::context::Context,
        version: Option<&str>,
        environment: &[(OsString, OsString)],
    ) -> Self {
        let home = rawr_location::env::home_in(context.cargo_home());
        let env = Env::new(
            context.project(),
            |key| context.environment().value_of(key),
            Some(context.cargo_home()),
            &home,
        );
        let shared = version.and_then(|version| {
            let flags = rustflags(context, environment);
            BuildDir::new(&env, &Generation::new(version, &flags, PROFILE))
        });
        match shared {
            Some(build) => Self::Env(build),
            None => Self::Project(crate::location::build_directory(
                context.project(),
                context.environment(),
            )),
        }
    }

    pub(super) fn path(&self) -> &Path {
        match self {
            Self::Env(build) => build.as_path(),
            Self::Project(path) => path,
        }
    }

    /// Hold the directory for the runner build of `context`'s project,
    /// across its Cargo run and its reads of what Cargo wrote.
    ///
    /// Interim (D1153.10): every runner build in a generation holds its
    /// lock, so two projects' runner builds in one generation take turns,
    /// and a save that rebuilds the runner waits for another project's
    /// build too. Floors by digest (D1153.5) end the wait for saves and
    /// pieces.
    pub(super) fn lock(
        &self,
        context: &crate::context::Context,
    ) -> Result<crate::blocking::Exclusive, node::Error> {
        let (locked, path) = match self {
            Self::Env(build) => (
                crate::deps::generations::lock(build, context.project()),
                build.as_path().to_path_buf(),
            ),
            Self::Project(_) => (
                crate::deps::lock(context.rawr(), context.project()),
                context.rawr().join("build.lock"),
            ),
        };
        locked.map_err(|source| node::Error::Io {
            operation: "lock the runner's Cargo build directory",
            path,
            source,
        })
    }

    /// What tells the runner packages of `context`'s project apart from
    /// every other project's that builds in this directory: its keyed path
    /// in an env's ([`rawr_location::keyed_path`]), else its Rawr
    /// directory's path in a shared target directory
    /// ([`rawr_location::shared_path`]). `None` for a workspace root's
    /// runner in its own target directory, which no other project's
    /// shares.
    pub(super) fn keyed(&self, context: &crate::context::Context) -> Option<PathBuf> {
        match self {
            Self::Env(_) => Some(rawr_location::keyed_path(context.project())),
            Self::Project(_) => rawr_location::shared_path(context.rawr(), context.project()),
        }
    }
}

/// The runner's version for a project that `shared` tells apart from the
/// others in its build directory ([`Directory::keyed`]): `0.0.0+<digest>`
/// of it. Cargo keys a package that roots its own workspace by its name and
/// version alone, so without a version of its own a workspace member's
/// runner (#1421), or a runner of any project that shares the build
/// directory (#1984, D1153.3), would take another's build scripts and units
/// as its own, and with them the runtime they link.
pub(super) fn runner_version(shared: &Path) -> String {
    let digest = Sha256::digest(shared.as_os_str().as_encoded_bytes());
    let mut version = String::from("0.0.0+");
    for byte in &digest[..8] {
        version.push_str(&format!("{byte:02x}"));
    }
    version
}

/// The rustflags Cargo passes the runner's units under `environment`
/// ([`rawr_location::env::rustflags`]): the floor's encoded ones when it
/// set them.
fn rustflags(
    context: &crate::context::Context,
    environment: &[(OsString, OsString)],
) -> Vec<String> {
    let value = |name: &str| {
        environment
            .iter()
            .find(|(key, _)| key.to_str() == Some(name))
            .and_then(|(_, value)| value.to_str())
    };
    rawr_location::env::rustflags(
        context.project(),
        value,
        Some(context.cargo_home()),
        context.target(),
        &[],
    )
}

#[cfg(test)]
mod tests;
