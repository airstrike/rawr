//! What a compiler's interfaces made, each by the digest of what it was
//! made from, so the next interface makes only what reads something new:
//! this compile's, the compile before's, and, on the compiler's first, what
//! an earlier runner kept on disk (#1755, #1899).

use super::disk::{self, Disk};
use rawr_runtime::Engine;
use std::collections::BTreeMap;

/// The file of a memo holds each value's own key.
const KEY: [u8; 32] = [0; 32];

/// Values by the digest of what each was made from.
pub(super) struct Memo<V> {
    /// The runner's file that holds them.
    kind: disk::Kind,
    /// What this compile made or reused.
    kept: BTreeMap<[u8; 32], V>,
    /// What the compile before it made or reused.
    earlier: BTreeMap<[u8; 32], V>,
    /// Whether `earlier` holds what the disk held.
    loaded: bool,
    /// Whether this compile made a value the disk doesn't hold.
    made: bool,
}

impl<V: Clone + serde::Serialize + serde::de::DeserializeOwned> Memo<V> {
    /// None made yet; a runner keeps them in its file of `kind`.
    pub(super) const fn new(kind: disk::Kind) -> Self {
        Self {
            kind,
            kept: BTreeMap::new(),
            earlier: BTreeMap::new(),
            loaded: false,
            made: false,
        }
    }

    /// What was made at `key`: by this compile, by the compile before, or,
    /// on the compiler's first, by an earlier runner that kept it in
    /// `disk`.
    fn find(&mut self, engine: &Engine, disk: Option<&mut Disk>, key: &[u8; 32]) -> Option<V> {
        if let Some(value) = self.kept.get(key) {
            return Some(value.clone());
        }
        if !self.loaded
            && let Some(disk) = disk
        {
            self.loaded = true;
            let stored = disk.read::<BTreeMap<[u8; 32], V>>(engine, self.entry());
            for (key, value) in stored.into_iter().flatten() {
                self.earlier.entry(key).or_insert(value);
            }
        }
        let value = self.earlier.remove(key)?;
        self.kept.insert(*key, value.clone());
        Some(value)
    }

    /// What was made at `key`, else `make`'s, kept at `key`.
    pub(super) fn get_or_make(
        &mut self,
        engine: &Engine,
        disk: Option<&mut Disk>,
        key: &[u8; 32],
        make: impl FnOnce() -> Option<V>,
    ) -> Option<V> {
        if let Some(value) = self.find(engine, disk, key) {
            return Some(value);
        }
        let value = make()?;
        self.keep(*key, value.clone());
        Some(value)
    }

    /// Keep `value`, made at `key`.
    fn keep(&mut self, key: [u8; 32], value: V) {
        self.kept.insert(key, value);
        self.made = true;
    }

    /// A compile begins: what the last one kept is its earlier.
    pub(super) fn begin(&mut self) {
        if !self.kept.is_empty() {
            self.earlier = std::mem::take(&mut self.kept);
        }
    }

    /// The compile succeeded: `disk` holds what it kept, when it made
    /// something, written by the disk's thread off the save (#2698).
    pub(super) fn succeeded(&mut self, engine: &Engine, disk: Option<&mut Disk>)
    where
        V: Send + 'static,
    {
        if let Some(disk) = disk
            && std::mem::take(&mut self.made)
        {
            disk.write_later(engine, self.entry(), self.kept.clone());
        }
    }

    /// What this compile kept.
    #[cfg(test)]
    pub(super) fn kept(&self) -> &BTreeMap<[u8; 32], V> {
        &self.kept
    }

    /// What `disk` holds of them, once each write handed off is done.
    #[cfg(test)]
    pub(super) fn stored(&self, engine: &Engine, disk: &mut Disk) -> Option<BTreeMap<[u8; 32], V>> {
        disk.settle();
        disk.read(engine, self.entry())
    }

    const fn entry(&self) -> disk::Entry<'static> {
        disk::Entry {
            identity: "",
            kind: self.kind,
            key: &KEY,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Disk, Memo};
    use rawr_runtime::Engine;

    /// What a compile kept is on disk once its write, handed off to the
    /// disk's thread, is done, and of two compiles' writes the later is
    /// the file: a respawned runner reads what the last compile kept
    /// (#2698).
    #[test]
    fn a_memos_file_written_later_holds_what_the_last_compile_kept() {
        let engine = Engine::new();
        let directory =
            std::env::temp_dir().join(format!("rawr-memo-later-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&directory);
        let mut disk = Disk::new(directory.clone(), "a build");
        let mut memo = Memo::<u32>::new(super::disk::Kind::Digests);
        for (key, value) in [([1; 32], 1), ([2; 32], 2)] {
            memo.begin();
            memo.get_or_make(&engine, Some(&mut disk), &key, || Some(value));
            memo.succeeded(&engine, Some(&mut disk));
        }
        assert_eq!(
            memo.stored(&engine, &mut disk).as_ref(),
            Some(memo.kept()),
            "the file holds the last compile's"
        );
        let mut respawned = Memo::<u32>::new(super::disk::Kind::Digests);
        assert_eq!(
            respawned.get_or_make(&engine, Some(&mut disk), &[2; 32], || None),
            Some(2)
        );
        let _ = std::fs::remove_dir_all(&directory);
    }
}
