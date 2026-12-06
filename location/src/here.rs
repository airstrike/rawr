//! Where a project's Rawr products live under the process's own
//! environment: the variables it runs with and the Cargo home they name.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

/// How many times this process resolved a project's Rawr directory.
static RESOLVED: AtomicUsize = AtomicUsize::new(0);

/// How many times this process resolved a project's Rawr directory
/// ([`rawr_directory`](crate::rawr_directory)), for `RAWR_VERBOSE`'s
/// account of a save.
#[must_use]
pub fn resolutions() -> usize {
    RESOLVED.load(Ordering::Relaxed)
}

/// Count one resolution of a project's Rawr directory.
pub(crate) fn resolved_one() {
    RESOLVED.fetch_add(1, Ordering::Relaxed);
}

/// [`rawr_directory`](crate::rawr_directory) for `project` under the
/// process's own environment, for the files a command keeps beside the
/// store: the runner cache, the crate demand and the progress estimate.
#[must_use]
pub fn rawr_directory_here(project: &Path) -> PathBuf {
    let variables = Variables::capture();
    let project = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    crate::rawr_directory(
        &project,
        |key| variables.value(key),
        variables.cargo_home().as_deref(),
    )
}

/// The directories builds write for `project`, under the process's own
/// environment: its Cargo target directory, which holds `<target>/rawr`,
/// and its build directory when Cargo keeps intermediates elsewhere.
/// Nothing under them is a program input: a change there is a build's own
/// write, never a save.
#[must_use]
pub fn outputs_here(project: &Path) -> Box<[PathBuf]> {
    let project = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
    let variables = Variables::capture();
    let value = |key: &str| variables.value(key);
    let cargo_home = variables.cargo_home();
    let target = crate::target_directory(&project, value, cargo_home.as_deref());
    let build = crate::build_directory(&project, value, cargo_home.as_deref());
    let mut outputs = vec![target];
    if !build.starts_with(&outputs[0]) {
        outputs.push(build);
    }
    // A project kept inside a configured target directory is still its
    // own input.
    outputs.retain(|output| !project.starts_with(output));
    outputs.into_boxed_slice()
}

/// The directories Cargo unpacks registry and git dependencies into under
/// the process's own Cargo home: `registry/src` and `git/checkouts`. Their
/// sources never change while a program runs; a changed dependency is a
/// new directory there, which a changed `Cargo.lock` names.
#[must_use]
pub fn checkouts_here() -> Box<[PathBuf]> {
    let Some(home) = Variables::capture().cargo_home() else {
        return Box::default();
    };
    let home = fs::canonicalize(&home).unwrap_or(home);
    Box::from([home.join("registry/src"), home.join("git/checkouts")])
}

/// The process's environment variables whose names and values are Unicode,
/// as Cargo reads its configuration from them.
struct Variables {
    values: Vec<(String, String)>,
}

impl Variables {
    fn capture() -> Self {
        Self {
            values: std::env::vars_os()
                .filter_map(|(key, value)| {
                    Some((key.into_string().ok()?, value.into_string().ok()?))
                })
                .collect(),
        }
    }

    fn value(&self, key: &str) -> Option<&str> {
        self.values
            .iter()
            .find_map(|(name, value)| (name == key).then_some(value.as_str()))
    }

    /// The Cargo home these variables name: `CARGO_HOME`, else
    /// `$HOME/.cargo`, absolute and without `.` or `..`, or `None` for
    /// neither or a path that leaves the filesystem's root.
    fn cargo_home(&self) -> Option<PathBuf> {
        let path = match self.value("CARGO_HOME") {
            Some(home) => PathBuf::from(home),
            None => Path::new(self.value("HOME")?).join(".cargo"),
        };
        let absolute = if path.is_absolute() {
            path
        } else {
            std::env::current_dir().ok()?.join(path)
        };
        let mut normalized = PathBuf::new();
        for component in absolute.components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => {
                    if !normalized.pop() {
                        return None;
                    }
                }
                _ => normalized.push(component),
            }
        }
        Some(crate::resolved(&normalized))
    }
}
