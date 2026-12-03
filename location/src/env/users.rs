use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{Error, Id};

/// The registry of the projects that reached wheels, shared by every env:
/// `<home>/envs/global/users` (D1153.10). The rawr half is shared machine
/// wide, so a project in a local env registers here too.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Registry {
    pub(super) home: PathBuf,
    directory: PathBuf,
}

/// A project's registration: the wheels it reached, each with its Cargo
/// package id, by which the rawr half retires by reference (D1153.6,
/// D1153.10), and the key of its runner's prepared set, which is retired
/// once no registration names it. It lives at
/// `<registry>/<digest of the project's path>`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Registration {
    project: PathBuf,
    local: bool,
    keys: Box<str>,
    prepared: Option<Box<str>>,
    wheels: BTreeMap<Id, Box<str>>,
    text: String,
}

/// The registry's directory under the global env's.
const USERS: &str = "users";
/// The format of a registration: bump it when its lines change. Format 2
/// names each wheel's package and whether the project's env is local. Its
/// `prepared` line is optional: a registration without one names no
/// prepared set.
const FORMAT: u32 = 2;

impl Registration {
    /// The registration of the project at `project`, which reached the
    /// wheels `wheels`, each with its Cargo package id, in a local env when
    /// `local`, with each wheel's fields named by `keys`, a digest of what
    /// they were recorded from: the same project, wheels and keys register
    /// the same text.
    #[must_use]
    pub fn new<'a>(
        project: &Path,
        wheels: impl IntoIterator<Item = (&'a Id, &'a str)>,
        keys: &str,
        local: bool,
    ) -> Self {
        let project = fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf());
        let wheels: BTreeMap<Id, Box<str>> = wheels
            .into_iter()
            .filter(|(_, package)| plain(package))
            .map(|(id, package)| (id.clone(), package.into()))
            .collect();
        let mut registration = Self {
            project,
            local,
            keys: if plain(keys) { keys } else { "" }.into(),
            prepared: None,
            wheels,
            text: String::new(),
        };
        registration.text = registration.render();
        registration
    }

    /// This registration naming `key` as its runner's prepared set's key.
    /// A key that isn't lowercase hex isn't kept.
    #[must_use]
    pub fn with_prepared(mut self, key: &str) -> Self {
        self.prepared = Id::new(key).is_some().then(|| key.into());
        self.text = self.render();
        self
    }

    fn render(&self) -> String {
        let mut text = String::from(
            "# A project's wheels, which keep them (D1153).\n\
             # Rawr writes this file.\n",
        );
        let _ = writeln!(text, "version\t{FORMAT}");
        let _ = writeln!(text, "project\t{}", self.project.display());
        let env = if self.local { "local" } else { "global" };
        let _ = writeln!(text, "env\t{env}");
        let _ = writeln!(text, "keys\t{}", self.keys);
        if let Some(prepared) = &self.prepared {
            let _ = writeln!(text, "prepared\t{prepared}");
        }
        for (wheel, package) in &self.wheels {
            let _ = writeln!(text, "wheel\t{}\t{package}", wheel.as_str());
        }
        text
    }

    /// The registration `text` holds: `None` when it is of another format
    /// or names no project.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let mut lines = text.lines().filter(|line| !line.starts_with('#'));
        if lines.next() != Some(format!("version\t{FORMAT}").as_str()) {
            return None;
        }
        let (mut project, mut local, mut wheels) = (None, false, BTreeMap::new());
        let (mut keys, mut prepared) = (Box::default(), None);
        for line in lines {
            let mut fields = line.split('\t');
            match (fields.next(), fields.next(), fields.next()) {
                (Some("project"), Some(path), None) => project = Some(PathBuf::from(path)),
                (Some("env"), Some(env), None) => local = env == "local",
                (Some("keys"), Some(digest), None) => keys = digest.into(),
                (Some("prepared"), Some(key), None) if Id::new(key).is_some() => {
                    prepared = Some(key.into());
                }
                (Some("wheel"), Some(id), Some(package)) => {
                    if let Some(id) = Id::new(id) {
                        wheels.insert(id, package.into());
                    }
                }
                _ => {}
            }
        }
        Some(Self {
            project: project?,
            local,
            keys,
            prepared,
            wheels,
            text: text.to_owned(),
        })
    }

    /// The project's path.
    #[must_use]
    pub fn project(&self) -> &Path {
        &self.project
    }

    /// Whether the project's env is local.
    #[must_use]
    pub const fn is_local(&self) -> bool {
        self.local
    }

    /// The key of the runner's prepared set the registration names.
    #[must_use]
    pub fn prepared(&self) -> Option<&str> {
        self.prepared.as_deref()
    }

    /// The wheels the registration names, each with its Cargo package id.
    pub fn wheels(&self) -> impl Iterator<Item = (&Id, &str)> {
        self.wheels.iter().map(|(id, package)| (id, &**package))
    }

    /// Whether the registration names the wheel `id`.
    #[must_use]
    pub fn holds(&self, id: &Id) -> bool {
        self.wheels.contains_key(id)
    }

    fn name(&self) -> String {
        format!(
            "{:016x}",
            crate::fnv(self.project.as_os_str().as_encoded_bytes())
        )
    }
}

impl Registry {
    /// The registry in Rawr's home `home`.
    #[must_use]
    pub fn new(home: &Path) -> Self {
        Self {
            home: home.to_path_buf(),
            directory: super::locality::global_directory(home).join(USERS),
        }
    }

    fn file(&self, registration: &Registration) -> PathBuf {
        self.directory.join(registration.name())
    }

    /// Whether the registry already holds `registration` as it is.
    pub fn is_registered(&self, registration: &Registration) -> Result<bool, Error> {
        let file = self.file(registration);
        match fs::read_to_string(&file) {
            Ok(text) => Ok(text == registration.text),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(Error::io("read", file, error)),
        }
    }

    /// Keep `registration` in place of its project's last one, with one
    /// atomic write. The one it replaced, when it was of this format.
    pub fn register(&self, registration: &Registration) -> Result<Option<Registration>, Error> {
        let file = self.file(registration);
        let replaced = fs::read_to_string(&file)
            .ok()
            .and_then(|text| Registration::parse(&text));
        fs::create_dir_all(&self.directory)
            .map_err(|error| Error::io("create", &self.directory, error))?;
        super::atomic::write(&file, &registration.text)?;
        Ok(replaced)
    }

    /// Every registration the registry holds, with its file. One that
    /// can't be read or is of another format is left out.
    #[must_use]
    pub fn registrations(&self) -> Vec<(PathBuf, Registration)> {
        let Ok(entries) = fs::read_dir(&self.directory) else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
            .filter_map(|entry| {
                let text = fs::read_to_string(entry.path()).ok()?;
                Some((entry.path(), Registration::parse(&text)?))
            })
            .collect()
    }
}

/// Whether `text` fits in one field of a line.
fn plain(text: &str) -> bool {
    !text.contains(['\t', '\n', '\r'])
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Id, Registration, Registry};

    const SERDE: &str = "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.228";

    #[test]
    fn a_project_registers_the_wheels_it_reached_once() {
        let root = std::env::temp_dir().join(format!("rawr-wheel-users-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        let project = root.join("app");
        fs::create_dir_all(&project).unwrap();
        let registry = Registry::new(&root.join("home"));
        let ids = [Id::new("b2").unwrap(), Id::new("a1").unwrap()];
        let wheels = || ids.iter().map(|id| (id, SERDE));
        let registration = Registration::new(&project, wheels(), "k", false);
        assert!(!registry.is_registered(&registration).unwrap());
        assert_eq!(registry.register(&registration).unwrap(), None);
        assert!(registry.is_registered(&registration).unwrap());
        let named = registration.wheels().map(|(id, _)| id.as_str());
        assert_eq!(named.collect::<Vec<_>>(), ["a1", "b2"]);
        let other = Registration::new(&project, wheels(), "other keys", false);
        assert!(!registry.is_registered(&other).unwrap());
        assert_eq!(registry.register(&other).unwrap(), Some(registration));
        let users = root.join("home/envs/global/users");
        assert_eq!(fs::read_dir(&users).unwrap().count(), 1);
        let kept = registry.registrations();
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].1, other);
        drop(fs::remove_dir_all(&root));
    }
}
