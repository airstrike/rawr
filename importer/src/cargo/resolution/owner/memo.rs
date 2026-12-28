//! A shared resolution remembered in the project's Rawr directory (D609).
//!
//! A run that every selected crate's shared table answers still asks Cargo
//! how the project resolves and replays the tables: about 3 s for iced in a
//! debug build, every run. The resolution is a function of the request
//! (whose identity covers the manifests, the lock, the config, the target
//! and the demand), the pinned toolchain, the files its proof names, and
//! the shared entries it read. So the next run with all of those unchanged
//! takes the same answer back: it reads those files again, and compares each
//! entry's publication generation with the one captured during replay.
//! Anything else runs the resolution again.
//!
//! What the API is built from is kept too: the sidecar document the tables
//! replayed, its external crates and the API context, all plain data. A
//! consumer that rebuilds the API, which may run under the store's
//! ownership lease, reads those files and nothing else: running the
//! resolution again there would wait on that same lease forever.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::bindings::{Script, Settled};
use crate::input::proof::{Entry, Proof, Role};

const SCHEMA: u32 = 7;
/// Kept beside the harness copies a shared resolution leaves.
const FILE: &str = "shared/remembered.json";
/// The sidecar document the tables replayed, beside it.
const DOCUMENT: &str = "shared/document.json";
/// The document's handshakes alone, beside it, which a stored API's replay
/// reads in place of the whole document.
const HANDSHAKES: &str = "shared/handshakes.json";

/// One file a shared resolution read, as its proof names it: a harness copy
/// or one of the request's inputs, with its length and digest, or none when
/// it was not there.
#[derive(Clone, Deserialize, Serialize)]
pub(super) struct File {
    harness: bool,
    path: String,
    read: Option<(usize, String)>,
}

impl File {
    pub(super) fn new(role: Role, path: &str, read: Option<(usize, [u8; 32])>) -> Self {
        Self {
            harness: role == Role::Harness,
            path: path.to_owned(),
            read: read.map(|(bytes, digest)| (bytes, crate::extract::engine::hex(&digest))),
        }
    }

    fn entry(&self) -> Option<Entry> {
        let role = if self.harness {
            Role::Harness
        } else {
            Role::Authority
        };
        Some(match &self.read {
            Some((bytes, digest)) => Entry::File {
                role,
                package_id: None,
                path: self.path.as_str().into(),
                named: None,
                bytes: *bytes,
                digest: unhex(digest)?,
            },
            None => Entry::Missing {
                role,
                package_id: None,
                path: self.path.as_str().into(),
            },
        })
    }

    /// Whether the file is as the resolution read it. Its digest is the one
    /// this process computed for the file's current identity, if any
    /// (`file_digest`).
    fn current(&self) -> bool {
        match (
            crate::file_digest::sha256(Path::new(&self.path)),
            &self.read,
        ) {
            (Ok((bytes, digest)), Some((length, expected))) => {
                bytes == *length as u64 && crate::extract::engine::hex(&digest) == *expected
            }
            // Only a file known to be absent is as absent as it was: one
            // that may be there and can't be read, as behind a directory
            // that denies the search, is not known to be as it was.
            (Err(error), None) => error.kind() == std::io::ErrorKind::NotFound,
            _ => false,
        }
    }
}

/// What a resolution reads of the file at `path`: its length and digest,
/// or none when it is known not to be there. The digest is remembered for
/// the file's identity (`file_digest`).
///
/// # Errors
///
/// Any failure to read it but its absence: the file may be there, so what
/// the resolution read of it can't be stated.
pub(super) fn read(path: &Path) -> std::io::Result<Option<(usize, [u8; 32])>> {
    match crate::file_digest::read_sha256(path) {
        Ok((bytes, digest)) => Ok(Some((bytes.len(), digest))),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// One shared entry the resolution read, and the publication it consumed.
#[derive(Deserialize, Serialize)]
struct Used {
    /// Where the table was read: rawr's home, or the project's bindings
    /// for a path closure (#398).
    directory: PathBuf,
    key: String,
    crate_name: String,
    scripts: BTreeMap<String, Vec<Script>>,
    inputs: crate::input::bindings::Inputs,
    generation: String,
}

/// A shared resolution, as the next run takes it back.
#[derive(Deserialize)]
pub(super) struct Memo {
    schema: u32,
    request: String,
    attestation: String,
    identity: String,
    native: String,
    files: Vec<File>,
    entries: Vec<Used>,
    /// The resolution's registry and git packages whose closure reaches a
    /// path package (`shared::local_closures`).
    local_closures: Box<[Box<str>]>,
    /// Current file and directory proofs produced while validating `entries`.
    #[serde(skip)]
    witnesses: Vec<Proof>,
    /// The document's length and digest.
    document: (u64, String),
    /// Its handshakes' length and digest, when they were written beside it.
    #[serde(default)]
    handshakes: Option<(u64, String)>,
    external: Vec<crate::extract::ExternalBinding>,
    context: rawr_import_model::api::Context,
}

/// A `Memo` as a run writes it, borrowing what the API is built from.
#[derive(Serialize)]
struct Written<'a> {
    schema: u32,
    request: String,
    attestation: String,
    identity: String,
    native: String,
    files: &'a [File],
    entries: Vec<Used>,
    local_closures: &'a [Box<str>],
    document: (u64, String),
    handshakes: (u64, String),
    external: &'a [crate::extract::ExternalBinding],
    context: &'a rawr_import_model::api::Context,
}

impl Memo {
    /// The registry and git packages whose closure reaches a path package.
    pub(super) fn local_closures(&self) -> &[Box<str>] {
        &self.local_closures
    }

    /// The identity of the sidecar document the tables replayed.
    pub(super) fn identity(&self) -> Option<[u8; 32]> {
        unhex(&self.identity)
    }

    /// The proof of the files the resolution read, as it gave it.
    pub(super) fn proof(&self) -> Option<Proof> {
        let entries = self
            .files
            .iter()
            .map(File::entry)
            .collect::<Option<Vec<_>>>()?;
        Some(Proof::shared(
            entries.into_boxed_slice(),
            unhex(&self.native)?,
            &self.witnesses,
        ))
    }

    /// The API context the resolution was read under.
    pub(super) const fn context(&self) -> &rawr_import_model::api::Context {
        &self.context
    }

    /// Whether the document beside the memo is the one it remembers. Its
    /// digest comes from the digests table while the file is unchanged.
    fn document_current(&self, rawr: &Path) -> bool {
        crate::file_digest::sha256(&rawr.join(DOCUMENT)).is_ok_and(|(bytes, digest)| {
            bytes == self.document.0 && crate::extract::engine::hex(&digest) == self.document.1
        })
    }

    /// What the API is built from, read from disk alone. The document is
    /// the file opened, when the digests table gives its digest for the
    /// file as it is open, so the API reads only as much of it as it needs:
    /// a large workspace's is over a gigabyte. Else its bytes, read whole
    /// and digested.
    pub(super) fn materials(self, rawr: &Path) -> Option<super::Materials> {
        let path = rawr.join(DOCUMENT);
        let file = fs::File::open(&path).ok()?;
        let metadata = file.metadata().ok()?;
        let known = crate::file_digest::get(
            crate::file_digest::Identity::of(&metadata),
            crate::file_digest::Domain::Sha256,
        );
        let (document, length, digest) = match known {
            Some(digest) => (crate::extract::Sidecar::File(file), metadata.len(), digest),
            None => {
                let (bytes, digest) = crate::file_digest::read_sha256(&path).ok()?;
                let length = bytes.len() as u64;
                (crate::extract::Sidecar::Bytes(bytes), length, digest)
            }
        };
        if length != self.document.0 || crate::extract::engine::hex(&digest) != self.document.1 {
            return None;
        }
        // The handshakes beside it, when the digests table gives the
        // digest they were remembered with: else the replay reads the
        // handshakes from the document.
        let document = match (document, self.handshakes.as_ref()) {
            (crate::extract::Sidecar::File(document), Some(remembered)) => {
                match kept_file(&rawr.join(HANDSHAKES), remembered) {
                    Some(handshakes) => crate::extract::Sidecar::Framed {
                        document,
                        handshakes,
                    },
                    None => crate::extract::Sidecar::File(document),
                }
            }
            (document, _) => document,
        };
        Some(super::Materials {
            document,
            external: self.external,
            context: self.context,
        })
    }

    /// The tables the resolution read, settled once the runner builds.
    pub(super) fn settled(&self) -> Vec<Settled> {
        self.entries
            .iter()
            .map(|used| Settled::Read {
                directory: used.directory.clone(),
                shared: None,
                key: used.key.clone(),
                crate_name: used.crate_name.clone(),
                scripts: used.scripts.clone(),
                inputs: used.inputs.clone(),
            })
            .collect()
    }
}

/// What a shared resolution read, to remember for the next run.
pub(super) struct Resolution<'a> {
    pub(super) request: &'a [u8; 32],
    pub(super) attestation: &'a [u8; 32],
    pub(super) identity: &'a [u8; 32],
    pub(super) native: &'a [u8; 32],
    pub(super) files: &'a [File],
    pub(super) settled: &'a [Settled],
    pub(super) local_closures: &'a [Box<str>],
    pub(super) generations: &'a [(String, String)],
    pub(super) materials: &'a super::Materials,
    /// The document the tables replayed, written where [`staged`] puts it.
    pub(super) document: &'a crate::extract::plan::document::Written,
}

/// The file at `path`, opened, when the digests table gives `remembered`'s
/// length and digest for it as it is open.
fn kept_file(path: &Path, remembered: &(u64, String)) -> Option<fs::File> {
    let file = fs::File::open(path).ok()?;
    let metadata = file.metadata().ok()?;
    let digest = crate::file_digest::get(
        crate::file_digest::Identity::of(&metadata),
        crate::file_digest::Domain::Sha256,
    )?;
    (metadata.len() == remembered.0 && crate::extract::engine::hex(&digest) == remembered.1)
        .then_some(file)
}

/// Where a resolution that replays the tables writes their document and its
/// handshakes, beside the ones remembered, before [`remember`] puts them in
/// those ones' places.
pub(super) fn staged(rawr: &Path) -> crate::extract::plan::document::Staged {
    let staged = format!("staged.{}", std::process::id());
    crate::extract::plan::document::Staged {
        document: rawr.join(DOCUMENT).with_extension(&staged),
        handshakes: rawr.join(HANDSHAKES).with_extension(&staged),
    }
}

/// Remember `resolution` under the project's Rawr directory, its staged
/// document moved in place of the one remembered. Best effort: nothing
/// remembered runs the resolution again, and a document not remembered is
/// removed. A reader that opened it reads it all the same.
pub(super) fn remember(rawr: &Path, resolution: &Resolution<'_>) {
    if keep(rawr, resolution).is_none() {
        let _ = fs::remove_file(resolution.document.document().path());
        let _ = fs::remove_file(resolution.document.handshakes().path());
    }
}

/// [`remember`], `None` where it remembers nothing.
fn keep(rawr: &Path, resolution: &Resolution<'_>) -> Option<()> {
    let mut entries = Vec::new();
    for settled in resolution.settled {
        let Settled::Read {
            directory,
            key,
            crate_name,
            scripts,
            inputs,
            ..
        } = settled
        else {
            return None;
        };
        let (_, generation) = resolution
            .generations
            .iter()
            .find(|(used, _)| used == key)?;
        // Keep the generation actually replayed, never a later publication
        // observed while recording the memo. Replacement here is a miss.
        if crate::extract::home::generation(directory, key).as_ref() != Some(generation) {
            return None;
        }
        entries.push(Used {
            directory: directory.clone(),
            key: key.clone(),
            crate_name: crate_name.clone(),
            scripts: scripts.clone(),
            inputs: inputs.clone(),
            generation: generation.clone(),
        });
    }
    let hex = crate::extract::engine::hex;
    let materials = resolution.materials;
    let document = resolution.document.document();
    let handshakes = resolution.document.handshakes();
    // The memo is written only after its document and handshakes are in
    // place, so it never names one that is not there. Each one's digest is
    // remembered for the file, opened before it is moved, so the metadata
    // is of these bytes. The next run's `materials` finds it in the digests
    // table, and an unchanged run appends nothing there (#1780).
    for (part, path) in [(document, DOCUMENT), (handshakes, HANDSHAKES)] {
        let opened = fs::File::open(part.path()).ok()?;
        fs::rename(part.path(), rawr.join(path)).ok()?;
        crate::file_digest::insert(
            crate::file_digest::Identity::of(&opened.metadata().ok()?),
            crate::file_digest::Domain::Sha256,
            *part.digest(),
        );
    }
    let memo = Written {
        schema: SCHEMA,
        request: hex(resolution.request),
        attestation: hex(resolution.attestation),
        identity: hex(resolution.identity),
        native: hex(resolution.native),
        files: resolution.files,
        entries,
        local_closures: resolution.local_closures,
        document: (document.length(), hex(document.digest())),
        handshakes: (handshakes.length(), hex(handshakes.digest())),
        external: &materials.external,
        context: &materials.context,
    };
    if let Ok(bytes) = serde_json::to_vec(&memo) {
        let _ = write(&rawr.join(FILE), &bytes);
    }
    Some(())
}

/// Write `bytes` to `path` whole, through a temporary beside it, and give
/// the metadata of the file written, as it is at `path` once renamed there.
/// Each writer renames a file of its own over `path`, so that metadata is
/// of these bytes.
fn write(path: &Path, bytes: &[u8]) -> Option<fs::Metadata> {
    use std::io::Write as _;
    let temporary = path.with_extension(format!("tmp.{}", std::process::id()));
    let mut file = fs::File::create(&temporary).ok()?;
    file.write_all(bytes).ok()?;
    fs::rename(&temporary, path).ok()?;
    file.metadata().ok()
}

/// The remembered resolution for `request` under `attestation`, when every
/// file it read and every entry it used is as it was. Each entry's use is
/// marked, as reading it would, and its validation is answered from the one
/// `witnessed` holds while the files it read are unchanged.
pub(super) fn recall(
    rawr: &Path,
    request: &[u8; 32],
    attestation: &[u8; 32],
    current: &crate::input::bindings::Current,
    witnessed: &mut Witnessed,
) -> Option<Memo> {
    // Read as it is decoded, so no copy of its whole text is held: a large
    // workspace's is about a hundred megabytes.
    let file = std::io::BufReader::new(fs::File::open(rawr.join(FILE)).ok()?);
    let mut memo = serde_json::from_reader::<_, Memo>(file).ok()?;
    let hex = crate::extract::engine::hex;
    // A damaged memo or document is no answer: the resolution runs again
    // and remembers it anew, as Cargo rebuilds a damaged entry (#484).
    if memo.schema != SCHEMA
        || memo.request != hex(request)
        || memo.attestation != hex(attestation)
        || memo.entries.is_empty()
        || unhex(&memo.identity).is_none()
        || unhex(&memo.native).is_none()
        || !memo.document_current(rawr)
        || !memo.files.iter().all(File::current)
    {
        return None;
    }
    // Each file the entries' inputs share is observed once (#1846).
    let mut observed = crate::input::bindings::Observed::default();
    memo.witnesses = witnesses(&memo.entries, current, witnessed, &mut observed)?;
    memo.entries
        .iter()
        .all(|used| {
            crate::extract::home::generation(&used.directory, &used.key).as_ref()
                == Some(&used.generation)
        })
        .then_some(memo)
}

/// The current proof of each of `entries`' inputs under `current`, or none
/// when one doesn't validate. Every stamp a past validation is checked by
/// is taken before any file is read again, and each file their inputs
/// share is read once, into `observed`.
fn witnesses(
    entries: &[Used],
    current: &crate::input::bindings::Current,
    witnessed: &mut Witnessed,
    observed: &mut crate::input::bindings::Observed,
) -> Option<Vec<Proof>> {
    let recalled = entries
        .iter()
        .map(|used| used.recalled(current, witnessed))
        .collect::<Vec<_>>();
    recalled
        .into_iter()
        .zip(entries)
        .map(|(witness, used)| match witness {
            Witness::Held(proof) => Some(proof),
            Witness::Unread(unread) => used.validated(unread, current, witnessed, observed),
        })
        .collect()
}

/// An entry's validation as its last one answers it: that one's proof,
/// while the stamps taken before it read its files all hold, or what the
/// entry's validation reads again.
enum Witness {
    Held(Proof),
    Unread(Box<Unread>),
}

/// An entry's validation still to read its files: its key among the
/// validations `Witnessed` holds, the last one, and the stamps of every
/// path that one read, taken now.
struct Unread {
    key: (PathBuf, String, String),
    last: Option<Validation>,
    watched: Option<super::super::watched::Watched>,
}

/// The last validation of each shared entry's inputs an owner made, by the
/// entry's directory, key and generation.
#[derive(Default)]
pub(in crate::cargo::resolution) struct Witnessed(BTreeMap<(PathBuf, String, String), Validation>);

#[cfg(test)]
thread_local! {
    /// Validations this test thread answered from the last one's proof.
    static WITNESS_HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Entries whose validation is remembered; past it, the memo starts over.
const WITNESSED_ENTRIES: usize = 1 << 14;

/// One validation of an entry's inputs under `current`, and the proof of
/// the files it read.
struct Validation {
    inputs: crate::input::bindings::Inputs,
    current: crate::input::bindings::Current,
    proof: Proof,
    /// The stamps of every path `proof` read, taken before it read them,
    /// once a validation read the same paths as the one before it.
    watched: Option<super::super::watched::Watched>,
}

impl Used {
    /// This entry's validation under `current` as the last one answers it.
    /// While the stamps taken before the last validation read them all hold,
    /// that validation's proof is the answer, with no file read again.
    fn recalled(
        &self,
        current: &crate::input::bindings::Current,
        witnessed: &mut Witnessed,
    ) -> Witness {
        let key = (
            self.directory.clone(),
            self.key.clone(),
            self.generation.clone(),
        );
        let last = witnessed
            .0
            .remove(&key)
            .filter(|last| last.inputs == self.inputs && last.current == *current);
        let unchanged = last.as_ref().is_some_and(|last| {
            last.watched
                .as_ref()
                .is_some_and(super::super::watched::Watched::unchanged)
        });
        if unchanged && let Some(last) = last {
            #[cfg(test)]
            WITNESS_HITS.with(|hits| hits.set(hits.get() + 1));
            let proof = last.proof.clone();
            witnessed.remember(key, last);
            return Witness::Held(proof);
        }
        // What the last validation read, stamped before it is read again.
        let watched = last
            .as_ref()
            .map(|last| super::super::watched::Watched::observe_entries(last.proof.entries()));
        Witness::Unread(Box::new(Unread { key, last, watched }))
    }

    /// The current proof of the files this entry's inputs name, or none when
    /// they don't validate under `current`, each file read once into
    /// `observed`.
    fn validated(
        &self,
        unread: Box<Unread>,
        current: &crate::input::bindings::Current,
        witnessed: &mut Witnessed,
        observed: &mut crate::input::bindings::Observed,
    ) -> Option<Proof> {
        let Unread { key, last, watched } = *unread;
        let proof = self
            .inputs
            .validate_observed(current, observed)?
            .into_filesystem();
        let watched = watched.filter(|_| {
            last.as_ref()
                .is_some_and(|last| last.proof.entries() == proof.entries())
        });
        witnessed.remember(
            key,
            Validation {
                inputs: self.inputs.clone(),
                current: current.clone(),
                proof: proof.clone(),
                watched,
            },
        );
        Some(proof)
    }
}

impl Witnessed {
    fn remember(&mut self, key: (PathBuf, String, String), validation: Validation) {
        if self.0.len() >= WITNESSED_ENTRIES {
            self.0.clear();
        }
        self.0.insert(key, validation);
    }
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let mut bytes = [0; 32];
    if text.len() != 64 {
        return None;
    }
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{recall, remember, File, Resolution, Witnessed};
    use crate::bindings::Settled;
    use crate::input::proof::Role;

    fn scratch() -> PathBuf {
        let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
            .join(format!("rawr-remembered-shared-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("rawr/shared")).unwrap();
        root.canonicalize().unwrap()
    }

    /// A file the resolution found absent is as it was while it is absent,
    /// and not while it can't be read for another reason, as one behind a
    /// directory that denies the search: it may be there.
    #[cfg(unix)]
    #[test]
    fn an_absent_file_is_current_only_while_it_is_known_absent() {
        use std::os::unix::fs::PermissionsExt as _;
        let directory =
            std::env::temp_dir().join(format!("rawr-remembered-absent-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("Cargo.lock");
        let absent = File::new(Role::Authority, path.to_str().unwrap(), None);
        assert!(absent.current());
        std::fs::write(&path, b"lock").unwrap();
        assert!(!absent.current());
        let mode =
            |mode| std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(mode));
        mode(0o000).unwrap();
        let denied = std::fs::metadata(&path).err().map(|error| error.kind());
        let current = absent.current();
        mode(0o755).unwrap();
        std::fs::remove_file(&path).unwrap();
        // A user the directory's mode doesn't bind, as root, reads through it.
        if denied == Some(std::io::ErrorKind::PermissionDenied) {
            assert!(!current);
        }
        assert!(absent.current());
        let _ = std::fs::remove_dir_all(directory);
    }

    /// A resolution reads a file that is not there as absent, and one it
    /// can't read for another reason, as one behind a directory that
    /// denies the search, as nothing it can state: it may be there.
    #[cfg(unix)]
    #[test]
    fn a_file_is_read_as_absent_only_when_it_is_known_absent() {
        use std::os::unix::fs::PermissionsExt as _;
        let directory =
            std::env::temp_dir().join(format!("rawr-remembered-read-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("Cargo.lock");
        assert_eq!(super::read(&path).unwrap(), None);
        std::fs::write(&path, b"lock").unwrap();
        let (length, _) = super::read(&path).unwrap().expect("the file is read");
        assert_eq!(length, 4);
        let mode =
            |mode| std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(mode));
        mode(0o000).unwrap();
        let denied = std::fs::metadata(&path).err().map(|error| error.kind());
        let read = super::read(&path);
        mode(0o755).unwrap();
        // A user the directory's mode doesn't bind, as root, reads through it.
        if denied == Some(std::io::ErrorKind::PermissionDenied) {
            assert_eq!(
                read.err().map(|error| error.kind()),
                Some(std::io::ErrorKind::PermissionDenied)
            );
        }
        let _ = std::fs::remove_dir_all(directory);
    }

    /// Two entries whose inputs share a file read it once, and a change to
    /// it still makes both stale.
    #[test]
    fn entries_sharing_an_input_observe_it_once() {
        let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../target/tests"))
            .join(format!("rawr-shared-observed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let root = root.canonicalize().unwrap();
        let shared = root.join("shared.txt");
        std::fs::write(&shared, "first").unwrap();
        let used = |key: &str| super::Used {
            directory: root.join("bindings"),
            key: key.to_owned(),
            crate_name: key.to_owned(),
            scripts: std::collections::BTreeMap::new(),
            inputs: crate::input::bindings::Inputs::fixture_paths(
                std::slice::from_ref(&shared),
                &[],
            ),
            generation: "1".to_owned(),
        };
        let entries = [used("alpha"), used("beta")];
        let current = crate::input::bindings::Current::fixture();
        let mut witnessed = Witnessed::default();
        let mut observed = crate::input::bindings::Observed::default();
        let proofs = super::witnesses(&entries, &current, &mut witnessed, &mut observed)
            .expect("both entries validate");
        assert_eq!(proofs.len(), 2);
        assert_eq!(observed.len(), 1);
        std::fs::write(&shared, "second").unwrap();
        let mut observed = crate::input::bindings::Observed::default();
        assert!(super::witnesses(&entries, &current, &mut witnessed, &mut observed).is_none());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_remembered_resolution_returns_until_a_file_or_an_entry_changes() {
        use sha2::{Digest as _, Sha256};
        let root = scratch();
        let rawr = root.join("rawr");
        let bindings = root.join("bindings");
        crate::extract::home::publish(&bindings, "iced", &[("table.json", b"units")]).unwrap();
        let (lease, _) = crate::extract::home::read(&bindings, "iced").unwrap();
        let generations = [("iced".to_owned(), lease.generation().to_owned())];
        drop(lease);
        let manifest = root.join("Cargo.toml");
        std::fs::write(&manifest, "[package]").unwrap();
        let lock = root.join("Cargo.lock");
        let read = |path: &PathBuf| {
            std::fs::read(path)
                .ok()
                .map(|bytes| (bytes.len(), Sha256::digest(&bytes).into()))
        };
        let files = [
            File::new(Role::Authority, manifest.to_str().unwrap(), read(&manifest)),
            File::new(Role::Authority, lock.to_str().unwrap(), read(&lock)),
        ];
        let declared = root.join("declared.txt");
        let missing = root.join("absent-input");
        let tree = root.join("declared-tree");
        std::fs::write(&declared, "first").unwrap();
        std::fs::create_dir(&tree).unwrap();
        let settled = [Settled::Read {
            shared: None,
            directory: bindings.clone(),
            key: "iced".to_owned(),
            crate_name: "iced".to_owned(),
            scripts: std::collections::BTreeMap::new(),
            inputs: crate::input::bindings::Inputs::fixture_paths(
                std::slice::from_ref(&declared),
                &[missing.clone(), tree.clone()],
            ),
        }];
        let request = [1; 32];
        let attestation = [2; 32];
        let current = crate::input::bindings::Current::fixture();
        let mut witnessed = Witnessed::default();
        remember(
            &rawr,
            &Resolution {
                request: &request,
                attestation: &attestation,
                identity: &[3; 32],
                native: &[4; 32],
                files: &files,
                settled: &settled,
                local_closures: &[],
                generations: &generations,
                materials: &super::super::Materials {
                    document: crate::extract::Sidecar::Bytes(b"{\"schema\":1}".to_vec()),
                    external: Vec::new(),
                    context: rawr_import_model::api::Context::fixture(),
                },
                document: &crate::extract::plan::document::Written::fixture(
                    &super::staged(&rawr),
                    b"{\"schema\":1}",
                    b"{\"handshakes\":1}",
                ),
            },
        );
        // The written document's digest is remembered for the file as it
        // is, so the next run hashes it from the digests table (#1780).
        let written = std::fs::metadata(rawr.join(super::DOCUMENT)).unwrap();
        assert_eq!(
            crate::file_digest::get(
                crate::file_digest::Identity::of(&written),
                crate::file_digest::Domain::Sha256,
            ),
            Some(Sha256::digest(b"{\"schema\":1}").into())
        );
        let memo = recall(&rawr, &request, &attestation, &current, &mut witnessed).unwrap();
        assert_eq!(memo.identity(), Some([3; 32]));
        // The next recall stamps what the first read before reading it
        // again, and the one after reads nothing again while those stamps
        // hold (#1759).
        let hits = || super::WITNESS_HITS.with(std::cell::Cell::get);
        let before = hits();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_some());
        assert_eq!(hits(), before);
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_some());
        assert_eq!(hits(), before + 1);
        let proof = memo.proof().unwrap();
        let watches = proof.watch().collect::<Vec<_>>();
        assert!(
            watches.contains(&rawr_import_model::input::proof::Watch::Exact(
                declared.clone()
            ))
        );
        assert!(
            watches.contains(&rawr_import_model::input::proof::Watch::Exact(
                missing.clone()
            ))
        );
        assert!(watches.contains(&rawr_import_model::input::proof::Watch::Tree(tree.clone())));
        assert_eq!(memo.settled().len(), 1);
        // What the API is built from comes back from disk alone. A document
        // that changed or went missing, and a memo that doesn't decode, are
        // no answer, so the resolution runs again rather than failing on
        // them (#484).
        let materials = memo.materials(&rawr).unwrap();
        // Its handshakes are read from their own file (#2904).
        let crate::extract::Sidecar::Framed {
            document: mut file,
            handshakes: mut introduced,
        } = materials.document
        else {
            panic!("the remembered document is read from its file, beside its handshakes");
        };
        let mut document = Vec::new();
        std::io::Read::read_to_end(&mut file, &mut document).unwrap();
        assert_eq!(document, b"{\"schema\":1}");
        let mut handshakes = Vec::new();
        std::io::Read::read_to_end(&mut introduced, &mut handshakes).unwrap();
        assert_eq!(handshakes, b"{\"handshakes\":1}");
        std::fs::write(rawr.join(super::DOCUMENT), "{}").unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_none());
        std::fs::remove_file(rawr.join(super::DOCUMENT)).unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_none());
        std::fs::write(rawr.join(super::DOCUMENT), "{\"schema\":1}").unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_some());
        let remembered = std::fs::read_to_string(rawr.join(super::FILE)).unwrap();
        let damaged = remembered.replace(&crate::extract::engine::hex(&[3; 32]), "damaged");
        std::fs::write(rawr.join(super::FILE), damaged).unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_none());
        // One cut short, as a write the process didn't finish leaves it.
        std::fs::write(rawr.join(super::FILE), &remembered[..remembered.len() / 2]).unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_none());
        std::fs::write(rawr.join(super::FILE), remembered).unwrap();
        // Declared input changes cannot return the historical API or its
        // historical watch projection, including creation of an absent path.
        std::fs::write(&declared, "second").unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_none());
        std::fs::write(&declared, "first").unwrap();
        std::fs::write(&missing, "created").unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_none());
        std::fs::remove_file(&missing).unwrap();
        std::fs::write(tree.join("new.txt"), "created").unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_none());
        std::fs::remove_file(tree.join("new.txt")).unwrap();
        // Another request, or another toolchain, runs the resolution.
        assert!(recall(&rawr, &[9; 32], &attestation, &current, &mut witnessed).is_none());
        assert!(recall(&rawr, &request, &[9; 32], &current, &mut witnessed).is_none());
        // A lock that appears is a change.
        std::fs::write(&lock, "# lock").unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_none());
        std::fs::remove_file(&lock).unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_some());
        // A republished entry is a change.
        crate::extract::home::publish(&bindings, "iced", &[("table.json", b"other")]).unwrap();
        assert!(recall(&rawr, &request, &attestation, &current, &mut witnessed).is_none());
        // Replacement after replay but before remembering must not attach
        // the new generation to the old document.
        std::fs::remove_file(rawr.join(super::FILE)).unwrap();
        remember(
            &rawr,
            &Resolution {
                request: &request,
                attestation: &attestation,
                identity: &[3; 32],
                native: &[4; 32],
                files: &files,
                settled: &settled,
                local_closures: &[],
                generations: &generations,
                materials: &super::super::Materials {
                    document: crate::extract::Sidecar::Bytes(b"old document".to_vec()),
                    external: Vec::new(),
                    context: rawr_import_model::api::Context::fixture(),
                },
                document: &crate::extract::plan::document::Written::fixture(
                    &super::staged(&rawr),
                    b"old document",
                    b"old handshakes",
                ),
            },
        );
        assert!(!rawr.join(super::FILE).exists());
        // Nor are its document and handshakes kept.
        assert!(!super::staged(&rawr).document.exists());
        assert!(!super::staged(&rawr).handshakes.exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}
