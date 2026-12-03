//! A store entry's guard: the file `.lock-<key>` beside the entry, whose
//! lock protects it. A retirement unlinks the guard once its entry is gone,
//! while it holds the guard (D1153.6). A process that opened the guard
//! before then locks an inode no path names any more, which guards
//! nothing, so every lock checks that the file it locked is still the one
//! at the guard's path, and opens the path again when it isn't.

use std::fs::{self, File};
use std::io;
use std::path::Path;

/// How a guard is locked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lock {
    /// By a reader: any number hold it at once.
    Shared,
    /// By a writer or a retirement: alone.
    Exclusive,
}

/// The guard file at `path`, made when missing, locked as `lock`. Never
/// waits: WouldBlock while a holder excludes the lock.
pub fn lock(path: &Path, lock: Lock) -> io::Result<File> {
    loop {
        let guard = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        let locked = match lock {
            Lock::Shared => guard.try_lock_shared(),
            Lock::Exclusive => guard.try_lock(),
        };
        locked.map_err(io::Error::from)?;
        if linked(&guard, path) {
            return Ok(guard);
        }
        // A copy of this descriptor in a process started meanwhile would
        // keep the lock past the close.
        drop(guard.unlock());
    }
}

/// Whether `file` is the file at `path`: false once a retirement unlinked
/// it, even when a new guard is at `path` since.
#[cfg(unix)]
pub fn linked(file: &File, path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    match (file.metadata(), fs::metadata(path)) {
        (Ok(held), Ok(named)) => held.dev() == named.dev() && held.ino() == named.ino(),
        _ => false,
    }
}

/// Whether `file` is the file at `path`. Without inode numbers, only
/// whether a file is at `path`.
#[cfg(not(unix))]
pub fn linked(_file: &File, path: &Path) -> bool {
    fs::metadata(path).is_ok()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;

    use super::{lock, Lock};

    /// A guard unlinked while a process held it open is no guard: the next
    /// lock through that process's path takes the new file at the path,
    /// and excludes a writer that holds the new file.
    #[test]
    fn a_lock_takes_the_guard_at_its_path_not_an_unlinked_one() {
        let root = std::env::temp_dir().join(format!("rawr-guard-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        fs::create_dir_all(&root).unwrap();
        let path = root.join(".lock-k");
        let reader = lock(&path, Lock::Shared).unwrap();
        reader.unlock().unwrap();
        let retirement = lock(&path, Lock::Exclusive).unwrap();
        fs::remove_file(&path).unwrap();
        retirement.unlock().unwrap();
        assert!(!super::linked(&reader, &path));
        let writer = lock(&path, Lock::Exclusive).unwrap();
        let error = lock(&path, Lock::Shared).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
        writer.unlock().unwrap();
        drop((reader, retirement, writer));
        drop(fs::remove_dir_all(&root));
    }
}
