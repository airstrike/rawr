//! Extraction tables shared per machine, in bindings under rawr's home.
//!
//! A guard beside each entry protects its table, metadata and publication
//! generation together. Replacing a directory never replaces its guard. It
//! is unlinked only once its entry is gone, by its exclusive holder, and
//! every lock opens it again when it locked an unlinked one
//! (`rawr_location::env::guard`). Every lock attempt is nonblocking: a busy
//! cache is a miss or a skipped publication/eviction, never a reason to
//! delay a run (D608.7).

use std::fs::{self, File};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use rawr_location::env::guard::{self, Lock};

pub(crate) const TABLE: &str = "table.json";
const GENERATION: &str = ".generation";

/// A lock on a guard file, released when this goes. A process another
/// thread starts holds a copy of every open descriptor until it execs, and
/// closing a descriptor releases its lock only once every copy is closed,
/// so dropping the file alone can leave the lock held for that moment.
/// Unlocking releases it through every copy at once.
pub(crate) struct Held(File);

impl Held {
    /// `file` locked shared, or `None` while an exclusive holder has it.
    pub(crate) fn shared(file: File) -> Option<Self> {
        file.try_lock_shared().ok()?;
        Some(Self(file))
    }

    /// `file` locked exclusively: WouldBlock while anyone else holds it.
    pub(crate) fn exclusive(file: File) -> io::Result<Self> {
        file.try_lock().map_err(io::Error::from)?;
        Ok(Self(file))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// A hold on the exact publication whose files a reader consumes.
pub(crate) struct Lease {
    _lock: Held,
    generation: String,
}

impl Lease {
    /// The publication observed while acquiring this lease.
    pub(crate) fn generation(&self) -> &str {
        &self.generation
    }
}

/// The guard of `key` in `bindings`, locked as `lock`. Never waits.
fn guard(bindings: &Path, key: &str, lock: Lock) -> io::Result<Held> {
    guard::lock(&guard_path(bindings, key), lock).map(Held)
}

fn guard_path(bindings: &Path, key: &str) -> PathBuf {
    bindings.join(format!(".lock-{key}"))
}

/// Unlink the guard `held` of `key` once its entry is gone. Only its
/// exclusive holder may: a reader that opened it before then finds its
/// inode unlinked and opens the guard again.
fn unlink_if_vacant(bindings: &Path, key: &str, held: Held) {
    if !bindings.join(key).exists() {
        let _ = fs::remove_file(guard_path(bindings, key));
    }
    drop(held);
}

fn lease(bindings: &Path, key: &str) -> Option<Lease> {
    let lock = guard(bindings, key, Lock::Shared).ok()?;
    let generation = fs::read_to_string(bindings.join(key).join(GENERATION)).ok()?;
    if generation.is_empty() {
        return None;
    }
    Some(Lease {
        _lock: lock,
        generation,
    })
}

/// Read a table while retaining its publication lease. Its caller can read
/// the metadata under the same lease without mixing publications.
#[cfg(test)]
pub(crate) fn read(bindings: &Path, key: &str) -> Option<(Lease, Vec<u8>)> {
    let lease = lease(bindings, key)?;
    let bytes = fs::read(bindings.join(key).join(TABLE)).ok()?;
    Some((lease, bytes))
}

/// Hold the current publication of `key` for a reader of its own files.
pub(crate) fn hold(bindings: &Path, key: &str) -> Option<Lease> {
    lease(bindings, key)
}

/// The current publication, read under its guard without loading the table.
pub(crate) fn generation(bindings: &Path, key: &str) -> Option<String> {
    Some(lease(bindings, key)?.generation)
}

/// Publish all files as one generation. A reader of this key makes the
/// publication return WouldBlock; the existing entry remains unchanged.
pub(crate) fn publish(bindings: &Path, key: &str, files: &[(&str, &[u8])]) -> io::Result<()> {
    publish_with(bindings, key, None, files)
}

/// Publish `files` with the table at `table` moved in as the entry's own,
/// so the entry holds the only copy. A table on another file system is
/// copied, and its source removed once the entry is in place; a failed
/// publication leaves it where it was.
pub(crate) fn publish_moving(
    bindings: &Path,
    key: &str,
    table: &Path,
    files: &[(&str, &[u8])],
) -> io::Result<()> {
    publish_with(bindings, key, Some(table), files)
}

fn publish_with(
    bindings: &Path,
    key: &str,
    table: Option<&Path>,
    files: &[(&str, &[u8])],
) -> io::Result<()> {
    fs::create_dir_all(bindings)?;
    let _lock = guard(bindings, key, Lock::Exclusive)?;
    let id = unique();
    let staging = bindings.join(format!(".staging-{key}.{id}"));
    let mut moved = false;
    let written = (|| -> io::Result<()> {
        fs::create_dir(&staging)?;
        fs::write(staging.join(GENERATION), &id)?;
        if let Some(table) = table {
            moved = fs::rename(table, staging.join(TABLE)).is_ok();
            if !moved {
                fs::copy(table, staging.join(TABLE))?;
            }
        }
        for (name, bytes) in files {
            let mut file = io::BufWriter::new(File::create(staging.join(name))?);
            file.write_all(bytes)?;
            file.flush()?;
        }
        replace(
            &staging,
            &bindings.join(key),
            &bindings.join(format!(".retired-{key}.{id}")),
        )
    })();
    match (&written, table) {
        (Ok(()), Some(table)) if !moved => {
            let _ = fs::remove_file(table);
        }
        (Err(_), Some(table)) if moved => {
            let _ = fs::rename(staging.join(TABLE), table);
        }
        _ => {}
    }
    if written.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    written
}

/// What a publication keeps of the generation it replaces, and adds.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) struct Extension {
    /// The names of the current generation's files the new one keeps.
    pub(crate) kept: Vec<String>,
    /// Each file the new generation adds, by its name.
    pub(crate) added: Vec<(String, Vec<u8>)>,
}

/// Publish a generation that keeps files of the current one and adds
/// others. `extend` reads the current entry's directory, which may not
/// exist, under the key's exclusive guard, and says which of its files the
/// new generation keeps and which it adds. A kept file is linked, not
/// written again: files are never changed once published, so the link is
/// the same bytes, and publishing costs only what it adds. A reader of this
/// key makes the publication return WouldBlock; the existing entry remains
/// unchanged.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn extend(
    bindings: &Path,
    key: &str,
    extend: impl FnOnce(&Path) -> io::Result<Extension>,
) -> io::Result<()> {
    fs::create_dir_all(bindings)?;
    let _lock = guard(bindings, key, Lock::Exclusive)?;
    let entry = bindings.join(key);
    let Extension { kept, added } = extend(&entry)?;
    let id = unique();
    let staging = bindings.join(format!(".staging-{key}.{id}"));
    let written = (|| -> io::Result<()> {
        fs::create_dir(&staging)?;
        fs::write(staging.join(GENERATION), &id)?;
        for name in &kept {
            let (from, to) = (entry.join(name), staging.join(name));
            if fs::hard_link(&from, &to).is_err() {
                fs::copy(&from, &to)?;
            }
        }
        for (name, bytes) in &added {
            let mut file = io::BufWriter::new(File::create(staging.join(name))?);
            file.write_all(bytes)?;
            file.flush()?;
        }
        replace(
            &staging,
            &entry,
            &bindings.join(format!(".retired-{key}.{id}")),
        )
    })();
    if written.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    written
}

/// The exclusive key guard stays held across both renames and rollback.
fn replace(staging: &Path, entry: &Path, retired: &Path) -> io::Result<()> {
    let replaced = match fs::rename(entry, retired) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::NotFound => false,
        Err(error) => return Err(error),
    };
    if let Err(error) = fs::rename(staging, entry) {
        if replaced {
            fs::rename(retired, entry)?;
        }
        return Err(error);
    }
    if replaced {
        let _ = fs::remove_dir_all(retired);
    }
    Ok(())
}

/// Remove an entry, and then its guard, only when no reader holds the
/// guard.
pub(crate) fn evict(bindings: &Path, key: &str) {
    if let Ok(lock) = guard(bindings, key, Lock::Exclusive) {
        let _ = fs::remove_dir_all(bindings.join(key));
        unlink_if_vacant(bindings, key, lock);
    }
}

/// Remove the writes under `bindings` their writers abandoned: a staged
/// or retired directory whose key's guard no writer holds, as only a
/// writer holding it makes one. Entries themselves go by reference
/// (D1153.6), never here. Skips every busy key and never waits.
pub(crate) fn reclaim(bindings: &Path) {
    let Ok(entries) = fs::read_dir(bindings) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(".retired-") && !name.starts_with(".staging-") {
            continue;
        }
        // The name carries the key even if a writer died before its first
        // file. Older temporary names ended with pid-nanoseconds.
        let Some(key) = temporary_key(&name) else {
            continue;
        };
        let Ok(lock) = guard(bindings, key, Lock::Exclusive) else {
            continue;
        };
        let _ = fs::remove_dir_all(entry.path());
        unlink_if_vacant(bindings, key, lock);
    }
}

fn temporary_key(name: &str) -> Option<&str> {
    let suffix = name
        .strip_prefix(".staging-")
        .or_else(|| name.strip_prefix(".retired-"))?;
    suffix
        .rsplit_once('.')
        .map(|(key, _)| key)
        .or_else(|| suffix.rsplitn(3, '-').nth(2))
}

fn unique() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    format!("{}-{nanos}-{sequence}", std::process::id())
}

/// Whether test `name` (its path as the harness lists it) runs in this
/// process. A process spawned by another thread holds a copy of every open
/// descriptor until it execs, and with it any lock that descriptor holds,
/// so a lock this test took on a bare file and dropped without a
/// [`Held`] can still be held for that moment. Outside
/// its own process, this runs `name` alone in a fresh copy of the test
/// binary, where no other test spawns, asserts that it passed, and answers
/// false.
#[cfg(test)]
pub(crate) fn alone(name: &str) -> bool {
    const ALONE: &str = "RAWR_TEST_ALONE";
    if std::env::var_os(ALONE).is_some_and(|alone| alone == name) {
        return true;
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", name, "--test-threads=1"])
        .env(ALONE, name)
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        output.status.success() && stdout.contains("1 passed"),
        "{name} alone:\n{stdout}\n{}",
        String::from_utf8_lossy(&output.stderr),
    );
    false
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{evict, generation, guard, publish, read, reclaim, replace, unique, Lock};
    use super::{fs, io, TABLE};

    fn scratch() -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../target/tests")
            .join(format!("bindings-home-{}", unique()));
        fs::create_dir_all(&root).unwrap();
        root
    }

    #[test]
    fn a_reader_keeps_table_metadata_and_generation_together() {
        let root = scratch();
        publish(
            &root,
            "crate",
            &[(TABLE, b"old"), ("meta.json", b"old metadata")],
        )
        .unwrap();
        let (lease, bytes) = read(&root, "crate").unwrap();
        let old = lease.generation().to_owned();
        let error = publish(
            &root,
            "crate",
            &[(TABLE, b"new"), ("meta.json", b"new metadata")],
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        evict(&root, "crate");
        assert_eq!(bytes, b"old");
        assert_eq!(
            fs::read(root.join("crate/meta.json")).unwrap(),
            b"old metadata"
        );
        assert_eq!(generation(&root, "crate").as_deref(), Some(old.as_str()));
        drop(lease);
        publish(
            &root,
            "crate",
            &[(TABLE, b"new"), ("meta.json", b"new metadata")],
        )
        .unwrap();
        let (lease, bytes) = read(&root, "crate").unwrap();
        assert_ne!(lease.generation(), old);
        assert_eq!(bytes, b"new");
        assert_eq!(
            fs::read(root.join("crate/meta.json")).unwrap(),
            b"new metadata"
        );
        drop(lease);
        fs::remove_dir_all(root).unwrap();
    }

    /// A reader's entry stays through a publication and a reclaim: only
    /// abandoned writes go, never an entry.
    #[test]
    fn reclaiming_and_a_writer_never_remove_a_readers_entry() {
        let root = scratch();
        publish(&root, "crate", &[(TABLE, b"old")]).unwrap();
        let (lease, _) = read(&root, "crate").unwrap();
        reclaim(&root);
        assert!(root.join("crate/table.json").is_file());
        drop(lease);
        reclaim(&root);
        assert!(root.join("crate/table.json").is_file());
        assert!(root.join(".lock-crate").is_file());
        fs::remove_dir_all(root).unwrap();
    }

    /// A copy of a guard's descriptor, as a process started meanwhile
    /// holds one, keeps no lock its holder has let go: a reader's lease and
    /// a writer's exclusive guard both end when they are dropped (#1026).
    #[test]
    fn a_copied_descriptor_keeps_no_lock_its_holder_let_go() {
        let root = scratch();
        publish(&root, "crate", &[(TABLE, b"old")]).unwrap();
        let (lease, _) = read(&root, "crate").unwrap();
        let reader = lease._lock.0.try_clone().unwrap();
        drop(lease);
        publish(&root, "crate", &[(TABLE, b"new")]).unwrap();
        let writer = guard(&root, "crate", Lock::Exclusive).unwrap();
        let copy = writer.0.try_clone().unwrap();
        drop(writer);
        let (lease, bytes) = read(&root, "crate").unwrap();
        assert_eq!(bytes, b"new");
        drop((lease, reader, copy));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn failed_replacement_restores_the_previous_entry() {
        let root = scratch();
        let entry = root.join("crate");
        fs::create_dir(&entry).unwrap();
        fs::write(entry.join(TABLE), "old").unwrap();
        let error = replace(&root.join("missing"), &entry, &root.join("retired")).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read(entry.join(TABLE)).unwrap(), b"old");
        assert!(!root.join("retired").exists());
        fs::remove_dir_all(root).unwrap();
    }

    /// A staged write whose writer died goes at the next reclaim, however
    /// recent; one whose writer holds its key's guard stays.
    #[test]
    fn an_abandoned_write_without_payload_is_reclaimed() {
        let root = scratch();
        let abandoned = root.join(".staging-crate.1-2-3");
        let writing = root.join(".staging-other.4-5-6");
        fs::create_dir(&abandoned).unwrap();
        fs::create_dir(&writing).unwrap();
        let writer = guard(&root, "other", Lock::Exclusive).unwrap();
        reclaim(&root);
        assert!(!abandoned.exists());
        assert!(writing.exists());
        drop(writer);
        reclaim(&root);
        assert!(!writing.exists());
        fs::remove_dir_all(root).unwrap();
    }
}
