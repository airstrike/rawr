use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::Error;

/// One crate unit's wheel in Rawr's home (D1153.1, D1153.10):
/// `<home>/wheels/<id>`, named by core's Merkle key of the unit (D1126.2).
/// Its fields name the stores that hold its rawr half, which stay where
/// they are.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Wheel {
    directory: PathBuf,
}

/// A wheel's id: core's Merkle key of its unit, in lowercase hex.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Id(Box<str>);

/// What a wheel's fields name: its keys in each store and the formats they
/// cover, one `<name>\t<value>` line each. Fields only grow.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Fields {
    lines: BTreeSet<Box<str>>,
}

/// A lock on a guard file, released when this goes. A process another
/// thread starts holds a copy of every open descriptor before it execs,
/// and closing a descriptor releases its lock only once every copy is
/// closed: unlocking releases it through every copy at once.
pub(super) struct Held(fs::File);

impl Held {
    /// The guard file at `path`, made when missing, locked exclusively:
    /// `None` while anyone else holds it. Never waits.
    pub(super) fn try_exclusive(path: &Path) -> Option<Self> {
        let guard = fs::File::options()
            .create(true)
            .truncate(false)
            .write(true)
            .open(path)
            .ok()?;
        guard.try_lock().ok()?;
        Some(Self(guard))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        drop(self.0.unlock());
    }
}

/// The directory under Rawr's home that holds the wheels.
pub(super) const WHEELS: &str = "wheels";
/// A wheel's fields file.
const FILE: &str = "fields";
/// The file whose lock guards a change to [`FILE`].
const GUARD: &str = ".lock";
/// The format of [`FILE`]: bump it when its lines change. Format 2 names
/// the crate, its index, its canonical copy and its inventory entries, so
/// the fields name every store entry of the wheel.
const FORMAT: u32 = 2;

impl Id {
    /// The id `key` names: `None` unless it is lowercase hex.
    #[must_use]
    pub fn new(key: &str) -> Option<Self> {
        let hex = !key.is_empty()
            && key
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        hex.then(|| Self(key.into()))
    }

    /// The id's text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Fields {
    /// Add the field `name` at `value`. A name or value that holds a tab or
    /// a line break isn't kept.
    pub fn insert(&mut self, name: &str, value: &str) {
        let plain = |text: &str| !text.is_empty() && !text.contains(['\t', '\n', '\r']);
        if plain(name) && plain(value) {
            self.lines.insert(format!("{name}\t{value}").into());
        }
    }

    /// The fields, as `(name, value)`.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.lines.iter().filter_map(|line| line.split_once('\t'))
    }

    /// Whether these hold every field `other` holds.
    #[must_use]
    pub fn covers(&self, other: &Self) -> bool {
        other.lines.is_subset(&self.lines)
    }

    fn parse(text: &str) -> Self {
        let mut lines = text.lines().filter(|line| !line.starts_with('#'));
        if lines.next() != Some(format!("version\t{FORMAT}").as_str()) {
            return Self::default();
        }
        Self {
            lines: lines
                .filter(|line| line.split('\t').count() == 2)
                .map(Into::into)
                .collect(),
        }
    }

    fn render(&self) -> String {
        let mut text = String::from(
            "# A wheel's keys in each store and the formats they cover (D1153).\n\
             # Rawr writes this file.\n",
        );
        let _ = writeln!(text, "version\t{FORMAT}");
        for line in &self.lines {
            let _ = writeln!(text, "{line}");
        }
        text
    }
}

impl Wheel {
    /// The wheel's guard, locked for its retirement: `None` when another
    /// process holds it or the wheel is gone. Never waits.
    pub(super) fn try_hold(&self) -> Option<Held> {
        Held::try_exclusive(&self.directory.join(GUARD))
    }

    /// The wheel `id` in Rawr's home `home`.
    #[must_use]
    pub fn new(home: &Path, id: &Id) -> Self {
        Self {
            directory: home.join(WHEELS).join(id.as_str()),
        }
    }

    /// The wheel's directory.
    #[must_use]
    pub fn directory(&self) -> &Path {
        &self.directory
    }

    /// The wheel's fields: none when it has none yet.
    pub fn fields(&self) -> Result<Fields, Error> {
        let file = self.directory.join(FILE);
        match fs::read_to_string(&file) {
            Ok(text) => Ok(Fields::parse(&text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Fields::default()),
            Err(error) => Err(Error::io("read", file, error)),
        }
    }

    /// Add `fields` to the wheel's, under its lock and with one atomic
    /// write, so a writer of the same wheel at once loses none. Whether
    /// any was new.
    pub fn record(&self, fields: &Fields) -> Result<bool, Error> {
        if self.fields()?.covers(fields) {
            return Ok(false);
        }
        let directory = &self.directory;
        let guard_path = directory.join(GUARD);
        // A retirement removes the wheel's directory under its guard, so a
        // guard locked after its file went guards nothing: open it again.
        let _guard = loop {
            fs::create_dir_all(directory).map_err(|error| Error::io("create", directory, error))?;
            let guard = fs::File::options()
                .create(true)
                .truncate(false)
                .write(true)
                .open(&guard_path)
                .map_err(|error| Error::io("open", &guard_path, error))?;
            guard
                .lock()
                .map_err(|error| Error::io("lock", &guard_path, error))?;
            let guard = Held(guard);
            if guard_path.exists() {
                break guard;
            }
        };
        // Another writer may have recorded fields since they were read.
        let mut kept = self.fields()?;
        if kept.covers(fields) {
            return Ok(false);
        }
        kept.lines.extend(fields.lines.iter().cloned());
        super::atomic::write(&directory.join(FILE), &kept.render())?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::{Arc, Barrier};

    use super::{Fields, Id, Wheel};

    #[test]
    fn an_id_is_lowercase_hex() {
        assert_eq!(
            Id::new("0a9f").map(|id| id.as_str().to_owned()),
            Some("0a9f".into())
        );
        assert_eq!(Id::new(""), None);
        assert_eq!(Id::new("0A"), None);
        assert_eq!(Id::new("../x"), None);
    }

    #[test]
    fn concurrent_records_of_one_wheel_lose_no_field() {
        let home = std::env::temp_dir().join(format!("rawr-wheel-fields-{}", std::process::id()));
        drop(fs::remove_dir_all(&home));
        let id = Id::new("00ff").unwrap();
        let writers = 8;
        let barrier = Arc::new(Barrier::new(writers));
        let threads = (0..writers)
            .map(|writer| {
                let (home, id, barrier) = (home.clone(), id.clone(), Arc::clone(&barrier));
                std::thread::spawn(move || {
                    let mut fields = Fields::default();
                    fields.insert("cell", id.as_str());
                    fields.insert("records", &format!("crate-{writer}"));
                    barrier.wait();
                    Wheel::new(&home, &id).record(&fields).unwrap();
                })
            })
            .collect::<Vec<_>>();
        for thread in threads {
            thread.join().unwrap();
        }
        let fields = Wheel::new(&home, &id).fields().unwrap();
        assert_eq!(
            fields.iter().filter(|(name, _)| *name == "records").count(),
            writers
        );
        assert_eq!(fields.iter().count(), writers + 1);
        drop(fs::remove_dir_all(&home));
    }
}
