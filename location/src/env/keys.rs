use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::Error;

/// The importer's keys for a project's packages (D1153.10): by package id,
/// the extraction key of each table it extracted and the records key of
/// each entry it classified, with the formats those keys cover. The
/// importer writes them into the project's Rawr directory, and core records
/// them as fields of each package's wheel.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Keys {
    formats: BTreeMap<Box<str>, Box<str>>,
    packages: BTreeMap<Box<str>, BTreeSet<(Kind, Box<str>)>>,
}

/// What a key names.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Kind {
    /// A table extraction made of the package's crate.
    Extraction,
    /// An entry of the crate's classification records.
    Records,
    /// The crate's shared inventory entry.
    Inventory,
}

/// The file the keys live in, in a project's Rawr directory.
const FILE: &str = "wheels.map";
/// The format of [`FILE`]: bump it when its lines change. Format 2 names
/// each package's inventory entry.
const FORMAT: u32 = 2;

impl Kind {
    /// The kind's name in the file and in a wheel's fields.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Extraction => "extraction",
            Self::Records => "records",
            Self::Inventory => "inventory",
        }
    }

    fn parse(name: &str) -> Option<Self> {
        match name {
            "extraction" => Some(Self::Extraction),
            "records" => Some(Self::Records),
            "inventory" => Some(Self::Inventory),
            _ => None,
        }
    }
}

impl Keys {
    /// Note that the keys cover the format `name` at `value`. A name or
    /// value that holds a tab or a line break isn't kept.
    pub fn set_format(&mut self, name: &str, value: &str) {
        if plain(name) && plain(value) {
            self.formats.insert(name.into(), value.into());
        }
    }

    /// Add `key`, of `kind`, to the package `package`'s. Whether it is new.
    /// A package id or key that holds a tab or a line break isn't kept.
    pub fn insert(&mut self, package: &str, kind: Kind, key: &str) -> bool {
        if !plain(package) || !plain(key) {
            return false;
        }
        self.packages
            .entry(package.into())
            .or_default()
            .insert((kind, key.into()))
    }

    /// The formats the keys cover, by name.
    pub fn formats(&self) -> impl Iterator<Item = (&str, &str)> {
        self.formats.iter().map(|(name, value)| (&**name, &**value))
    }

    /// The keys of the package `package`.
    pub fn of(&self, package: &str) -> impl Iterator<Item = (Kind, &str)> {
        self.packages
            .get(package)
            .into_iter()
            .flatten()
            .map(|(kind, key)| (*kind, &**key))
    }

    /// The keys `text` holds. Lines that don't parse are left out, and
    /// text of another format holds none.
    #[must_use]
    pub fn parse(text: &str) -> Self {
        let mut keys = Self::default();
        let mut lines = text.lines().filter(|line| !line.starts_with('#'));
        if lines.next() != Some(format!("version\t{FORMAT}").as_str()) {
            return keys;
        }
        for line in lines {
            let mut fields = line.split('\t');
            let (Some(name), Some(first), Some(second), None) =
                (fields.next(), fields.next(), fields.next(), fields.next())
            else {
                continue;
            };
            match (name, Kind::parse(name)) {
                ("format", _) => keys.set_format(first, second),
                (_, Some(kind)) => {
                    keys.insert(first, kind, second);
                }
                (_, None) => {}
            }
        }
        keys
    }

    /// The keys as their file's text.
    #[must_use]
    pub fn render(&self) -> String {
        let mut text = String::from(
            "# The importer's keys of each package's tables and records, which\n\
             # name its wheel's fields (D1153). Rawr writes this file.\n",
        );
        let _ = writeln!(text, "version\t{FORMAT}");
        for (name, value) in &self.formats {
            let _ = writeln!(text, "format\t{name}\t{value}");
        }
        for (package, keys) in &self.packages {
            for (kind, key) in keys {
                let _ = writeln!(text, "{}\t{package}\t{key}", kind.as_str());
            }
        }
        text
    }

    /// The keys kept in the project whose Rawr directory is `rawr`. `None`
    /// when it keeps none.
    pub fn read(rawr: &Path) -> Result<Option<Self>, Error> {
        let file = file(rawr);
        match fs::read_to_string(&file) {
            Ok(text) => Ok(Some(Self::parse(&text))),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(Error::io("read", file, error)),
        }
    }

    /// Keep the keys in the project whose Rawr directory is `rawr`, in
    /// place of what it kept, with one atomic write.
    pub fn write(&self, rawr: &Path) -> Result<(), Error> {
        fs::create_dir_all(rawr).map_err(|error| Error::io("create", rawr, error))?;
        super::atomic::write(&file(rawr), &self.render())
    }
}

fn file(rawr: &Path) -> PathBuf {
    rawr.join(FILE)
}

/// Whether `text` fits in one field of a line.
fn plain(text: &str) -> bool {
    !text.is_empty() && !text.contains(['\t', '\n', '\r'])
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{Keys, Kind};

    const SERDE: &str = "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.228";

    #[test]
    fn the_keys_round_trip_through_their_file() {
        let rawr = std::env::temp_dir().join(format!("rawr-wheel-keys-{}", std::process::id()));
        drop(fs::remove_dir_all(&rawr));
        assert_eq!(Keys::read(&rawr).unwrap(), None);
        let mut keys = Keys::default();
        keys.set_format("protocol", "7");
        assert!(keys.insert(SERDE, Kind::Extraction, "e1"));
        assert!(keys.insert(SERDE, Kind::Records, "serde-r1"));
        assert!(keys.insert(SERDE, Kind::Records, "serde-r2"));
        assert!(!keys.insert(SERDE, Kind::Records, "serde-r1"));
        assert!(!keys.insert("a\tb", Kind::Records, "x"));
        keys.write(&rawr).unwrap();
        let read = Keys::read(&rawr).unwrap().unwrap();
        assert_eq!(read, keys);
        assert_eq!(read.of(SERDE).count(), 3);
        assert_eq!(read.formats().collect::<Vec<_>>(), [("protocol", "7")]);
        assert_eq!(Keys::parse("version\t0\nrecords\ta\tb\n"), Keys::default());
        drop(fs::remove_dir_all(&rawr));
    }
}
