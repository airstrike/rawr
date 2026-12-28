//! The sidecar document shared bindings give, written to its file one
//! crate's fragment at a time, so it never lies whole in memory beside the
//! bodies it is made of (#2904). Its handshakes are written beside it, each
//! fragment's alone, so a stored API's replay, which reads nothing else,
//! reads a few megabytes, not the whole document.

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::extract::protocol;

/// Where a document and its handshakes are written.
pub(crate) struct Staged {
    pub(crate) document: PathBuf,
    pub(crate) handshakes: PathBuf,
}

/// A document being written: `{"schema":N,"fragments":[` then each
/// fragment, `{"handshake":<handshake>,<rest of the body>`, then `]}`;
/// and its handshakes, the same with each fragment's payload empty. Each
/// is digested as it is written.
pub(crate) struct Writer {
    document: Sink,
    handshakes: Sink,
    fragments: usize,
}

/// A document and its handshakes, written whole.
#[derive(Debug)]
pub(crate) struct Written {
    document: Part,
    handshakes: Part,
}

/// One file written whole: its path, its length and its digest.
#[derive(Debug)]
pub(crate) struct Part {
    path: PathBuf,
    length: u64,
    digest: [u8; 32],
}

/// A file being written and digested.
struct Sink {
    file: io::BufWriter<fs::File>,
    path: PathBuf,
    digest: Sha256,
    length: u64,
}

/// What follows a handshake in a fragment of the handshakes: each payload
/// a handshakes decode requires, empty.
const EMPTY_PAYLOAD: &[u8] = br#","bindings":[],"roots":[],"definitions":[],"implementations":[],"scalar_predicate_proofs":[]}"#;

impl Writer {
    /// A document and its handshakes begun where `staged` says, in place
    /// of any file there.
    pub(crate) fn create(staged: &Staged) -> io::Result<Self> {
        let mut writer = Self {
            document: Sink::create(&staged.document)?,
            handshakes: Sink::create(&staged.handshakes)?,
            fragments: 0,
        };
        let head = format!("{{\"schema\":{},\"fragments\":[", protocol::SCHEMA);
        writer.document.put(head.as_bytes())?;
        writer.handshakes.put(head.as_bytes())?;
        Ok(writer)
    }

    /// Write one crate's fragment: its `handshake` around `body`, the
    /// object its table's replay gave, whose opening brace the handshake's
    /// key takes the place of. A body that isn't an object is refused.
    pub(crate) fn fragment(&mut self, handshake: &[u8], body: &[u8]) -> io::Result<()> {
        let Some(rest) = body.strip_prefix(b"{") else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a replayed body is not an object",
            ));
        };
        for sink in [&mut self.document, &mut self.handshakes] {
            if self.fragments != 0 {
                sink.put(b",")?;
            }
            sink.put(b"{\"handshake\":")?;
            sink.put(handshake)?;
        }
        self.document.put(b",")?;
        self.document.put(rest)?;
        self.handshakes.put(EMPTY_PAYLOAD)?;
        self.fragments += 1;
        Ok(())
    }

    /// Close the document and its handshakes and flush them to their
    /// files.
    pub(crate) fn finish(self) -> io::Result<Written> {
        Ok(Written {
            document: self.document.finish()?,
            handshakes: self.handshakes.finish()?,
        })
    }
}

impl Sink {
    fn create(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        Ok(Self {
            file: io::BufWriter::new(fs::File::create(path)?),
            path: path.to_path_buf(),
            digest: Sha256::new(),
            length: 0,
        })
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)?;
        self.digest.update(bytes);
        self.length += bytes.len() as u64;
        Ok(())
    }

    fn finish(mut self) -> io::Result<Part> {
        self.put(b"]}")?;
        self.file.flush()?;
        Ok(Part {
            path: self.path,
            length: self.length,
            digest: self.digest.finalize().into(),
        })
    }
}

impl Written {
    /// The document.
    pub(crate) const fn document(&self) -> &Part {
        &self.document
    }

    /// Its handshakes.
    pub(crate) const fn handshakes(&self) -> &Part {
        &self.handshakes
    }

    /// `document` and `handshakes` written where `staged` says, as a
    /// test's.
    #[cfg(test)]
    pub(crate) fn fixture(staged: &Staged, document: &[u8], handshakes: &[u8]) -> Self {
        Self {
            document: Part::fixture(&staged.document, document),
            handshakes: Part::fixture(&staged.handshakes, handshakes),
        }
    }
}

impl Part {
    /// The file it was written to.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Its length in bytes.
    pub(crate) const fn length(&self) -> u64 {
        self.length
    }

    /// The SHA-256 digest of its bytes.
    pub(crate) const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }

    /// The file opened for reading from its start.
    pub(crate) fn open(&self) -> io::Result<fs::File> {
        fs::File::open(&self.path)
    }

    #[cfg(test)]
    fn fixture(path: &Path, bytes: &[u8]) -> Self {
        fs::create_dir_all(path.parent().expect("a document has a directory"))
            .expect("the document's directory is made");
        fs::write(path, bytes).expect("the document is written");
        Self {
            path: path.to_path_buf(),
            length: bytes.len() as u64,
            digest: Sha256::digest(bytes).into(),
        }
    }
}
