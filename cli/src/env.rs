//! `rawr env`: which env a project resolves and builds in, and why
//! (D1153.4), and `rawr env local`, which gives a workspace a `.renv`.

use std::fmt;
use std::path::{Path, PathBuf};

use rawr_location::env::{self, Env, Local};

/// A Cargo project that `rawr env` was pointed at: the nearest directory at
/// or above the path asked about that holds a `Cargo.toml`.
#[derive(Debug)]
pub struct Project(PathBuf);

/// Why `rawr env` can't answer.
#[derive(Debug)]
pub enum Error {
    /// No directory at or above the path holds a `Cargo.toml`.
    NoProject(PathBuf),
    /// The `.renv` couldn't be created.
    Env(env::Error),
}

/// A project's env, as `rawr env` describes it.
pub struct Described {
    project: Project,
    env: Env,
}

/// What `rawr env local` did.
pub enum Made {
    /// It created the `.renv`.
    Created(Described),
    /// The `.renv` was there already. It kept its set and builds.
    Kept(Described),
}

impl Project {
    /// The project at or above `path`, which defaults to the current
    /// directory. A file names the directory that holds it.
    pub fn find(path: Option<&Path>) -> Result<Self, Error> {
        let given = path.unwrap_or(Path::new("."));
        let absolute = std::fs::canonicalize(given)
            .or_else(|_| std::path::absolute(given))
            .unwrap_or_else(|_| given.to_path_buf());
        absolute
            .ancestors()
            .find(|directory| directory.join("Cargo.toml").is_file())
            .map(|directory| Self(directory.to_path_buf()))
            .ok_or(Error::NoProject(absolute))
    }

    /// The project's env, under this process's variables and Rawr's home.
    #[must_use]
    pub fn describe(self) -> Described {
        let env = Env::with_home(&self.0, &env::home());
        Described { project: self, env }
    }

    /// Give the project's workspace a local env: a `.renv` at its root.
    pub fn make_local(self) -> Result<Made, Error> {
        let before = self.describe();
        let existed = before.renv().is_some();
        Env::create_local(&before.project.0).map_err(Error::Env)?;
        let after = before.project.describe();
        Ok(if existed {
            Made::Kept(after)
        } else {
            Made::Created(after)
        })
    }
}

impl Described {
    /// The `.renv` folder, when the env is one.
    #[must_use]
    pub fn renv(&self) -> Option<&Path> {
        match self.env.as_local() {
            Some(Local::Renv(renv)) => Some(renv),
            _ => None,
        }
    }
}

impl fmt::Display for Described {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let project = self.project.0.display();
        let directory = self.env.directory();
        match (self.env.as_local(), directory) {
            (Some(local), None) => {
                writeln!(formatter, "{project} is in a local env that Cargo places.")?;
                writeln!(formatter, "{local}")?;
                return write!(
                    formatter,
                    "No installed set seeds it, and it builds where Cargo is told."
                );
            }
            (Some(local), Some(directory)) => {
                writeln!(
                    formatter,
                    "{project} is in a local env, {}.",
                    directory.display()
                )?;
                writeln!(formatter, "{local}")?;
            }
            (None, directory) => {
                let directory = directory.map(Path::display);
                match directory {
                    Some(directory) => {
                        writeln!(formatter, "{project} is in the global env, {directory}.")?;
                    }
                    None => writeln!(formatter, "{project} is in the global env.")?,
                }
                let root = rawr_location::workspace_root(&self.project.0);
                writeln!(
                    formatter,
                    "Its workspace root {} has no `.renv`, and nothing places Cargo's output.",
                    root.display()
                )?;
            }
        }
        let installed = self.env.installed().map_or(0, |installed| installed.len());
        let packages = if installed == 1 {
            "package"
        } else {
            "packages"
        };
        write!(formatter, "Its installed set holds {installed} {packages}.")
    }
}

impl fmt::Display for Made {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (said, described) = match self {
            Self::Created(described) => ("Created", described),
            Self::Kept(described) => ("Kept", described),
        };
        if let Some(renv) = described.renv() {
            writeln!(formatter, "{said} {}.", renv.display())?;
        }
        write!(formatter, "{described}")
    }
}

impl fmt::Display for Error {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoProject(path) => {
                write!(formatter, "no `Cargo.toml` at or above {}", path.display())
            }
            Self::Env(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::NoProject(_) => None,
            Self::Env(error) => Some(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Made, Project};

    /// `rawr env local` in a member creates the workspace root's `.renv`
    /// with its `.gitignore`, and `rawr env` then names it.
    #[test]
    fn env_local_creates_a_renv_with_its_gitignore() {
        let root = std::env::temp_dir().join(format!("rawr-cli-env-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        fs::create_dir_all(root.join("member/src")).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"member\"]\n",
        )
        .unwrap();
        fs::write(
            root.join("member/Cargo.toml"),
            "[package]\nname = \"member\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        let root = fs::canonicalize(root).unwrap();
        let made = Project::find(Some(&root.join("member/src")))
            .unwrap()
            .make_local()
            .unwrap();
        assert!(matches!(made, Made::Created(_)));
        let renv = root.join(".renv");
        assert_eq!(fs::read_to_string(renv.join(".gitignore")).unwrap(), "*\n");
        let again = Project::find(Some(&root)).unwrap().make_local().unwrap();
        assert!(matches!(again, Made::Kept(_)));
        let described = Project::find(Some(&root.join("member")))
            .unwrap()
            .describe();
        assert_eq!(described.renv(), Some(renv.as_path()));
        let text = described.to_string();
        assert!(text.contains("is in a local env"), "{text}");
        assert!(text.contains("holds 0 packages"), "{text}");
        drop(fs::remove_dir_all(&root));
    }
}
