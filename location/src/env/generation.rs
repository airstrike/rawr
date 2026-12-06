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

/// The lock in a build directory that each of rawr's builds there holds,
/// and that retiring the directory takes alone.
const LOCK: &str = "rawr-build.lock";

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

    /// The generation a build directory's name `name` gives, when it is
    /// one: `<profile>-<16 hex digits>`.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        let (profile, digest) = name.rsplit_once('-')?;
        let digest_shaped =
            digest.len() == 16 && digest.bytes().all(|byte| byte.is_ascii_hexdigit());
        let profile_shaped = !profile.is_empty() && !profile.starts_with('.');
        (profile_shaped && digest_shaped).then(|| Self { name: name.into() })
    }

    /// The generation's directory name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.name
    }

    /// The Cargo profile its units are built with.
    #[must_use]
    pub fn profile(&self) -> &str {
        self.name
            .rsplit_once('-')
            .map_or(&*self.name, |(profile, _)| profile)
    }
}

impl BuildDir {
    /// `env`'s build directory for `generation`: the global env's or a
    /// `.renv`'s. `None` for a local env that Cargo's settings place,
    /// which builds where Cargo is told.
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

    /// The lock each of rawr's builds in the directory holds, and that
    /// retiring it takes alone.
    #[must_use]
    pub fn lock_path(&self) -> PathBuf {
        self.0.join(LOCK)
    }

    /// The generation the directory holds.
    #[must_use]
    pub fn generation(&self) -> Option<Generation> {
        Generation::parse(self.0.file_name()?.to_str()?)
    }

    /// Every build directory of the env that holds this one, this one
    /// among them.
    #[must_use]
    pub fn siblings(&self) -> Vec<Self> {
        self.0.parent().map_or_else(Vec::new, Self::in_directory)
    }

    /// Every build directory of the global env in the Rawr home `home`.
    #[must_use]
    pub fn all(home: &Path) -> Vec<Self> {
        Self::in_directory(&super::locality::global_directory(home).join(BUILD))
    }

    /// The build directories in `directory`, an env's [`BUILD`], each named
    /// by its generation.
    fn in_directory(directory: &Path) -> Vec<Self> {
        let Ok(entries) = std::fs::read_dir(directory) else {
            return Vec::new();
        };
        let mut directories: Vec<Self> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter(|entry| {
                entry
                    .file_name()
                    .to_str()
                    .and_then(Generation::parse)
                    .is_some()
            })
            .map(|entry| Self(entry.path()))
            .collect();
        directories.sort_by(|left, right| left.0.cmp(&right.0));
        directories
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
        assert_eq!(directory.generation(), Some(plain.clone()));
        assert_eq!(plain.profile(), "dev");
    }

    /// A generation's name is its profile, which may hold dashes, and a
    /// digest; any other directory in an env's build directory is none.
    #[test]
    fn a_generation_parses_from_its_name_alone() {
        let custom = Generation::new("abc", &[], "release-lto");
        assert_eq!(Generation::parse(custom.as_str()), Some(custom.clone()));
        assert_eq!(custom.profile(), "release-lto");
        let unnamed = [
            ".retired-dev-0123456789abcdef",
            "dev",
            "dev-xyz",
            "-0123456789abcdef",
        ];
        let parsed = unnamed
            .into_iter()
            .filter(|name| Generation::parse(name).is_some())
            .count();
        assert_eq!(parsed, 0, "none of them is `<profile>-<16 hex digits>`");
    }
}
