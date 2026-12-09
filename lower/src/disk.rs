//! The kept lowerings and readings a runner keeps on disk, under its
//! project's `target/rawr`, so the next runner's start lowers and reads
//! again only the sources whose key changed (#1638).
//!
//! Each source's part has a file of its own for each key it was made at,
//! under `keyed`, named for the source's path and the key, so a save that
//! makes the part at another key keeps the earlier one for a later runner
//! whose save makes it at that key again (#2698). A file another build of
//! rawr wrote and a file that doesn't decode are each a miss.
//!
//! A runner that keeps its compiles here collects what no runner of its
//! build reads, once, off its compiles (`Disk::collect_later`): each file
//! another build wrote, which no read of this build decodes, and each file
//! of an earlier format. A file is retired by what reads it, never by its
//! age (D1153.6).
//!
//! The outline of the image's own facades (`host::outline::Outline`) has one
//! file too, at the key of its facades' digests, so a respawned runner of
//! the same image reads it rather than decoding every body again (#1755).
//!
//! So do each source's outlines, its text's and its script's, at the key
//! of the text and its bodies (#1898), and the walks over the
//! declarations the last compile's interfaces made, each at what it read
//! (#1899), and the digests of the items and of the instances they made,
//! each at what it was written from (#1755): a respawned runner whose
//! program the exiting runner compiled lexes no source, digests no item
//! or instance and walks no declaration again.
//!
//! So do reveal's readings of a source's bodies and its bodies'
//! lowerings, each key's in a file of its own under `keyed` (#2698): a
//! compile reads the file of a key the first time it looks the key up, so
//! a growth round's crate module finds what an earlier runner kept of it
//! and reads nothing else of its source, and a save writes the files of
//! the keys it read or lowered afresh alone. Each file keeps what each
//! round of each runner kept under its key, each entry valid by its reads
//! and retired only by one made again in its place, never by its age
//! (`Disk::join_later`). A file that doesn't decode loses its key's
//! entries alone.
//!
//! A kept result holds the declarations its names reached by their digest
//! together (`interface::Lookups`), and the declarations are in a file of
//! their own at that digest, written once: a key's file decodes in what
//! its results hold, and only a miss that names what differs reads the
//! declarations' (#2698).

use super::interface::{Lookup, Lookups};
use rawr_import_vocabulary::written;
use rawr_runtime::stored::Known;
use rawr_runtime::Engine;
use sha2::{Digest as _, Sha256};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const MAGIC: &[u8; 4] = b"RKLW";

/// Bumped when what a file holds changes in a way the build stamp doesn't
/// show.
const FORMAT: u32 = 11;

/// A runner's files of kept lowerings and readings.
pub struct Disk {
    directory: PathBuf,
    /// The build of rawr that writes and reads them: a file another build
    /// wrote is never decoded.
    stamp: [u8; 32],
    /// The types and facades a file may name, by how many facades were
    /// registered when they were found.
    known: Option<(usize, Known)>,
    /// The identity of the native carrier of the compile these files
    /// serve, `None` for a compile with no carrier: a file may name it.
    carrier: Option<[u8; 32]>,
    /// The registry the compile these files serve runs against, when it
    /// isn't its engine's: a check installs the crates' facades in a
    /// registry of its own, whose facades and types a file may name
    /// (#2736).
    host: Option<rawr_runtime::Shared<rawr_runtime::host::Registry>>,
    /// What writes the files a compile hands off (`Disk::write_later`),
    /// once one is handed off.
    writer: Option<Writer>,
    /// The digest of each list of lookups whose file this disk wrote or
    /// handed off (`Disk::keep_lookups`).
    listed: std::collections::HashSet<[u8; 32]>,
}

/// The thread that writes the files a compile hands off, one at a time in
/// the order they were handed off, so a later write of a file is never
/// overtaken by an earlier one (#2698).
struct Writer {
    jobs: Option<std::sync::mpsc::Sender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// One write a compile handed off, or the note that each write before it
/// is done (`Disk::settle`).
type Job = Box<dyn FnOnce() + Send>;

/// What one file holds of a source.
#[derive(Clone, Copy)]
pub(super) enum Kind {
    /// A part's lowering.
    Part(super::kept::Part),
    /// Reveal's readings of its bodies, all of them in one file, as an
    /// earlier format kept them: only ever removed (`Disk::remove_later`).
    Readings,
    /// Reveal's readings under one key (`kept::Readings::read`).
    Reading,
    /// The outline of the image's own facades, one for the runner.
    Outline,
    /// The outline of a source's text or of its script.
    Text(super::interface::Text),
    /// The walks the last compile's interfaces made, one for the runner.
    Walks,
    /// The digests of the items the last compile's interfaces read, one
    /// for the runner.
    Digests,
    /// The digests of the instances the last compile's reveal read, one
    /// for the runner.
    Instances,
    /// What a check found of a source (`kept::Checked`).
    Check,
    /// The lowerings of a source's bodies, each by its key, all of them
    /// in one file, as an earlier format kept them: only ever removed.
    Bodies,
    /// The lowerings of a body under one key
    /// (`kept::Session::reuse_body`).
    Body,
    /// What a check found of one body under its key
    /// (`kept::Checks::reuse_body`, #2736).
    CheckedBody,
    /// A value a compile keeps whole under a name of its own, as a check's
    /// resolutions (`Disk::read_named`, #2736).
    Named,
    /// The declarations of one list of lookups, at its digest
    /// (`interface::Lookups`), one for the runner.
    Lookups,
}

/// One source's file of one kind, at the key it is made at.
#[derive(Clone, Copy)]
pub(super) struct Entry<'a> {
    /// The source's identity, its path.
    pub(super) identity: &'a str,
    pub(super) kind: Kind,
    pub(super) key: &'a [u8; 32],
}

impl Disk {
    /// Files in `directory`, for the build of rawr whose digest is `build`
    /// (the package tier's `import::BUILD`). Any runner of the project with
    /// this build reads the files another wrote (#1725): each file's key
    /// holds what its lowering read of the runner's native surface.
    pub fn new(directory: PathBuf, build: &str) -> Self {
        let mut stamp = Sha256::new();
        stamp.update(FORMAT.to_le_bytes());
        stamp.update(env!("CARGO_PKG_VERSION").as_bytes());
        stamp.update(build.as_bytes());
        Self {
            directory,
            stamp: stamp.finalize().into(),
            known: None,
            carrier: None,
            host: None,
            writer: None,
            listed: std::collections::HashSet::new(),
        }
    }

    /// Keep the declarations of `lookups` in their file, when they hold
    /// them and no file of them is there yet, off the compile: the files
    /// of the results that read them hold their digest alone.
    pub(super) fn keep_lookups(&mut self, lookups: &Lookups) {
        let Some(list) = lookups.list() else {
            return;
        };
        if !self.listed.insert(*lookups.digest()) {
            return;
        }
        let list = std::sync::Arc::clone(list);
        let (stamp, key) = (self.stamp, *lookups.digest());
        let directory = self.directory.clone();
        let path = self.path(Entry {
            identity: "",
            kind: Kind::Lookups,
            key: &key,
        });
        self.hand_off(Box::new(move || {
            if path.is_file() {
                return;
            }
            let mut bytes = Vec::from(MAGIC.as_slice());
            bytes.extend_from_slice(&stamp);
            bytes.extend_from_slice(&key);
            if written::whole(|| rmp_serde::encode::write(&mut bytes, &*list)).is_ok() {
                Encoded(Some(bytes)).write(&directory, &path);
            }
        }));
    }

    /// `lookups` with their declarations, read from their file when they
    /// hold their digest alone; as they are when no file holds them.
    pub(super) fn listed(&self, lookups: &Lookups) -> Lookups {
        if lookups.list().is_some() {
            return lookups.clone();
        }
        let path = self.path(Entry {
            identity: "",
            kind: Kind::Lookups,
            key: lookups.digest(),
        });
        let list = std::fs::read(path).ok().and_then(|bytes| {
            let rest = bytes.strip_prefix(MAGIC.as_slice())?;
            let rest = rest.strip_prefix(self.stamp.as_slice())?;
            let rest = rest.strip_prefix(lookups.digest().as_slice())?;
            rmp_serde::from_slice::<Vec<Lookup>>(rest).ok()
        });
        match list {
            Some(list) => lookups.listed(list.into()),
            None => lookups.clone(),
        }
    }

    /// Serve a compile against `carrier`, its compiler's native carrier's
    /// identity: what a file may name holds it from now on.
    pub(super) fn serve(&mut self, carrier: Option<[u8; 32]>) {
        if self.carrier != carrier {
            self.carrier = carrier;
            self.known = None;
        }
    }

    /// Serve a compile against `host`, the registry its facades are
    /// installed in: what a file may name is found in it from now on.
    pub(super) fn serve_over(&mut self, host: &rawr_runtime::Shared<rawr_runtime::host::Registry>) {
        if self
            .host
            .as_ref()
            .is_none_or(|held| !rawr_runtime::Shared::ptr_eq(held, host))
        {
            self.host = Some(rawr_runtime::Shared::clone(host));
            self.known = None;
        }
    }

    /// What `entry`'s file holds, when this build wrote it at the entry's
    /// key and it decodes.
    pub(super) fn read<T: serde::de::DeserializeOwned>(
        &mut self,
        engine: &Engine,
        entry: Entry<'_>,
    ) -> Option<T> {
        let known = self.known(engine);
        decoded(&self.stamp, entry.key, &known, &self.path(entry))
    }

    /// Write `value` as `entry`'s file. A value naming a type no read
    /// would know, or a file that can't be written, is no file.
    pub(super) fn write<T: serde::Serialize>(
        &mut self,
        engine: &Engine,
        entry: Entry<'_>,
        value: &T,
    ) {
        let known = self.known(engine);
        let path = self.path(entry);
        encoded(&self.stamp, entry.key, &known, value).write(&self.directory, &path);
    }

    /// What the file named `name` holds, when this build wrote it and it
    /// decodes, naming what `registry` holds (#2736).
    pub fn read_named<T: serde::de::DeserializeOwned>(
        &self,
        registry: &rawr_runtime::host::Registry,
        name: &str,
    ) -> Option<T> {
        let key = Sha256::digest(name.as_bytes()).into();
        let path = self.path(Entry {
            identity: name,
            kind: Kind::Named,
            key: &key,
        });
        decoded(&self.stamp, &key, &named(registry), &path)
    }

    /// Write `value` as the file named `name`, naming what `registry`
    /// holds: a value naming what it doesn't is no file (#2736).
    pub fn write_named<T: serde::Serialize>(
        &self,
        registry: &rawr_runtime::host::Registry,
        name: &str,
        value: &T,
    ) {
        let key = Sha256::digest(name.as_bytes()).into();
        let path = self.path(Entry {
            identity: name,
            kind: Kind::Named,
            key: &key,
        });
        encoded(&self.stamp, &key, &named(registry), value).write(&self.directory, &path);
    }

    /// Write `value` as `entry`'s file off the compile that hands it off:
    /// a thread of the disk's encodes and writes it, after each write
    /// handed off before it. A reader finds the file as it was or as it
    /// is written, never part of it, and a runner that ends before the
    /// write is done keeps the file as it was (#2698).
    pub(super) fn write_later<T: serde::Serialize + Send + 'static>(
        &mut self,
        engine: &Engine,
        entry: Entry<'_>,
        value: T,
    ) {
        let known = self.known(engine);
        let (stamp, key) = (self.stamp, *entry.key);
        let (directory, path) = (self.directory.clone(), self.path(entry));
        self.hand_off(Box::new(move || {
            encoded(&stamp, &key, &known, &value).write(&directory, &path);
        }));
    }

    /// Write `value` as `entry`'s file off the compile, as `write_later`
    /// does, joined with what the file holds then: `join` takes `value`
    /// and what the file holds at the entry's key, when this build wrote
    /// it and it decodes, and gives what the file holds from then on. The
    /// file read and written in one job, after each write handed off
    /// before it, so a file keeps what each earlier runner and round kept
    /// in it unless `join` retires it (#2698).
    pub(super) fn join_later<N, O>(
        &mut self,
        engine: &Engine,
        entry: Entry<'_>,
        value: N,
        join: impl FnOnce(N, Option<O>) -> N + Send + 'static,
    ) where
        N: serde::Serialize + Send + 'static,
        O: serde::de::DeserializeOwned,
    {
        let known = self.known(engine);
        let (stamp, key) = (self.stamp, *entry.key);
        let (directory, path) = (self.directory.clone(), self.path(entry));
        self.hand_off(Box::new(move || {
            let held = decoded::<O>(&stamp, &key, &known, &path);
            let joined = join(value, held);
            encoded(&stamp, &key, &known, &joined).write(&directory, &path);
        }));
    }

    /// Remove `entry`'s file off the compile, after each write handed off
    /// before it: what an earlier format kept, which no read finds.
    pub(super) fn remove_later(&mut self, entry: Entry<'_>) {
        let path = self.path(entry);
        self.hand_off(Box::new(move || {
            let _ = std::fs::remove_file(path);
        }));
    }

    /// Remove, off the compile, each file of this disk's directory that
    /// no read of this build decodes: one another build wrote, by the
    /// stamp its header holds, and one of a format this build no longer
    /// reads or writes, as a source's one file of its part or of all its
    /// readings or bodies' lowerings. A partial file another write is
    /// still writing stays (D1153.6, #2698).
    pub fn collect_later(&mut self) {
        let (directory, stamp) = (self.directory.clone(), self.stamp);
        self.hand_off(Box::new(move || collect(&directory, &stamp)));
    }

    /// Whether `entry`'s file is there, whether or not it decodes.
    pub(super) fn holds(&self, entry: Entry<'_>) -> bool {
        self.path(entry).is_file()
    }

    /// Return once each write handed off so far is done.
    #[cfg(test)]
    pub(super) fn settle(&mut self) {
        let (done, settled) = std::sync::mpsc::channel();
        self.hand_off(Box::new(move || {
            let _ = done.send(());
        }));
        let _ = settled.recv();
    }

    /// Run `job` on the disk's writer, started the first time; on the
    /// caller's thread where no thread starts.
    fn hand_off(&mut self, job: Job) {
        #[cfg(not(target_arch = "wasm32"))]
        let job = {
            if self.writer.is_none() {
                self.writer = Writer::start();
            }
            match self.writer.as_ref().and_then(|writer| writer.jobs.as_ref()) {
                Some(jobs) => match jobs.send(job) {
                    Ok(()) => return,
                    Err(std::sync::mpsc::SendError(job)) => job,
                },
                None => job,
            }
        };
        job();
    }

    /// What a file may name: the runtime's own value types and those the
    /// engine's facades link, the engine's facades and the carrier of the
    /// compile it serves, found again when a facade was registered since.
    fn known(&mut self, engine: &Engine) -> Known {
        let registered = Engine::registered_facades();
        if let Some((found, known)) = &self.known
            && *found == registered
        {
            return known.clone();
        }
        let registry = self
            .host
            .as_deref()
            .unwrap_or_else(|| engine.host_registry());
        let known = Known::new(
            super::ty::Ty::native_type_ids().chain(registry.linked()),
            registry.facades(),
            self.carrier,
        );
        self.known = Some((registered, known.clone()));
        known
    }

    /// Run `read`, which writes or reads a kept value in memory, naming
    /// what a file of a compile against `registry` and `carrier` names
    /// (`known`).
    pub(super) fn in_memory<T>(
        registry: &rawr_runtime::host::Registry,
        carrier: Option<[u8; 32]>,
        read: impl FnOnce() -> T,
    ) -> T {
        Known::new(
            super::ty::Ty::native_type_ids().chain(registry.linked()),
            registry.facades(),
            carrier,
        )
        .within(|| written::whole(read))
    }

    fn path(&self, entry: Entry<'_>) -> PathBuf {
        let digest = Sha256::digest(entry.identity.as_bytes());
        let mut name = String::with_capacity(80);
        for byte in &digest[..16] {
            name.push_str(&format!("{byte:02x}"));
        }
        let (extension, keyed) = match entry.kind {
            Kind::Part(super::kept::Part::Bodies) => (".bodies", true),
            Kind::Part(super::kept::Part::Script) => (".script", true),
            Kind::Readings => (".readings", false),
            Kind::Reading => (".reading", true),
            Kind::Outline => (".outline", false),
            Kind::Text(super::interface::Text::Source) => (".text", false),
            Kind::Text(super::interface::Text::Script) => (".script-text", false),
            Kind::Walks => (".walks", false),
            Kind::Digests => (".digests", false),
            Kind::Instances => (".instances", false),
            Kind::Check => (".check", false),
            Kind::Bodies => (".body-lowerings", false),
            Kind::Body => (".body", true),
            Kind::Named => (".named", false),
            Kind::CheckedBody => (".check-body", true),
            Kind::Lookups => {
                // A list's file is named for its digest alone.
                let mut name = String::with_capacity(64);
                for byte in entry.key {
                    name.push_str(&format!("{byte:02x}"));
                }
                return self.directory.join("lookups").join(name);
            }
        };
        // A key's file of its own, named for its source and its key.
        if keyed {
            name.push('-');
            for byte in &entry.key[..16] {
                name.push_str(&format!("{byte:02x}"));
            }
            name.push_str(extension);
            return self.directory.join("keyed").join(name);
        }
        name.push_str(extension);
        self.directory.join(name)
    }
}

impl Writer {
    /// A writer on a thread of its own; `None` when no thread starts.
    #[cfg(not(target_arch = "wasm32"))]
    fn start() -> Option<Self> {
        let (jobs, received) = std::sync::mpsc::channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("rawr kept files".into())
            .spawn(move || {
                for job in received {
                    job();
                }
            })
            .ok()?;
        Some(Self {
            jobs: Some(jobs),
            thread: Some(thread),
        })
    }
}

impl Drop for Writer {
    /// Each write handed off is done before the disk is gone.
    fn drop(&mut self) {
        drop(self.jobs.take());
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The extensions of the files of a format no build reads now: a
/// source's one file of a part, of its readings, or of its bodies'
/// lowerings, straight under the directory.
const RETIRED: [&str; 4] = ["bodies", "script", "readings", "body-lowerings"];

/// Remove each file under `directory`, its `keyed` and `lookups` folders
/// among them, that the build `stamp` didn't write or of a format it no
/// longer reads (`Disk::collect_later`).
fn collect(directory: &Path, stamp: &[u8; 32]) {
    use std::io::Read as _;
    let folders = [
        (directory.to_path_buf(), true),
        (directory.join("keyed"), false),
        (directory.join("lookups"), false),
    ];
    for (folder, top) in folders {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
                continue;
            }
            let extension = path.extension().and_then(|extension| extension.to_str());
            if extension.is_some_and(|extension| extension.ends_with("partial")) {
                continue;
            }
            let retired = top && extension.is_some_and(|extension| RETIRED.contains(&extension));
            let mut header = [0; 36];
            let ours = std::fs::File::open(&path)
                .and_then(|mut file| file.read_exact(&mut header))
                .is_ok_and(|()| header[..4] == MAGIC[..] && header[4..] == stamp[..]);
            if retired || !ours {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
}

/// What a file kept against `registry` with no carrier may name.
fn named(registry: &rawr_runtime::host::Registry) -> Known {
    Known::new(
        super::ty::Ty::native_type_ids().chain(registry.linked()),
        registry.facades(),
        None,
    )
}

/// What the file at `path` holds, when the build `stamp` wrote it at
/// `key` and it decodes, naming what `known` knows.
fn decoded<T: serde::de::DeserializeOwned>(
    stamp: &[u8; 32],
    key: &[u8; 32],
    known: &Known,
    path: &Path,
) -> Option<T> {
    let bytes = std::fs::read(path).ok()?;
    let rest = bytes.strip_prefix(MAGIC.as_slice())?;
    let rest = rest.strip_prefix(stamp.as_slice())?;
    let rest = rest.strip_prefix(key.as_slice())?;
    known.within(|| rmp_serde::from_slice(rest)).ok()
}

/// A file's bytes: its header and the value it holds, or `None` for a
/// value naming a type no read would know.
struct Encoded(Option<Vec<u8>>);

/// `value` encoded as a file at `key` of the build `stamp`, naming what
/// `known` knows.
fn encoded<T: serde::Serialize>(
    stamp: &[u8; 32],
    key: &[u8; 32],
    known: &Known,
    value: &T,
) -> Encoded {
    let mut bytes = Vec::from(MAGIC.as_slice());
    bytes.extend_from_slice(stamp);
    bytes.extend_from_slice(key);
    // Each field written, as a file reads its fields back by position: a
    // field of the importer's vocabulary holding nothing is otherwise left
    // out, and the fields after it read in its place (#2698).
    let encoded = known.within(|| written::whole(|| rmp_serde::encode::write(&mut bytes, value)));
    Encoded(encoded.ok().map(|()| bytes))
}

/// Each partial file this process writes, numbered: two disks writing one
/// file at once never write the same partial file.
static PARTIALS: AtomicU64 = AtomicU64::new(0);

impl Encoded {
    /// Write the file at `path` in `directory` whole: to a partial file
    /// renamed over it, so a reader never finds part of it. A value no
    /// read would know removes the earlier file, another key's.
    fn write(self, directory: &Path, path: &Path) {
        let Some(bytes) = self.0 else {
            let _ = std::fs::remove_file(path);
            return;
        };
        let partial = path.with_extension(format!(
            "{}-{}.partial",
            std::process::id(),
            PARTIALS.fetch_add(1, Ordering::Relaxed)
        ));
        let written = std::fs::create_dir_all(path.parent().unwrap_or(directory))
            .and_then(|()| std::fs::write(&partial, &bytes))
            .and_then(|()| std::fs::rename(&partial, path));
        if written.is_err() {
            let _ = std::fs::remove_file(&partial);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Disk, Entry, Kind};
    use rawr_runtime::Engine;

    /// Collecting keeps what this build wrote and a partial file, and
    /// removes a file another build wrote and a source's one file of its
    /// part, an earlier format (D1153.6, #2698).
    #[test]
    fn collecting_removes_what_no_read_of_this_build_decodes() {
        let engine = Engine::new();
        let directory =
            std::env::temp_dir().join(format!("rawr-disk-collect-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let entry = |key: &'static [u8; 32]| Entry {
            identity: "src/main.rs",
            kind: Kind::Reading,
            key,
        };
        let mut other = Disk::new(directory.clone(), "another build");
        other.write(&engine, entry(&[1; 32]), &vec![1_u32]);
        let mut disk = Disk::new(directory.clone(), "this build");
        disk.write(&engine, entry(&[2; 32]), &vec![2_u32]);
        let part = Entry {
            identity: "src/main.rs",
            kind: Kind::Part(crate::kept::Part::Bodies),
            key: &[3; 32],
        };
        disk.write(&engine, part, &vec![3_u32]);
        let earlier = directory.join("0123.bodies");
        std::fs::write(&earlier, b"a part's one file").unwrap();
        let partial = directory.join("keyed").join("0123.reading.1-0.partial");
        std::fs::write(&partial, b"being written").unwrap();
        disk.collect_later();
        disk.settle();
        assert_eq!(
            disk.read::<Vec<u32>>(&engine, entry(&[2; 32])),
            Some(vec![2])
        );
        assert_eq!(disk.read::<Vec<u32>>(&engine, part), Some(vec![3]));
        assert!(
            !other.path(entry(&[1; 32])).exists(),
            "another build's file goes"
        );
        assert!(!earlier.exists(), "a file of an earlier format goes");
        assert!(partial.exists(), "a partial file stays");
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A file handed off to the disk's thread reads back as the value
    /// written, and of two writes of one file handed off in turn the later
    /// is the file, as the save that made each kept it (#2698).
    #[test]
    fn a_file_written_later_reads_back_as_the_last_write_of_it() {
        let engine = Engine::new();
        let directory =
            std::env::temp_dir().join(format!("rawr-disk-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let mut disk = Disk::new(directory.clone(), "a build");
        let entry = Entry {
            identity: "src/main.rs",
            kind: Kind::Readings,
            key: &[3; 32],
        };
        disk.write_later(&engine, entry, vec![1_u32, 2]);
        disk.write_later(&engine, entry, vec![1_u32, 2, 3]);
        disk.settle();
        assert_eq!(disk.read::<Vec<u32>>(&engine, entry), Some(vec![1, 2, 3]));
        disk.write(&engine, entry, &vec![4_u32]);
        assert_eq!(disk.read::<Vec<u32>>(&engine, entry), Some(vec![4]));
        let left = std::fs::read_dir(&directory)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|file| file.path().to_string_lossy().ends_with(".partial"))
            .count();
        assert_eq!(left, 0, "each partial file is renamed over its file");
        let _ = std::fs::remove_dir_all(&directory);
    }

    /// A kept part naming a crate's trait object that binds no associated
    /// type and no program callable, as iced's `Element` boxes a `dyn
    /// Widget` in the joined `Container`'s part, reads back from its file,
    /// which a later runner reuses. A file that left the object's empty
    /// fields out, as rawr wrote it before, is a miss, never another value
    /// (#2698).
    #[test]
    fn a_kept_trait_object_that_binds_nothing_reads_back() {
        use rawr_import_vocabulary::classify::representability::convert::Type;
        use rawr_import_vocabulary::classify::representability::object::Object;
        let engine = Engine::new();
        let directory =
            std::env::temp_dir().join(format!("rawr-disk-object-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let mut disk = Disk::new(directory.clone(), "a build");
        let entry = Entry {
            identity: "widget/src/container.rs#Container",
            kind: Kind::Part(crate::kept::Part::Bodies),
            key: &[5; 32],
        };
        let kept = vec![Type::Object(Box::new(Object::new(
            rawr_identity::object::Pointer::Boxed,
            rawr_identity::Definition::authenticated([7; 32]),
            Box::new([Type::Unit]),
            Vec::new(),
        )))];
        disk.write(&engine, entry, &kept);
        let mut later = Disk::new(directory.clone(), "a build");
        assert_eq!(later.read::<Vec<Type>>(&engine, entry), Some(kept.clone()));
        let mut left_out = Vec::from(super::MAGIC.as_slice());
        left_out.extend_from_slice(&disk.stamp);
        left_out.extend_from_slice(entry.key);
        rmp_serde::encode::write(&mut left_out, &kept).unwrap();
        std::fs::write(disk.path(entry), left_out).unwrap();
        assert_eq!(
            later.read::<Vec<Type>>(&engine, entry),
            None,
            "the fields after one left out don't read in its place"
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
