use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use super::{Error, Installed};

/// The env a project resolves and builds in: the global env in Rawr's
/// home, or a local one (D1153.4). A `.renv` folder is a local env with an
/// installed set and build directories of its own. A local env that
/// Cargo's own settings place has neither: no set seeds it, and it builds
/// where Cargo is told.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Env {
    place: Place,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Place {
    /// The global env's directory, `<home>/envs/global`.
    Global(PathBuf),
    Local(Local),
}

/// Why a project keeps a local env.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Local {
    /// The project's `.renv` folder, at its workspace root. It holds the
    /// env's installed set and its build directories, as the global env's
    /// directory does.
    Renv(PathBuf),
    /// A variable that places Cargo's output: `CARGO_TARGET_DIR`,
    /// `CARGO_BUILD_TARGET_DIR` or `CARGO_BUILD_BUILD_DIR`.
    Variable(&'static str),
    /// A Cargo config file of the project's own that sets
    /// `build.target-dir` or `build.build-dir`.
    Config(PathBuf),
}

/// The directory under Rawr's home that holds its envs.
const ENVS: &str = "envs";
/// The global env's name under [`ENVS`].
const GLOBAL: &str = "global";
/// A local env's folder at a workspace root, found as Python finds `.venv`.
const RENV: &str = ".renv";
/// The `.gitignore` Rawr writes in a `.renv` it creates, as `venv` does:
/// nothing in it is the project's source.
const GITIGNORE: &str = "*\n";
/// The variables that place Cargo's output for a project.
const VARIABLES: [&str; 3] = [
    "CARGO_TARGET_DIR",
    "CARGO_BUILD_TARGET_DIR",
    "CARGO_BUILD_BUILD_DIR",
];

impl Env {
    /// The env of `project`: local when its workspace root holds `.renv`,
    /// when `environment` sets a variable that places Cargo's output, or
    /// when a Cargo config file Cargo reads for it, other than the one in
    /// `cargo_home`, sets `build.target-dir` or `build.build-dir`. The
    /// global env in `home` otherwise.
    pub fn new<'a>(
        project: &Path,
        environment: impl Fn(&str) -> Option<&'a str>,
        cargo_home: Option<&Path>,
        home: &Path,
    ) -> Self {
        let renv = crate::workspace_root(project).join(RENV);
        if renv.is_dir() {
            return Self::local(Local::Renv(renv));
        }
        if let Some(variable) = VARIABLES
            .into_iter()
            .find(|variable| environment(variable).is_some_and(|value| !value.is_empty()))
        {
            return Self::local(Local::Variable(variable));
        }
        let cargo_home = cargo_home
            .map(|home| std::fs::canonicalize(home).unwrap_or_else(|_| home.to_path_buf()));
        let configs = project
            .ancestors()
            .map(|directory| directory.join(".cargo"))
            .filter(|directory| {
                cargo_home.as_deref().is_none_or(|home| {
                    std::fs::canonicalize(directory).map_or(true, |directory| directory != home)
                })
            })
            .flat_map(|directory| ["config.toml", "config"].map(|name| directory.join(name)));
        for config in configs {
            if ["target-dir", "build-dir"]
                .into_iter()
                .any(|key| crate::configured(&config, key).is_some())
            {
                return Self::local(Local::Config(config));
            }
        }
        Self::global(home)
    }

    /// [`Env::new`] for `project` under this process's variables and Cargo
    /// home, with Rawr's home `home`.
    #[must_use]
    pub fn with_home(project: &Path, home: &Path) -> Self {
        let variables: Vec<(String, String)> = VARIABLES
            .into_iter()
            .filter_map(|name| Some((name.to_owned(), std::env::var(name).ok()?)))
            .collect();
        Self::new(
            project,
            |key| {
                variables
                    .iter()
                    .find(|(name, _)| name == key)
                    .map(|(_, value)| value.as_str())
            },
            Some(&super::cargo_home()),
            home,
        )
    }

    /// The global env in the Rawr home `home`.
    #[must_use]
    pub fn global(home: &Path) -> Self {
        Self {
            place: Place::Global(global_directory(home)),
        }
    }

    const fn local(local: Local) -> Self {
        Self {
            place: Place::Local(local),
        }
    }

    /// Why the env is local, when it is.
    #[must_use]
    pub const fn as_local(&self) -> Option<&Local> {
        match &self.place {
            Place::Global(_) => None,
            Place::Local(local) => Some(local),
        }
    }

    /// The env's directory, which holds its installed set and its build
    /// directories: the global env's, or a `.renv` folder. `None` for a
    /// local env that Cargo's own settings place.
    #[must_use]
    pub fn directory(&self) -> Option<&Path> {
        match &self.place {
            Place::Global(directory) | Place::Local(Local::Renv(directory)) => Some(directory),
            Place::Local(Local::Variable(_) | Local::Config(_)) => None,
        }
    }

    /// Give the workspace of `project` a local env: a `.renv` folder at its
    /// workspace root, never at a member, with a `.gitignore` that ignores
    /// all of it and an empty installed set. A `.renv` that is there
    /// already keeps its set, and gains whichever of the two files it
    /// lacks.
    pub fn create_local(project: &Path) -> Result<Self, Error> {
        let renv = crate::workspace_root(project).join(RENV);
        fs::create_dir_all(&renv).map_err(|error| Error::io("create", &renv, error))?;
        let files = [
            (renv.join(".gitignore"), GITIGNORE.to_owned()),
            (
                renv.join(super::installed::FILE),
                Installed::default().render(),
            ),
        ];
        for (file, text) in files {
            let created = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&file);
            match created {
                Ok(mut created) => created
                    .write_all(text.as_bytes())
                    .map_err(|error| Error::io("write", &file, error))?,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(Error::io("create", &file, error)),
            }
        }
        Ok(Self::local(Local::Renv(renv)))
    }
}

impl fmt::Display for Local {
    /// Why the env is local, as a sentence.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Renv(renv) => {
                let root = renv.parent().unwrap_or(renv);
                write!(
                    formatter,
                    "Its workspace root {} holds `{RENV}`.",
                    root.display()
                )
            }
            Self::Variable(variable) => write!(formatter, "`{variable}` is set."),
            Self::Config(config) => write!(
                formatter,
                "{} sets `build.target-dir` or `build.build-dir`.",
                config.display()
            ),
        }
    }
}

/// The global env's directory in the Rawr home `home`.
pub(super) fn global_directory(home: &Path) -> PathBuf {
    home.join(ENVS).join(GLOBAL)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{Env, Local};

    fn project(name: &str) -> PathBuf {
        let root =
            std::env::temp_dir().join(format!("rawr-env-local-{name}-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        root
    }

    fn env(project: &Path, variables: &[(&str, &str)]) -> Env {
        let home = project.join("home");
        Env::new(
            project,
            |key| {
                variables
                    .iter()
                    .find(|(name, _)| *name == key)
                    .map(|(_, value)| *value)
            },
            Some(&project.join("cargo-home")),
            &home,
        )
    }

    #[test]
    fn a_renv_a_placing_variable_or_a_project_config_makes_a_project_local() {
        let plain = project("plain");
        assert_eq!(env(&plain, &[]).as_local(), None);
        assert_eq!(env(&plain, &[("CARGO_TARGET_DIR", "")]).as_local(), None);
        let locals = [
            "CARGO_TARGET_DIR",
            "CARGO_BUILD_TARGET_DIR",
            "CARGO_BUILD_BUILD_DIR",
        ]
        .into_iter()
        .filter(|variable| {
            env(&plain, &[(variable, "elsewhere")]).as_local() == Some(&Local::Variable(variable))
        })
        .count();
        assert_eq!(locals, 3);

        let configured = project("configured");
        fs::create_dir_all(configured.join(".cargo")).unwrap();
        fs::write(
            configured.join(".cargo/config.toml"),
            "[build]\nbuild-dir = \"b\"\n",
        )
        .unwrap();
        assert_eq!(
            env(&configured, &[]).as_local(),
            Some(&Local::Config(configured.join(".cargo/config.toml")))
        );

        let renv = project("renv");
        fs::create_dir_all(renv.join(".renv")).unwrap();
        assert_eq!(
            env(&renv, &[]).as_local(),
            Some(&Local::Renv(renv.join(".renv")))
        );
        assert_eq!(
            env(&renv, &[]).directory(),
            Some(renv.join(".renv").as_path())
        );
    }

    /// `.renv` counts only at the workspace root: a member's is ignored,
    /// and a member is in the root's.
    #[test]
    fn only_the_workspace_root_s_renv_counts() {
        let root = project("workspace");
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"member\"]\n",
        )
        .unwrap();
        let member = root.join("member");
        fs::create_dir_all(member.join(".renv")).unwrap();
        fs::write(
            member.join("Cargo.toml"),
            "[package]\nname = \"member\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        assert_eq!(env(&member, &[]).as_local(), None);
        assert_eq!(env(&root, &[]).as_local(), None);
        fs::create_dir_all(root.join(".renv")).unwrap();
        let renvs = [&member, &root]
            .into_iter()
            .filter(|project| env(project, &[]).directory() == Some(root.join(".renv").as_path()))
            .count();
        assert_eq!(renvs, 2);
    }

    /// `rawr env local` in a member makes the workspace root's `.renv`,
    /// with a `.gitignore` of `*` and an empty set, and a second run keeps
    /// what the first wrote.
    #[test]
    fn creating_a_local_env_writes_its_gitignore_at_the_workspace_root() {
        let root = project("create");
        fs::write(
            root.join("Cargo.toml"),
            "[workspace]\nmembers = [\"member\"]\n",
        )
        .unwrap();
        let member = root.join("member");
        fs::create_dir_all(&member).unwrap();
        let created = Env::create_local(&member).unwrap();
        let renv = root.join(".renv");
        assert_eq!(created.as_local(), Some(&Local::Renv(renv.clone())));
        assert_eq!(fs::read_to_string(renv.join(".gitignore")).unwrap(), "*\n");
        assert_eq!(created.installed().unwrap().len(), 0);
        assert!(!member.join(".renv").exists());
        fs::write(renv.join(".gitignore"), "*\n!keep\n").unwrap();
        Env::create_local(&root).unwrap();
        assert_eq!(
            fs::read_to_string(renv.join(".gitignore")).unwrap(),
            "*\n!keep\n"
        );
        let entries = fs::read_dir(&renv).unwrap().count();
        assert_eq!(entries, 2, "the `.gitignore` and `installed.lock`");
    }

    #[test]
    fn the_cargo_home_s_own_config_keeps_a_project_global() {
        let root = project("home-config");
        let cargo_home = root.join(".cargo");
        fs::create_dir_all(&cargo_home).unwrap();
        fs::write(
            cargo_home.join("config.toml"),
            "[build]\ntarget-dir = \"t\"\n",
        )
        .unwrap();
        let env = Env::new(&root, |_| None, Some(&cargo_home), &root.join("home"));
        assert_eq!(
            env.directory(),
            Some(root.join("home/envs/global").as_path())
        );
    }
}
