use std::path::{Path, PathBuf};

use super::Env;

/// One toolchain generation of an env's build directory: the units Cargo
/// builds with one rustc commit, one set of rustflags and one profile
/// (D1153.3).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Generation {
    name: Box<str>,
}

/// The directory that holds an env's compiled units for one
/// [`Generation`]: `<env>/build/<generation>`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BuildDir(PathBuf);

/// The directory in an env that holds its build directories.
const BUILD: &str = "build";

impl Generation {
    /// The generation of the rustc commit `commit`, the rustflags
    /// `rustflags` and the Cargo profile `profile`, named
    /// `<profile>-<digest>`.
    #[must_use]
    pub fn new(commit: &str, rustflags: &[String], profile: &str) -> Self {
        let mut bytes = Vec::from(commit.as_bytes());
        for flag in rustflags {
            bytes.push(0);
            bytes.extend_from_slice(flag.as_bytes());
        }
        let digest = crate::fnv(&bytes);
        Self {
            name: format!("{profile}-{digest:016x}").into(),
        }
    }

    /// The generation's directory name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.name
    }
}

impl BuildDir {
    /// `env`'s build directory for `generation`. `None` for a local env,
    /// whose build directory is the project's own.
    #[must_use]
    pub fn new(env: &Env, generation: &Generation) -> Option<Self> {
        let directory = env.directory()?;
        Some(Self(directory.join(BUILD).join(generation.as_str())))
    }

    /// The directory's path.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{BuildDir, Env, Generation};

    #[test]
    fn a_generation_differs_with_its_flags_and_lives_under_the_global_env() {
        let plain = Generation::new("abc", &[], "dev");
        let flagged = Generation::new("abc", &["--cfg=x".to_owned()], "dev");
        assert_ne!(plain, flagged);
        assert!(plain.as_str().starts_with("dev-"));
        let env = Env::global(Path::new("/home"));
        let directory = BuildDir::new(&env, &plain).unwrap();
        assert_eq!(
            directory.as_path().parent(),
            Some(Path::new("/home/envs/global/build"))
        );
    }
}
