use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{Env, Error, Id};

/// A project's registration with its env: the wheels it reached, by which
/// the rawr half retires by reference (D1153.6, D1153.10). It lives at
/// `<env>/users/<digest of the project's path>`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Registration {
    project: PathBuf,
    text: String,
}

/// The directory in an env that holds its projects' registrations.
const USERS: &str = "users";
/// The format of a registration: bump it when its lines change.
const FORMAT: u32 = 1;

impl Registration {
    /// The registration of the project at `project`, which reached the
    /// wheels `wheels`, with each wheel's fields named by `keys`, a digest
    /// of what they were recorded from: the same project, wheels and keys
    /// register the same text.
    #[must_use]
    pub fn new<'a>(project: &Path, wheels: impl IntoIterator<Item = &'a Id>, keys: &str) -> Self {
        let project = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
        let wheels: BTreeSet<&Id> = wheels.into_iter().collect();
        let mut text = String::from(
            "# A project's wheels in this env, which keep them (D1153).\n\
             # Rawr writes this file.\n",
        );
        let _ = writeln!(text, "version\t{FORMAT}");
        let _ = writeln!(text, "project\t{}", project.display());
        let _ = writeln!(text, "keys\t{keys}");
        for wheel in wheels {
            let _ = writeln!(text, "wheel\t{}", wheel.as_str());
        }
        Self { project, text }
    }

    /// The wheels the registration names.
    pub fn wheels(&self) -> impl Iterator<Item = &str> {
        self.text
            .lines()
            .filter_map(|line| line.strip_prefix("wheel\t"))
    }

    fn name(&self) -> String {
        format!(
            "{:016x}",
            crate::fnv(self.project.as_os_str().as_encoded_bytes())
        )
    }
}

impl Env {
    /// The file of `registration`'s project in this env. `None` for a local
    /// env, which keeps no registrations.
    fn registration_file(&self, registration: &Registration) -> Option<PathBuf> {
        Some(self.directory()?.join(USERS).join(registration.name()))
    }

    /// Whether the env already holds `registration` as it is.
    pub fn is_registered(&self, registration: &Registration) -> Result<bool, Error> {
        let Some(file) = self.registration_file(registration) else {
            return Ok(false);
        };
        match fs::read_to_string(&file) {
            Ok(text) => Ok(text == registration.text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(Error::io("read", file, error)),
        }
    }

    /// Keep `registration` in the env, in place of its project's last one,
    /// with one atomic write. A local env keeps none.
    pub fn register(&self, registration: &Registration) -> Result<(), Error> {
        let Some(file) = self.registration_file(registration) else {
            return Ok(());
        };
        if let Some(users) = file.parent() {
            fs::create_dir_all(users).map_err(|error| Error::io("create", users, error))?;
        }
        super::atomic::write(&file, &registration.text)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Env, Id, Registration};

    #[test]
    fn a_project_registers_the_wheels_it_reached_once() {
        let root = std::env::temp_dir().join(format!("rawr-wheel-users-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        let project = root.join("app");
        fs::create_dir_all(&project).unwrap();
        let env = Env::global(&root.join("home"));
        let ids = [Id::new("b2").unwrap(), Id::new("a1").unwrap()];
        let registration = Registration::new(&project, &ids, "k");
        assert!(!env.is_registered(&registration).unwrap());
        env.register(&registration).unwrap();
        assert!(env.is_registered(&registration).unwrap());
        assert_eq!(registration.wheels().collect::<Vec<_>>(), ["a1", "b2"]);
        let other = Registration::new(&project, &ids, "other keys");
        assert!(!env.is_registered(&other).unwrap());
        let users = root.join("home/envs/global/users");
        assert_eq!(fs::read_dir(&users).unwrap().count(), 1);
        drop(fs::remove_dir_all(&root));
    }
}
