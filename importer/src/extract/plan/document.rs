//! The sidecar document shared bindings give, written to its file one
//! crate's fragment at a time, so it never lies whole in memory beside the
//! bodies it is made of (#2904).

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use sha2::{Digest as _, Sha256};

use crate::extract::protocol;

/// A document being written: `{"schema":N,"fragments":[` then each
/// fragment, `{"handshake":<handshake>,<rest of the body>`, then `]}`. Its
/// bytes are digested as they are written.
pub(crate) struct Writer {
    file: io::BufWriter<fs::File>,
    path: PathBuf,
    digest: Sha256,
    length: u64,
    fragments: usize,
}

/// A document written whole: its file, its length and its digest.
#[derive(Debug)]
pub(crate) struct Written {
    path: PathBuf,
    length: u64,
    digest: [u8; 32],
}

impl Writer {
    /// A document begun at `path`, in place of any file there.
    pub(crate) fn create(path: &Path) -> io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut writer = Self {
            file: io::BufWriter::new(fs::File::create(path)?),
            path: path.to_path_buf(),
            digest: Sha256::new(),
            length: 0,
            fragments: 0,
        };
        writer.put(format!("{{\"schema\":{},\"fragments\":[", protocol::SCHEMA).as_bytes())?;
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
        if self.fragments != 0 {
            self.put(b",")?;
        }
        self.put(b"{\"handshake\":")?;
        self.put(handshake)?;
        self.put(b",")?;
        self.put(rest)?;
        self.fragments += 1;
        Ok(())
    }

    /// Close the document and flush it to its file.
    pub(crate) fn finish(mut self) -> io::Result<Written> {
        self.put(b"]}")?;
        self.file.flush()?;
        Ok(Written {
            path: self.path,
            length: self.length,
            digest: self.digest.finalize().into(),
        })
    }

    fn put(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.write_all(bytes)?;
        self.digest.update(bytes);
        self.length += bytes.len() as u64;
        Ok(())
    }
}

impl Written {
    /// The file the document was written to.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The document's length in bytes.
    pub(crate) const fn length(&self) -> u64 {
        self.length
    }

    /// The SHA-256 digest of the document's bytes.
    pub(crate) const fn digest(&self) -> &[u8; 32] {
        &self.digest
    }

    /// `bytes` written to `path` whole, as a test's document.
    #[cfg(test)]
    pub(crate) fn fixture(path: &Path, bytes: &[u8]) -> Self {
        fs::create_dir_all(path.parent().expect("a document has a directory"))
            .expect("the document's directory is made");
        fs::write(path, bytes).expect("the document is written");
        Self {
            path: path.to_path_buf(),
            length: bytes.len() as u64,
            digest: Sha256::digest(bytes).into(),
        }
    }

    /// The document opened for reading from its start.
    pub(crate) fn open(&self) -> io::Result<fs::File> {
        fs::File::open(&self.path)
    }
}
