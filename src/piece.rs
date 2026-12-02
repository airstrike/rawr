//! Grown pieces (D1149): native code built after the runner started, loaded
//! into its process with `dlopen` and never unloaded.
//!
//! A runner on a floor links its resident crates from one Rust dylib, the
//! floor, and std from std's own dylib. A piece is a Rust dylib built later
//! against that same floor. It exports one symbol, which the floor's
//! `register_piece!` macro emits, so a piece whose crates forbid unsafe code
//! still has it. The symbol returns a [`Registration`]: the digest of the
//! floor the piece was built against and the piece's adapters.
//!
//! A piece loads only when its digest equals the running floor's. A change
//! of a resident type's layout keeps every symbol, so a piece built against
//! another floor would load and then crash. The digest is what refuses it.
//!
//! Loading may happen on any thread. The adapters reach the program's calls
//! only at admission, on the thread that owns the program (D553): [`offer`]
//! queues a loaded piece, and [`admit`] moves every queued one into
//! [`admitted`].

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// The symbol every piece exports.
pub const SYMBOL: &str = "rawr_piece_register";

/// The file beside the runner's executable that holds its floor's digest.
pub const DIGEST_FILE: &str = "rawr-floor.digest";

/// What a piece's symbol returns: the digest of the floor it was built
/// against and its adapters, each of the floor's adapter type `T`. Its
/// layout is C's, so it reads the same in the runner and in any piece.
#[repr(C)]
pub struct Registration<T: 'static> {
    digest: &'static str,
    adapters: &'static [T],
}

impl<T: 'static> Registration<T> {
    /// A piece's registration, as the floor's macro writes it.
    #[must_use]
    pub const fn new(digest: &'static str, adapters: &'static [T]) -> Self {
        Self { digest, adapters }
    }
}

/// The digest of a floor: of the compiler, each resident crate's metadata,
/// the resident build itself and the settings that change code (D1149.3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Digest(Box<str>);

impl Digest {
    /// The digest of the floor this process runs on, from the file the
    /// build sealed beside its executable.
    pub fn running() -> Result<Self, Error> {
        let executable = std::env::current_exe().map_err(|source| Error::Floor {
            path: PathBuf::from("<current executable>"),
            source,
        })?;
        let path = executable.parent().map_or_else(
            || PathBuf::from(DIGEST_FILE),
            |parent| parent.join(DIGEST_FILE),
        );
        Self::read(&path)
    }

    /// The digest the file at `path` holds.
    pub fn read(path: &Path) -> Result<Self, Error> {
        std::fs::read_to_string(path)
            .map(|text| Self(text.trim().into()))
            .map_err(|source| Error::Floor {
                path: path.to_path_buf(),
                source,
            })
    }

    /// The digest `text` names, as a floor's build wrote it.
    #[must_use]
    pub fn new(text: &str) -> Self {
        Self(text.trim().into())
    }
}

impl std::fmt::Display for Digest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// A piece loaded into this process, whose digest matched the floor's.
pub struct Piece<T: 'static> {
    path: PathBuf,
    adapters: &'static [T],
}

impl<T: 'static> Piece<T> {
    /// The file it was loaded from.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Its adapters.
    #[must_use]
    pub const fn adapters(&self) -> &'static [T] {
        self.adapters
    }
}

/// Why a piece didn't load.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The floor's digest could not be read.
    #[error("rawr: the floor's digest at {path} could not be read: {source}")]
    Floor {
        /// The digest's file.
        path: PathBuf,
        /// Why it could not be read.
        #[source]
        source: std::io::Error,
    },
    /// The dynamic loader refused the file.
    #[error("rawr: the piece at {path} did not load: {reason}")]
    Open {
        /// The piece's file.
        path: PathBuf,
        /// The loader's own reason.
        reason: Box<str>,
    },
    /// The file loaded but exports no registration.
    #[error("rawr: the piece at {path} exports no `{SYMBOL}`")]
    Symbol {
        /// The piece's file.
        path: PathBuf,
    },
    /// The piece was built against another floor.
    #[error(
        "rawr: the piece at {path} was built against floor {piece}, and this runner's floor is \
         {floor}, so it is refused"
    )]
    Digest {
        /// The piece's file.
        path: PathBuf,
        /// The digest the piece was built against.
        piece: Box<str>,
        /// The running floor's digest.
        floor: Digest,
    },
}

/// Load the piece at `path`, built against the floor whose digest is
/// `floor`, with adapters of the floor's type `T`. The piece stays loaded
/// for the life of the process, whether or not it is refused.
pub fn load<T: 'static>(path: &Path, floor: &Digest) -> Result<Piece<T>, Error> {
    let handle = loader::open(path)?;
    let symbol = loader::symbol(handle, path)?;
    // SAFETY: the symbol is the function the floor's `register_piece!`
    // emits, `extern "Rust" fn() -> &'static Registration<Adapter>`. The
    // registration's layout is C's, so both sides read it alike. Its
    // adapters' type is checked by the digest before any is read: a piece
    // built against another floor is refused here.
    let register = unsafe {
        std::mem::transmute::<*mut c_void, extern "Rust" fn() -> &'static Registration<T>>(symbol)
    };
    let registration = register();
    if registration.digest != &*floor.0 {
        return Err(Error::Digest {
            path: path.to_path_buf(),
            piece: registration.digest.into(),
            floor: floor.clone(),
        });
    }
    Ok(Piece {
        path: path.to_path_buf(),
        adapters: registration.adapters,
    })
}

/// A loaded piece's adapters, as the queue and the owner's list hold them.
type Table = (TypeId, &'static (dyn Any + Send + Sync));

/// The pieces loaded since the last admission.
static OFFERED: Mutex<Vec<Table>> = Mutex::new(Vec::new());

thread_local! {
    /// The pieces admitted on the thread that owns the program.
    static ADMITTED: RefCell<Vec<Table>> = const { RefCell::new(Vec::new()) };
}

/// Queue `piece` for the next admission. Any thread may call this.
pub fn offer<T: Sync + 'static>(piece: Piece<T>) {
    let adapters: &'static [T] = piece.adapters;
    let table: &'static (dyn Any + Send + Sync) = Box::leak(Box::new(adapters));
    OFFERED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push((TypeId::of::<&'static [T]>(), table));
}

/// Admit every queued piece on this thread, the one that owns the program,
/// at a generation's admission (D553.3).
pub fn admit() {
    let offered = std::mem::take(
        &mut *OFFERED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    if offered.is_empty() {
        return;
    }
    ADMITTED.with(|admitted| admitted.borrow_mut().extend(offered));
}

/// The adapter tables of `T` this thread admitted, oldest first.
#[must_use]
pub fn admitted<T: 'static>() -> Vec<&'static [T]> {
    ADMITTED.with(|admitted| {
        admitted
            .borrow()
            .iter()
            .filter(|(id, _)| *id == TypeId::of::<&'static [T]>())
            .filter_map(|(_, table)| table.downcast_ref::<&'static [T]>().copied())
            .collect()
    })
}

/// The platform's dynamic loader.
mod loader {
    use super::{c_char, c_int, c_void, CStr, CString, Error, Path, SYMBOL};

    /// Resolve every symbol now, and keep the piece's own out of the
    /// process's global namespace.
    #[cfg(target_os = "macos")]
    const MODE: c_int = 0x2 | 0x4;
    #[cfg(not(target_os = "macos"))]
    const MODE: c_int = 0x2;

    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    unsafe extern "C" {
        fn dlopen(path: *const c_char, mode: c_int) -> *mut c_void;
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
        fn dlerror() -> *const c_char;
    }

    /// The loader's handle on the file at `path`.
    pub(super) fn open(path: &Path) -> Result<*mut c_void, Error> {
        let refused = |reason: &str| Error::Open {
            path: path.to_path_buf(),
            reason: reason.into(),
        };
        let text = CString::new(path.as_os_str().as_encoded_bytes())
            .map_err(|_| refused("its path holds a NUL byte"))?;
        // SAFETY: `text` is a NUL-terminated path that outlives the call.
        let handle = unsafe { dlopen(text.as_ptr(), MODE) };
        if handle.is_null() {
            return Err(refused(&last_error()));
        }
        Ok(handle)
    }

    /// The address of the registration symbol in `handle`.
    pub(super) fn symbol(handle: *mut c_void, path: &Path) -> Result<*mut c_void, Error> {
        let name = CString::new(SYMBOL).map_err(|_| Error::Symbol {
            path: path.to_path_buf(),
        })?;
        // SAFETY: `handle` came from `dlopen` and is never closed; `name` is
        // NUL-terminated and outlives the call.
        let symbol = unsafe { dlsym(handle, name.as_ptr()) };
        if symbol.is_null() {
            return Err(Error::Symbol {
                path: path.to_path_buf(),
            });
        }
        Ok(symbol)
    }

    /// The loader's last error, as it words it.
    fn last_error() -> String {
        // SAFETY: `dlerror` returns null or a NUL-terminated string the
        // loader owns until its next call on this thread.
        let error = unsafe { dlerror() };
        if error.is_null() {
            return "the loader gave no reason".to_owned();
        }
        // SAFETY: non-null, as checked, and NUL-terminated.
        unsafe { CStr::from_ptr(error) }
            .to_string_lossy()
            .into_owned()
    }
}

#[cfg(test)]
mod tests;
