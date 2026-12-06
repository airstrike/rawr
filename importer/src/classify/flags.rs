//! What a project's units compile with that their compiler units don't
//! name, which keys a crate's classification records (D1153.7).

// A classification keeps its records only where it reads rustc's sidecars.
#![cfg(feature = "rustc-driver")]

use std::path::PathBuf;

use rawr_import_vocabulary::api::identity::Package;

/// The project's effective rustflags and the profile its units compile
/// with, whose package overrides set some crates' flags apart.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Flags {
    /// The effective rustflags, one per line.
    rustflags: Box<str>,
    profile: rawr_location::env::Profile,
    /// The workspace root, whose path packages are its members.
    workspace: PathBuf,
}

impl Flags {
    /// The `rustflags`, one per line, and `profile` of the workspace whose
    /// root is `workspace`.
    pub(crate) fn new(
        rustflags: Box<str>,
        profile: rawr_location::env::Profile,
        workspace: PathBuf,
    ) -> Self {
        Self {
            rustflags,
            profile,
            workspace,
        }
    }

    /// What `package`'s crate compiles with: the rustflags, then the debug
    /// assertions, overflow checks and panic strategy its profile sets for
    /// it, one per line. A path package under the workspace root is a
    /// member, which no `package."*"` override reaches.
    pub(crate) fn of(&self, package: &Package) -> String {
        let member = package
            .source()
            .strip_prefix("path+file://")
            .map(|directory| directory.split('#').next().unwrap_or(directory))
            .is_some_and(|directory| PathBuf::from(directory).starts_with(&self.workspace));
        let mut flags = String::from(&*self.rustflags);
        for flag in self.profile.package(package.name(), member).flags() {
            if !flags.is_empty() {
                flags.push('\n');
            }
            flags.push_str(&flag);
        }
        flags
    }
}
