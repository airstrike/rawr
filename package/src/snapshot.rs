//! Immutable in-memory package inputs: a generated runner's, or one file
//! whose inline modules make a crate.

use std::path::{Component, Path, PathBuf};

/// One exact Rawr package snapshot with canonical path identity.
#[derive(Clone)]
pub struct Snapshot {
    entry: PathBuf,
    files: Box<[(PathBuf, Box<str>)]>,
    /// The features Cargo enabled for the entry package and the options
    /// rustc sets for its target, which its `cfg(..)`s read. None unless
    /// the maker hands them on ([`Snapshot::with_features`]).
    features: rawr_runtime::features::Enabled,
}

impl Snapshot {
    /// Validate and retain one bounded, canonically ordered snapshot.
    pub fn new(entry: PathBuf, mut files: Vec<(PathBuf, Box<str>)>) -> Result<Self, Error> {
        let entry = normalize(entry)?;
        for (path, _) in &mut files {
            *path = normalize(std::mem::take(path))?;
        }
        files.sort_unstable_by(|left, right| left.0.cmp(&right.0));
        if files.is_empty() {
            return Err(Error::Empty);
        }
        if files.windows(2).any(|pair| pair[0].0 == pair[1].0) {
            return Err(Error::Duplicate);
        }
        if files
            .binary_search_by(|(path, _)| path.cmp(&entry))
            .is_err()
        {
            return Err(Error::MissingEntry);
        }
        Ok(Self {
            entry,
            files: files.into_boxed_slice(),
            features: rawr_runtime::features::Enabled::default(),
        })
    }

    /// The files `graph` was loaded from, as it read them: its sources and
    /// its packages' manifests. Loading the snapshot reads the program as
    /// it was compiled, whatever its files hold now.
    ///
    /// An inline module is a source of its own at its file's path, holding
    /// only the text inside its braces. The graph loads a file before the
    /// modules inside it, so the first source at a path holds the whole
    /// file, and loading the snapshot finds the inline modules in it.
    ///
    /// # Errors
    ///
    /// When a path escapes the root it was captured under.
    pub fn of(graph: &super::Graph) -> Result<Self, Error> {
        let mut files: Vec<(PathBuf, Box<str>)> = Vec::new();
        for source in graph.sources() {
            if !files.iter().any(|(file, _)| file == source.path()) {
                files.push((source.path().to_path_buf(), source.text().into()));
            }
        }
        for package in graph.packages() {
            if let Some((path, text)) = package.cargo_manifest()
                && !files.iter().any(|(file, _)| file == path)
            {
                files.push((path.to_path_buf(), text.into()));
            }
        }
        Self::new(graph.entry_source().path().to_path_buf(), files)
    }

    /// The snapshot with the file at `path` reading `text`, or `None` when
    /// it has no such file.
    #[cfg(feature = "debugging")]
    pub fn with_text(&self, path: &Path, text: &str) -> Option<Self> {
        let path = normalize(path.to_path_buf()).ok()?;
        let index = self
            .files
            .binary_search_by(|(candidate, _)| candidate.cmp(&path))
            .ok()?;
        let mut files = self.files.clone();
        files[index].1 = text.into();
        Some(Self {
            entry: self.entry.clone(),
            files,
            features: self.features.clone(),
        })
    }

    /// The snapshot with the file at `path` holding `text`, whether or not
    /// it held that file.
    ///
    /// # Errors
    ///
    /// When `path` escapes the root it was captured under.
    #[cfg(all(test, feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn with_file(&self, path: PathBuf, text: Box<str>) -> Result<Self, Error> {
        let path = normalize(path)?;
        let mut files = self.files.to_vec();
        match files.binary_search_by(|(candidate, _)| candidate.cmp(&path)) {
            Ok(index) => files[index].1 = text,
            Err(index) => files.insert(index, (path, text)),
        }
        Ok(Self {
            entry: self.entry.clone(),
            files: files.into_boxed_slice(),
            features: self.features.clone(),
        })
    }

    /// The snapshot with `features` enabled for its entry package: the
    /// ones Cargo enabled for the parent's compile of the same package.
    #[must_use]
    pub fn with_features(self, features: rawr_runtime::features::Enabled) -> Self {
        Self { features, ..self }
    }

    /// The features enabled for the entry package.
    #[must_use]
    pub const fn features(&self) -> &rawr_runtime::features::Enabled {
        &self.features
    }

    /// Return the exact target path selected by the parent compiler.
    #[must_use]
    pub fn entry(&self) -> &Path {
        &self.entry
    }

    /// Whether the crate root is marked `// rawr`, so the program's `main`
    /// is Rawr code. A native root (D501) keeps its whole text here.
    #[must_use]
    pub fn marked_root(&self) -> bool {
        self.read(&self.entry)
            .is_some_and(rawr_resolve::project::marker::is_marked)
    }

    pub fn read(&self, path: &Path) -> Option<&str> {
        let path = normalize(path.to_path_buf()).ok()?;
        self.files
            .binary_search_by(|(candidate, _)| candidate.cmp(&path))
            .ok()
            .map(|index| self.files[index].1.as_ref())
    }

    /// Each file the snapshot holds, with its text, by path.
    #[cfg(feature = "rust-import")]
    pub(crate) fn files(&self) -> &[(PathBuf, Box<str>)] {
        &self.files
    }

    /// Each file the snapshot holds in the directory `path`, with its text.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(crate) fn files_in(&self, path: &Path) -> Vec<(&Path, &str)> {
        let Ok(path) = normalize(path.to_path_buf()) else {
            return Vec::new();
        };
        self.files
            .iter()
            .filter(|(file, _)| file.parent() == Some(path.as_path()))
            .map(|(file, text)| (file.as_path(), text.as_ref()))
            .collect()
    }

    pub(crate) fn contains_directory(&self, path: &Path) -> bool {
        let Ok(path) = normalize(path.to_path_buf()) else {
            return false;
        };
        self.files.iter().any(|(file, _)| {
            file.parent()
                .is_some_and(|parent| parent == path || parent.starts_with(&path))
        })
    }
}

/// The text of a file a snapshot names by its length and its contents'
/// SHA-256 (a crate module file the program mounts), read from disk, or
/// kept from an earlier snapshot that named the file by the same.
///
/// # Errors
///
/// When the file can't be read, isn't UTF-8, or holds other bytes than the
/// snapshot names.
#[doc(hidden)]
pub fn read_named(path: &Path, length: u64, digest: &[u8; 32]) -> std::io::Result<Box<str>> {
    use sha2::Digest as _;
    let mut named = NAMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(kept) = named.get(path)
        && kept.length == length
        && kept.digest == *digest
    {
        return Ok(kept.text.clone());
    }
    let contents = std::fs::read(path)?;
    if contents.len() as u64 != length || sha2::Sha256::digest(&contents).as_slice() != digest {
        return Err(std::io::Error::other(format!(
            "{} changed since its snapshot was taken",
            path.display()
        )));
    }
    let text = String::from_utf8(contents)
        .map(String::into_boxed_str)
        .map_err(|_| std::io::Error::other(format!("{} is not UTF-8", path.display())))?;
    named.insert(
        path.to_path_buf(),
        Named {
            length,
            digest: *digest,
            text: text.clone(),
        },
    );
    Ok(text)
}

/// A file a snapshot named by its length and digest, as [`read_named`]
/// last read and checked it: the text those name, which a later snapshot
/// naming the same is read from rather than from disk (D1152.1).
struct Named {
    length: u64,
    digest: [u8; 32],
    text: Box<str>,
}

/// The files the process's snapshots named, by path.
static NAMED: std::sync::Mutex<std::collections::BTreeMap<PathBuf, Named>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

pub(crate) fn normalize(path: PathBuf) -> Result<PathBuf, Error> {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.pop() {
                    return Err(Error::EscapesRoot);
                }
            }
            Component::Normal(segment) => normalized.push(segment),
        }
    }
    Ok(normalized)
}

/// Why a load of a snapshot failed at a path the program reads that the
/// snapshot doesn't hold. A save's snapshot read again with no load of the
/// program (D1152.1) lacks a file its edit made the program read, as a new
/// `mod`'s, so the save loads the program instead.
#[derive(Debug)]
pub(crate) struct Absent;

impl std::fmt::Display for Absent {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("path is absent from the immutable Rawr snapshot")
    }
}

impl std::error::Error for Absent {}

/// Invalid snapshot structure.
#[derive(Debug)]
pub enum Error {
    /// No source or manifest bytes were supplied.
    Empty,
    /// More than one frame supplied the same normalized path.
    Duplicate,
    /// The selected target path is absent from the retained file set.
    MissingEntry,
    /// Lexical normalization encountered a parent outside the captured root.
    EscapesRoot,
}

impl std::fmt::Display for Error {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Empty => "Rawr package snapshot is empty",
            Self::Duplicate => "Rawr package snapshot contains a duplicate path",
            Self::MissingEntry => "Rawr package snapshot does not contain its entry",
            Self::EscapesRoot => "Rawr package snapshot path escapes its captured root",
        })
    }
}

impl std::error::Error for Error {}

#[cfg(all(test, feature = "rust-import", not(target_arch = "wasm32")))]
mod tests {
    use std::path::PathBuf;

    use super::Snapshot;

    /// A runner's next round reads the records its round kept (D1140.2): a
    /// snapshot with a file holds that file's new text, whether it held
    /// the file or not, and every other file as it was.
    #[test]
    fn a_snapshot_with_a_file_reads_its_new_text() {
        let entry = PathBuf::from("/project/src/main.rs");
        let records = PathBuf::from("/project/target/rawr/kept/records");
        let snapshot = Snapshot::new(entry.clone(), vec![(entry.clone(), "fn main() {}".into())])
            .expect("the snapshot holds its entry");
        assert_eq!(snapshot.read(&records), None);
        let added = snapshot
            .with_file(records.clone(), "item a\tseed\tmodule\n".into())
            .expect("the records file is under the root");
        assert_eq!(added.read(&records), Some("item a\tseed\tmodule\n"));
        let grown = added
            .with_file(
                records.clone(),
                "item a\tseed\tmodule\nitem b\tmore\tmodule\n".into(),
            )
            .expect("the records file is under the root");
        assert_eq!(
            grown.read(&records),
            Some("item a\tseed\tmodule\nitem b\tmore\tmodule\n")
        );
        assert_eq!(grown.read(&entry), Some("fn main() {}"));
    }

    /// A file a later snapshot names by the length and digest an earlier
    /// one did reads the text those name, whatever the disk holds now; a
    /// file named by others is read from disk and checked again.
    #[test]
    fn a_named_file_whose_digest_is_unchanged_reads_its_kept_text() {
        use sha2::Digest as _;
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("rawr-package is a member of rawr's workspace")
            .join("target/tmp")
            .join(format!("rawr-named-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("lib.rs");
        let named = |text: &str| {
            (
                text.len() as u64,
                <[u8; 32]>::from(sha2::Sha256::digest(text)),
            )
        };
        std::fs::write(&path, "pub fn one() {}\n").unwrap();
        let (length, digest) = named("pub fn one() {}\n");
        assert_eq!(
            &*super::read_named(&path, length, &digest).unwrap(),
            "pub fn one() {}\n"
        );
        std::fs::write(&path, "pub fn two() {}\n").unwrap();
        assert_eq!(
            &*super::read_named(&path, length, &digest).unwrap(),
            "pub fn one() {}\n"
        );
        let (length, digest) = named("pub fn two() {}\n");
        assert_eq!(
            &*super::read_named(&path, length, &digest).unwrap(),
            "pub fn two() {}\n"
        );
        let (length, digest) = named("pub fn three() {}\n");
        assert!(super::read_named(&path, length, &digest).is_err());
        let _ = std::fs::remove_dir_all(&directory);
    }
}
