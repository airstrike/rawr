//! Canonical bounded Rawr snapshot transport bound to sealed digest evidence.

use std::ops::Range;

use sha2::{Digest as _, Sha256};

const ENTRY_DOMAIN: &[u8] = b"rawr.snapshot.entry/v4";
const KEY_BYTES: usize = 64;

/// Owned exact snapshot frames whose digest equals one sealed snapshot.
#[derive(Clone)]
pub struct Bytes {
    framed: Box<[u8]>,
    digest: [u8; 32],
}

/// Single-buffer canonical entry/file capture.
pub struct Capture {
    framed: Vec<u8>,
    entry: bool,
    /// Whether the entry package's features are framed, which they are
    /// before the first file.
    features: bool,
    /// Whether the named files are framed, which they are after the
    /// features and before the first file.
    named: bool,
    /// Whether the carried files are framed, which they are after the
    /// named files and before the first file.
    carried: bool,
    files: usize,
    previous: Option<Range<usize>>,
    items: usize,
    bytes: usize,
    item_limit: usize,
    byte_limit: usize,
}

/// One file a snapshot takes from disk, with the length and digest its
/// contents had when they were framed.
pub struct Source<'bytes> {
    path: &'bytes str,
    length: usize,
    digest: [u8; 32],
}

impl Source<'_> {
    /// The file's path, as framed.
    #[must_use]
    pub const fn path(&self) -> &str {
        self.path
    }

    /// The length of the file's contents when they were framed.
    #[must_use]
    pub const fn length(&self) -> usize {
        self.length
    }

    /// The digest of the file's contents when they were framed.
    #[must_use]
    pub const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }
}

impl Bytes {
    /// The digest these bytes were bound to.
    #[must_use]
    pub const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }

    /// The files these bytes take from disk: each named file by its framed
    /// length and digest, then each framed file by its contents. A carried
    /// file isn't one: what it held when framed is the input, whatever it
    /// holds now.
    pub fn sources(&self) -> Result<Vec<Source<'_>>, Error> {
        let mut cursor = self
            .framed
            .strip_prefix(ENTRY_DOMAIN)
            .ok_or(Error::Malformed)?;
        // The transport was validated when it was bound; this re-parse only
        // reads the exact framed fields.
        take_string_field(&mut cursor)?;
        take_features(&mut cursor)?;
        let named = take_named(&mut cursor)?;
        take_carried(&mut cursor)?;
        let mut sources = named
            .into_iter()
            .map(|named| Source {
                path: named.path,
                length: named.length,
                digest: named.digest,
            })
            .collect::<Vec<_>>();
        while !cursor.is_empty() {
            let path = take_string_field(&mut cursor)?;
            let contents = take_bytes(&mut cursor)?;
            sources.try_reserve(1).map_err(|_| Error::Allocation)?;
            sources.push(Source {
                path,
                length: contents.len(),
                digest: Sha256::digest(contents).into(),
            });
        }
        Ok(sources)
    }

    /// Decode already-framed bytes and bind them to exact snapshot evidence.
    pub fn decode(expected: crate::surface::Snapshot, framed: Box<[u8]>) -> Result<Self, Error> {
        validate(&framed)?;
        let digest: [u8; 32] = Sha256::digest(&framed).into();
        if digest != *expected.as_bytes() {
            return Err(Error::Mismatch);
        }
        Ok(Self { framed, digest })
    }

    /// Start one canonical capture using the same snapshot limits.
    #[must_use]
    pub fn capture(limits: &rawr_import_vocabulary::limits::Limits) -> Capture {
        Capture {
            framed: Vec::new(),
            entry: false,
            features: false,
            named: false,
            carried: false,
            files: 0,
            previous: None,
            items: 0,
            bytes: 0,
            item_limit: limits.items,
            byte_limit: limits.json_bytes,
        }
    }

    /// The snapshot these bytes are.
    pub(crate) const fn snapshot(&self) -> crate::surface::Snapshot {
        crate::surface::Snapshot::from_rawr_digest(self.digest)
    }

    /// These bytes with each carried file as it is on disk now: a check's
    /// records of what runs from source (D1140), which a runner's round
    /// grew as it compiled the save these bytes are. A new process of the
    /// runner then starts from what that round read, as the instances the
    /// save added. A carried file that can't be read keeps its framed
    /// contents.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn carried_now(self) -> Result<Self, Error> {
        let Some(framed) = self.recarried()? else {
            return Ok(self);
        };
        validate(&framed)?;
        let digest = Sha256::digest(&framed).into();
        Ok(Self {
            framed: framed.into_boxed_slice(),
            digest,
        })
    }

    /// The framing with each carried file's contents on disk now, `None`
    /// when none changed.
    #[cfg(not(target_arch = "wasm32"))]
    fn recarried(&self) -> Result<Option<Vec<u8>>, Error> {
        let framed = &self.framed[..];
        let mut cursor = framed.strip_prefix(ENTRY_DOMAIN).ok_or(Error::Malformed)?;
        take_string(&mut cursor)?;
        take_features(&mut cursor)?;
        take_named(&mut cursor)?;
        let start = framed.len() - cursor.len();
        let carried = take_carried(&mut cursor)?;
        let end = framed.len() - cursor.len();
        let current = carried
            .iter()
            .map(|&(path, contents)| {
                let now = std::fs::read(path).ok();
                (path, now.filter(|now| now[..] != *contents))
            })
            .collect::<Vec<_>>();
        if current.iter().all(|(_, now)| now.is_none()) {
            return Ok(None);
        }
        let mut next = Vec::with_capacity(framed.len());
        next.extend_from_slice(&framed[..start]);
        push_length(&mut next, current.len())?;
        for ((path, now), &(_, framed)) in current.iter().zip(&carried) {
            let contents = now.as_deref().unwrap_or(framed);
            push_length(&mut next, path.len())?;
            next.extend_from_slice(path.as_bytes());
            push_length(&mut next, contents.len())?;
            next.extend_from_slice(contents);
        }
        next.extend_from_slice(&framed[end..]);
        Ok(Some(next))
    }

    /// Frames `framed` with the digest they hash to, for a test.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub fn fixture(framed: Box<[u8]>) -> Self {
        let digest = Sha256::digest(&framed).into();
        Self { framed, digest }
    }

    pub fn matches(&self, expected: crate::surface::Snapshot) -> bool {
        self.digest == *expected.as_bytes()
    }

    pub fn framed(&self) -> &[u8] {
        &self.framed
    }

    pub fn into_inner(self) -> Box<[u8]> {
        self.framed
    }
}

impl Capture {
    /// The bytes framed so far.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub fn framed(&self) -> &[u8] {
        &self.framed
    }

    /// Frame the exact application entry before any file.
    pub fn entry(&mut self, path: &str) -> Result<(), Error> {
        if self.entry || self.items != 0 {
            return Err(Error::Order);
        }
        let charge = self.charged(1, path.len())?;
        self.reserve(ENTRY_DOMAIN.len() + 8 + path.len())?;
        self.framed.extend_from_slice(ENTRY_DOMAIN);
        push_length(&mut self.framed, path.len())?;
        self.framed.extend_from_slice(path.as_bytes());
        (self.items, self.bytes) = charge;
        self.entry = true;
        Ok(())
    }

    /// Frame the entry package's configuration (the features Cargo enabled
    /// and the options rustc sets, as `rustc --print cfg` lines), after the
    /// entry and before any file: their count, then each line. A capture
    /// that frames none has none.
    pub fn features<'a>(&mut self, names: impl IntoIterator<Item = &'a str>) -> Result<(), Error> {
        if !self.entry {
            return Err(Error::MissingEntry);
        }
        if self.features || self.named || self.files != 0 {
            return Err(Error::Order);
        }
        let names = names.into_iter().collect::<Vec<_>>();
        let oversized = Error::Oversized {
            limit: frame_limit(),
            actual: usize::MAX,
        };
        let Some(retained) = names
            .iter()
            .try_fold(0_usize, |bytes, name| bytes.checked_add(name.len()))
        else {
            return Err(oversized);
        };
        // The count's length and each name's.
        let additional = names
            .len()
            .checked_add(1)
            .and_then(|lengths| lengths.checked_mul(8))
            .and_then(|lengths| lengths.checked_add(retained))
            .ok_or(oversized)?;
        let charge = self.charged(0, retained)?;
        self.reserve(additional)?;
        push_length(&mut self.framed, names.len())?;
        for name in names {
            push_length(&mut self.framed, name.len())?;
            self.framed.extend_from_slice(name.as_bytes());
        }
        (self.items, self.bytes) = charge;
        self.features = true;
        Ok(())
    }

    /// Frame the files named by their contents' digest, after the features
    /// and before any file: their count, then each one's path, length and
    /// digest, in canonical path order. A capture that frames none has none.
    pub fn named<'a>(
        &mut self,
        files: impl IntoIterator<Item = crate::surface::Named<'a>>,
    ) -> Result<(), Error> {
        if !self.entry {
            return Err(Error::MissingEntry);
        }
        if !self.features {
            self.features([])?;
        }
        if self.named || self.carried || self.files != 0 {
            return Err(Error::Order);
        }
        let files = files.into_iter().collect::<Vec<_>>();
        if files.windows(2).any(|pair| pair[0].path >= pair[1].path) {
            return Err(Error::Order);
        }
        let oversized = Error::Oversized {
            limit: frame_limit(),
            actual: usize::MAX,
        };
        let Some(retained) = files.iter().try_fold(0_usize, |bytes, file| {
            bytes.checked_add(file.path.len())?.checked_add(40)
        }) else {
            return Err(oversized);
        };
        // The count's length, and each path's length and the file's.
        let additional = files
            .len()
            .checked_mul(16)
            .and_then(|lengths| lengths.checked_add(8))
            .and_then(|lengths| lengths.checked_add(retained))
            .ok_or(oversized)?;
        let charge = self.charged(files.len(), retained)?;
        self.reserve(additional)?;
        push_length(&mut self.framed, files.len())?;
        for file in &files {
            push_length(&mut self.framed, file.path.len())?;
            self.framed.extend_from_slice(file.path.as_bytes());
            push_length(&mut self.framed, file.length)?;
            self.framed.extend_from_slice(file.digest);
        }
        (self.items, self.bytes) = charge;
        self.files = self.files.checked_add(files.len()).ok_or(Error::Limit {
            resource: "snapshot source inputs",
            limit: self.item_limit,
            actual: usize::MAX,
        })?;
        self.named = true;
        Ok(())
    }

    /// Frame the files carried as inputs no save changes, after the named
    /// files and before any file: their count, then each one's path and
    /// contents, in canonical path order. Their framed contents are the
    /// input, whatever the file holds later, so freshness never reads them
    /// again: a check's records of what runs from source (D1140), which a
    /// runner's round may grow while a save is prepared. A capture that
    /// frames none has none.
    pub fn carried<'a>(
        &mut self,
        files: impl IntoIterator<Item = (&'a str, &'a [u8])>,
    ) -> Result<(), Error> {
        if !self.entry {
            return Err(Error::MissingEntry);
        }
        if !self.named {
            self.named([])?;
        }
        // The named files count among the files; a framed file follows.
        if self.carried || self.previous.is_some() {
            return Err(Error::Order);
        }
        let files = files.into_iter().collect::<Vec<_>>();
        if files.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
            return Err(Error::Order);
        }
        let oversized = Error::Oversized {
            limit: frame_limit(),
            actual: usize::MAX,
        };
        let Some(retained) = files.iter().try_fold(0_usize, |bytes, (path, contents)| {
            bytes.checked_add(path.len())?.checked_add(contents.len())
        }) else {
            return Err(oversized);
        };
        // The count's length, and each path's length and the contents'.
        let additional = files
            .len()
            .checked_mul(16)
            .and_then(|lengths| lengths.checked_add(8))
            .and_then(|lengths| lengths.checked_add(retained))
            .ok_or(oversized)?;
        let charge = self.charged(files.len(), retained)?;
        self.reserve(additional)?;
        push_length(&mut self.framed, files.len())?;
        for (path, contents) in &files {
            push_length(&mut self.framed, path.len())?;
            self.framed.extend_from_slice(path.as_bytes());
            push_length(&mut self.framed, contents.len())?;
            self.framed.extend_from_slice(contents);
        }
        (self.items, self.bytes) = charge;
        self.files = self.files.checked_add(files.len()).ok_or(Error::Limit {
            resource: "snapshot source inputs",
            limit: self.item_limit,
            actual: usize::MAX,
        })?;
        self.carried = true;
        Ok(())
    }

    /// Frame one canonically ordered file without cloning its contents.
    pub fn file(&mut self, path: &str, contents: &[u8]) -> Result<(), Error> {
        if !self.entry {
            return Err(Error::MissingEntry);
        }
        if !self.carried {
            self.carried([])?;
        }
        if self.previous.as_ref().is_some_and(|range| {
            self.framed
                .get(range.clone())
                .is_none_or(|previous| previous >= path.as_bytes())
        }) {
            return Err(Error::Order);
        }
        let retained = path.len().checked_add(contents.len()).ok_or(Error::Limit {
            resource: "snapshot retained bytes",
            limit: self.byte_limit,
            actual: usize::MAX,
        })?;
        let charge = self.charged(1, retained)?;
        let additional = 8_usize
            .checked_add(path.len())
            .and_then(|bytes| bytes.checked_add(8))
            .and_then(|bytes| bytes.checked_add(contents.len()))
            .ok_or(Error::Oversized {
                limit: frame_limit(),
                actual: usize::MAX,
            })?;
        self.reserve(additional)?;
        push_length(&mut self.framed, path.len())?;
        let start = self.framed.len();
        self.framed.extend_from_slice(path.as_bytes());
        let end = self.framed.len();
        push_length(&mut self.framed, contents.len())?;
        self.framed.extend_from_slice(contents);
        (self.items, self.bytes) = charge;
        self.previous = Some(start..end);
        self.files = self.files.checked_add(1).ok_or(Error::Limit {
            resource: "snapshot source inputs",
            limit: self.item_limit,
            actual: usize::MAX,
        })?;
        Ok(())
    }

    /// Move the sole retained buffer into transport proof if its digest is exact.
    pub fn bind(mut self, expected: crate::surface::Snapshot) -> Result<Bytes, Error> {
        if !self.entry {
            return Err(Error::MissingEntry);
        }
        if self.files == 0 {
            return Err(Error::EmptySnapshot);
        }
        let framed = std::mem::take(&mut self.framed).into_boxed_slice();
        Bytes::decode(expected, framed)
    }

    /// Charge items and bytes cumulatively; checked-arithmetic overflow is
    /// terminal. The physical bound on the
    /// retained buffer is the IPC frame ceiling enforced by `reserve`.
    fn charged(&mut self, items: usize, bytes: usize) -> Result<(usize, usize), Error> {
        let items = self.items.checked_add(items).ok_or(Error::Limit {
            resource: "snapshot retained items",
            limit: self.item_limit,
            actual: usize::MAX,
        })?;
        let bytes = self.bytes.checked_add(bytes).ok_or(Error::Limit {
            resource: "snapshot retained bytes",
            limit: self.byte_limit,
            actual: usize::MAX,
        })?;
        Ok((items, bytes))
    }

    fn reserve(&mut self, additional: usize) -> Result<(), Error> {
        let actual = self
            .framed
            .len()
            .checked_add(additional)
            .ok_or(Error::Oversized {
                limit: frame_limit(),
                actual: usize::MAX,
            })?;
        if actual > frame_limit() {
            return Err(Error::Oversized {
                limit: frame_limit(),
                actual,
            });
        }
        self.framed
            .try_reserve_exact(additional)
            .map_err(|_| Error::Allocation)
    }
}

/// Prove the framing. The IPC frame ceiling is the physical bound and refuses;
/// the path, item and byte targets are accounting comparisons recorded on
/// `account` while validation continues over the whole transport.
fn validate(framed: &[u8]) -> Result<(), Error> {
    if framed.len() > frame_limit() {
        return Err(Error::Oversized {
            limit: frame_limit(),
            actual: framed.len(),
        });
    }
    let Some(mut cursor) = framed.strip_prefix(ENTRY_DOMAIN) else {
        return Err(Error::Malformed);
    };
    let entry = take_string(&mut cursor)?;
    take_features(&mut cursor)?;
    let named = take_named(&mut cursor)?;
    let carried = take_carried(&mut cursor)?;
    let mut items = 1_usize;
    let mut retained = entry.len();
    let mut files = named
        .len()
        .checked_add(carried.len())
        .ok_or(Error::Malformed)?;
    let mut previous: Option<&str> = None;
    while !cursor.is_empty() {
        let path = take_string(&mut cursor)?;
        if previous.is_some_and(|prior| prior >= path) {
            return Err(Error::Order);
        }
        let contents = take_bytes(&mut cursor)?;
        items = items.checked_add(1).ok_or(Error::Malformed)?;
        retained = retained
            .checked_add(path.len())
            .and_then(|bytes| bytes.checked_add(contents.len()))
            .ok_or(Error::Malformed)?;
        previous = Some(path);
        files = files.checked_add(1).ok_or(Error::Malformed)?;
    }
    if files == 0 {
        return Err(Error::EmptySnapshot);
    }
    Ok(())
}

/// One file the snapshot names by its contents' digest.
struct NamedFile<'a> {
    path: &'a str,
    length: usize,
    digest: [u8; 32],
}

/// The files named by their contents' digest, framed after the features,
/// in canonical path order.
fn take_named<'a>(cursor: &mut &'a [u8]) -> Result<Vec<NamedFile<'a>>, Error> {
    let count = take_length(cursor)?;
    // Each takes at least its two lengths and its digest.
    if count > cursor.len() / 48 {
        return Err(Error::Malformed);
    }
    let mut files: Vec<NamedFile<'a>> = Vec::new();
    for _ in 0..count {
        let path = take_string(cursor)?;
        if files.last().is_some_and(|prior| prior.path >= path) {
            return Err(Error::Order);
        }
        let length = take_length(cursor)?;
        let (digest, remaining) = cursor.split_at_checked(32).ok_or(Error::Malformed)?;
        *cursor = remaining;
        files.push(NamedFile {
            path,
            length,
            digest: digest.try_into().map_err(|_| Error::Malformed)?,
        });
    }
    Ok(files)
}

/// The files carried as inputs no save changes, each by its path and
/// contents, framed after the named files, in canonical path order.
fn take_carried<'a>(cursor: &mut &'a [u8]) -> Result<Vec<(&'a str, &'a [u8])>, Error> {
    let count = take_length(cursor)?;
    // Each takes at least its two lengths.
    if count > cursor.len() / 16 {
        return Err(Error::Malformed);
    }
    let mut files: Vec<(&'a str, &'a [u8])> = Vec::new();
    for _ in 0..count {
        let path = take_string(cursor)?;
        if files.last().is_some_and(|(prior, _)| *prior >= path) {
            return Err(Error::Order);
        }
        files.push((path, take_bytes(cursor)?));
    }
    Ok(files)
}

/// The entry package's feature names, framed after the entry.
fn take_features<'a>(cursor: &mut &'a [u8]) -> Result<Vec<&'a str>, Error> {
    let count = take_length(cursor)?;
    // Each name takes at least its length's eight bytes.
    if count > cursor.len() / 8 {
        return Err(Error::Malformed);
    }
    (0..count).map(|_| take_string(cursor)).collect()
}

fn take_string<'a>(cursor: &mut &'a [u8]) -> Result<&'a str, Error> {
    let bytes = take_bytes(cursor)?;
    std::str::from_utf8(bytes).map_err(|_| Error::Malformed)
}

/// One exact framed string of an already-validated transport.
fn take_string_field<'a>(cursor: &mut &'a [u8]) -> Result<&'a str, Error> {
    std::str::from_utf8(take_bytes(cursor)?).map_err(|_| Error::Malformed)
}

/// A framed length beyond the buffer is malformed; the buffer itself is already
/// within the physical frame ceiling, so no further size bound applies here.
fn take_bytes<'a>(cursor: &mut &'a [u8]) -> Result<&'a [u8], Error> {
    let length = take_length(cursor)?;
    let (value, remaining) = cursor.split_at_checked(length).ok_or(Error::Malformed)?;
    *cursor = remaining;
    Ok(value)
}

fn take_length(cursor: &mut &[u8]) -> Result<usize, Error> {
    let (length, remaining) = cursor.split_at_checked(8).ok_or(Error::Malformed)?;
    *cursor = remaining;
    let length = u64::from_le_bytes(length.try_into().map_err(|_| Error::Malformed)?);
    usize::try_from(length).map_err(|_| Error::Malformed)
}

fn push_length(bytes: &mut Vec<u8>, length: usize) -> Result<(), Error> {
    let length = u64::try_from(length).map_err(|_| Error::Malformed)?;
    bytes.extend_from_slice(&length.to_le_bytes());
    Ok(())
}

const fn frame_limit() -> usize {
    crate::protocol::FRAME_BYTES - KEY_BYTES
}

/// Canonical snapshot framing, limit, or equality failure.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("snapshot transport exceeded limit {limit} with observed size {actual}")]
    Oversized { limit: usize, actual: usize },
    #[error("snapshot transport has no application entry")]
    MissingEntry,
    #[error("snapshot transport has no source files")]
    EmptySnapshot,
    #[error("snapshot transport paths are duplicated or not canonical")]
    Order,
    #[error("snapshot transport is malformed")]
    Malformed,
    #[error("snapshot transport does not match the sealed request")]
    Mismatch,
    #[error("{resource} exceeded limit {limit} with observed size {actual}")]
    Limit {
        resource: &'static str,
        limit: usize,
        actual: usize,
    },
    #[error("cannot allocate canonical snapshot transport")]
    Allocation,
}

#[cfg(test)]
mod tests {
    use super::Bytes;

    const PATH: &str = "/fixture/main.rs";
    const CONTENTS: &[u8] = b"fn main() {}\n";

    fn snapshot(limits: &rawr_import_vocabulary::limits::Limits) -> crate::surface::Snapshot {
        let mut digest = crate::surface::Snapshot::builder(limits);
        digest.entry(PATH).unwrap();
        digest.file(PATH, CONTENTS).unwrap();
        digest.seal().unwrap()
    }

    fn capture(limits: &rawr_import_vocabulary::limits::Limits) -> super::Capture {
        let mut capture = Bytes::capture(limits);
        capture.entry(PATH).unwrap();
        capture.file(PATH, CONTENTS).unwrap();
        capture
    }

    /// A captured snapshot binds and decodes whole; a digest mismatch refuses.
    #[test]
    fn snapshot_transport_binds_decodes_and_refuses_a_mismatch() {
        let standard = rawr_import_vocabulary::limits::Limits::standard();
        let expected = snapshot(&standard);
        let bound = capture(&standard)
            .bind(expected)
            .expect("the transport binds");
        let decoded =
            Bytes::decode(expected, bound.into_inner()).expect("already-framed bytes decode");
        assert!(decoded.matches(expected));

        // A digest mismatch refuses.
        let other = {
            let mut digest = crate::surface::Snapshot::builder(&standard);
            digest.entry(PATH).unwrap();
            digest.file(PATH, b"other").unwrap();
            digest.seal().unwrap()
        };
        assert!(matches!(
            capture(&standard).bind(other),
            Err(super::Error::Mismatch)
        ));
    }

    /// A named file is framed by its length and digest, not its text, and
    /// both sides bind it alike; another digest is another snapshot.
    #[test]
    fn a_named_file_frames_its_digest_not_its_text() {
        use sha2::Digest as _;
        let standard = rawr_import_vocabulary::limits::Limits::standard();
        let text = vec![b'x'; 4096];
        let digest: [u8; 32] = sha2::Sha256::digest(&text).into();
        let named = |digest| crate::surface::Named {
            path: "/crate/src/lib.rs",
            length: text.len(),
            digest,
        };
        let sealed = |digest| {
            let mut builder = crate::surface::Snapshot::builder(&standard);
            builder.entry(PATH).unwrap();
            builder.named([named(digest)]).unwrap();
            builder.file(PATH, CONTENTS).unwrap();
            builder.seal().unwrap()
        };
        let mut capture = Bytes::capture(&standard);
        capture.entry(PATH).unwrap();
        capture.named([named(&digest)]).unwrap();
        capture.file(PATH, CONTENTS).unwrap();
        let bound = capture.bind(sealed(&digest)).expect("the transport binds");
        assert!(bound.framed().len() < text.len());
        assert_ne!(sealed(&digest), sealed(&[0; 32]));
    }
}
