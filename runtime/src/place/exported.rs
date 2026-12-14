//! The statics rustc exported from the running floor (D1198): each one
//! the crate's one instance, which a body rawr runs from its crate's
//! source reads at its symbol, so compiled and interpreted code share it.
//! Nothing is generated into the crate: its compile exported the symbol
//! anyway, and the runner only looks it up.
//!
//! # The record file
//!
//! The floor's build writes [`STATICS_FILE`] beside the runner, as it
//! writes the floor's layouts there. It is text, one line to each record,
//! its columns split by tabs. The first line is `rawr.statics/v1` and the
//! digest of the floor whose build recorded it (D1149.3). Then come the
//! records rawr's driver wrote from the compile of the runner's root:
//!
//! ```text
//! static  <symbol>  <kind>  <mutable>  <freeze>  <deep>  <size>  <align>  <type>  <file>  <line>  <column>  <name>  <within>  <path>
//! function  <symbol>  <path>
//! ```
//!
//! `<within>` names the function whose body declares the static. A body
//! run from a piece is found by its file, that function, its name and its
//! column ([`Exports::within`]), as a piece's lines are not its file's.
//!
//! A file of another floor's build is refused whole.
//!
//! # Admission
//!
//! A runner admits the file beside its executable once, under the digest
//! beside it ([`Exports::running`]). Each static it can bind, a plain
//! `static` of data, is looked up then with `dlsym`. The runtime's own
//! [`ANCHOR`] is looked up too, and must be found at `&ANCHOR`: a floor
//! where it isn't binds nothing (D1198.4).

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::fmt;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::OnceLock;

use super::native::Exported;
use crate::host::runtime::Witness;
use crate::RawrResult;

/// The file beside the runner that holds the statics its floor exports.
pub const STATICS_FILE: &str = "rawr-floor.statics";

/// The first column of the file's header, with its format's version.
const HEADER: &str = "rawr.statics/v1";

/// A public static of the runtime's own, which the floor exports at a
/// symbol the record holds. Admission finds it there and checks the
/// address `dlsym` gives is the one this code reads (D1198.4).
pub static ANCHOR: u8 = 0;

/// How the path rustc prints for [`ANCHOR`] ends: a runner names the
/// runtime's crate under a name of its own.
const ANCHOR_PATH: &str = "rawr_runtime::place::exported::ANCHOR";

/// The statics of the running floor's build, admitted under its digest.
pub struct Exports {
    statics: Vec<Static>,
    /// Each static's index, by where its name is written.
    by_site: HashMap<Site, Vec<usize>>,
    /// The address of each static that binds, by its symbol.
    bound: HashMap<Box<str>, Exported>,
}

/// One exported static, as the record holds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Static {
    symbol: Box<str>,
    thread_local: bool,
    mutable: bool,
    deep: bool,
    size: usize,
    align: usize,
    type_name: Box<str>,
    name: Box<str>,
    /// The function whose body declares it, when one does.
    within: Option<Box<str>>,
    path: Box<str>,
}

/// Where a static's name is written: its file, its line from 1 and its
/// column in characters from 1.
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Site {
    file: PathBuf,
    line: usize,
    column: usize,
}

/// What the record holds at a site ([`Exports::at`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found<'e> {
    /// No exported static is written there.
    None,
    /// Exactly this one.
    One(&'e Static),
    /// More than one, which no site tells apart.
    Ambiguous,
}

/// Why a record file was refused.
#[derive(Debug)]
pub enum Refused {
    /// The file could not be read.
    Read {
        /// The file.
        path: PathBuf,
        /// Why it could not be read.
        source: std::io::Error,
    },
    /// The file was recorded for another floor's build (D1149.3).
    Digest {
        /// The digest the file names.
        recorded: Box<str>,
        /// The running floor's digest.
        floor: Box<str>,
    },
    /// A line is not as rawr's driver writes it, by its number from 1.
    Malformed(usize),
}

/// Why a static's site has no address to read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unbound {
    /// The process stands on no floor whose statics were recorded.
    NoFloor,
    /// The floor's records were refused, or the anchor's address was not
    /// `&ANCHOR` (D1198.4).
    RouteOff,
    /// The loader found no such symbol, or the static is no plain one.
    Symbol(Box<str>),
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, source } => write!(f, "reading {}: {source}", path.display()),
            Self::Digest { recorded, floor } => write!(
                f,
                "the statics were recorded for floor {recorded}, not the running floor {floor}"
            ),
            Self::Malformed(line) => write!(f, "line {line} of the statics record is malformed"),
        }
    }
}

impl std::error::Error for Refused {}

impl fmt::Display for Unbound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoFloor => f.write_str("the runner stands on no floor that records its statics"),
            Self::RouteOff => {
                f.write_str("the floor's statics can't be read where native code holds them")
            }
            Self::Symbol(symbol) => write!(f, "the floor holds no static at `{symbol}`"),
        }
    }
}

impl Static {
    /// The symbol rustc exported it at.
    #[must_use]
    pub fn symbol(&self) -> &str {
        &self.symbol
    }

    /// Its name.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Its path, as rustc prints it.
    #[must_use]
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Whether it binds: a plain `static` of data, neither `static mut`
    /// (D1142.5) nor a thread-local.
    #[must_use]
    pub fn binds(&self) -> bool {
        !self.mutable && !self.thread_local
    }

    /// Whether no `UnsafeCell` is reachable from its value, so a copy of
    /// it can't be told from it by what it holds (D1198.5).
    #[must_use]
    pub fn deeply_immutable(&self) -> bool {
        self.deep && !self.mutable
    }
}

impl Site {
    /// The site in `file` at `line` and `column`, from 1.
    #[must_use]
    pub fn new(file: &Path, line: usize, column: usize) -> Self {
        Self {
            file: std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf()),
            line,
            column,
        }
    }
}

impl Exports {
    /// The records `text` holds, when its digest is `floor`, with no
    /// address looked up.
    ///
    /// # Errors
    ///
    /// When the text names another floor's digest, or a line is not as
    /// rawr's driver writes it.
    pub fn parse(text: &str, floor: &str) -> Result<Self, Refused> {
        let mut lines = text.lines();
        let header = lines.next().unwrap_or_default();
        let recorded = header
            .strip_prefix(HEADER)
            .and_then(|rest| rest.strip_prefix('\t'))
            .ok_or(Refused::Malformed(1))?;
        if recorded != floor {
            return Err(Refused::Digest {
                recorded: recorded.into(),
                floor: floor.into(),
            });
        }
        let mut statics = Vec::new();
        let mut by_site = HashMap::<Site, Vec<usize>>::new();
        for (index, line) in lines.enumerate() {
            let malformed = || Refused::Malformed(index + 2);
            let columns: Vec<&str> = line.split('\t').collect();
            match columns.as_slice() {
                ["function", _, _] => {}
                ["static", symbol, kind, mutable, _freeze, deep, size, align, type_name, file, at_line, column, name, within, path] =>
                {
                    let flag = |text: &str| match text {
                        "0" => Ok(false),
                        "1" => Ok(true),
                        _ => Err(malformed()),
                    };
                    let number = |text: &str| text.parse::<usize>().map_err(|_| malformed());
                    let thread_local = match *kind {
                        "data" => false,
                        "tls" => true,
                        _ => return Err(malformed()),
                    };
                    let align = number(align)?;
                    if !align.is_power_of_two() {
                        return Err(malformed());
                    }
                    if *file != "-" {
                        let site = Site {
                            file: PathBuf::from(file),
                            line: number(at_line)?,
                            column: number(column)?,
                        };
                        by_site.entry(site).or_default().push(statics.len());
                    }
                    statics.push(Static {
                        symbol: (*symbol).into(),
                        thread_local,
                        mutable: flag(mutable)?,
                        deep: flag(deep)?,
                        size: number(size)?,
                        align,
                        type_name: (*type_name).into(),
                        name: (*name).into(),
                        within: (*within != "-").then(|| (*within).into()),
                        path: (*path).into(),
                    });
                }
                _ => return Err(malformed()),
            }
        }
        Ok(Self {
            statics,
            by_site,
            bound: HashMap::new(),
        })
    }

    /// The exported static whose name `name` is written at `site`.
    #[must_use]
    pub fn at(&self, site: &Site, name: &str) -> Found<'_> {
        let mut named = self
            .by_site
            .get(site)
            .into_iter()
            .flatten()
            .map(|&index| &self.statics[index])
            .filter(|found| &*found.name == name);
        match (named.next(), named.next()) {
            (None, _) => Found::None,
            (Some(found), None) => Found::One(found),
            (Some(_), Some(_)) => Found::Ambiguous,
        }
    }

    /// The exported static `name` declared by the body of the function
    /// `function` in `file`, its name at `column`, and on `line` when the
    /// body's lines are its file's. A body a piece holds is found without
    /// a line, as a piece's lines are not its file's.
    #[must_use]
    pub fn within(
        &self,
        file: &Path,
        function: &str,
        (line, column): (Option<usize>, usize),
        name: &str,
    ) -> Found<'_> {
        let canonical = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
        // A relative path is the file's from its package's directory, as
        // Cargo names a member's files.
        let written = |recorded: &Path| {
            recorded == canonical || (file.is_relative() && recorded.ends_with(file))
        };
        let mut named = self
            .by_site
            .iter()
            .filter(|(site, _)| {
                written(&site.file)
                    && site.column == column
                    && line.is_none_or(|line| site.line == line)
            })
            .flat_map(|(_, indices)| indices)
            .map(|&index| &self.statics[index])
            .filter(|found| &*found.name == name && found.within.as_deref() == Some(function));
        match (named.next(), named.next()) {
            (None, _) => Found::None,
            (Some(found), None) => Found::One(found),
            (Some(_), Some(_)) => Found::Ambiguous,
        }
    }

    /// The exported static `name` a module declares in `file`, outside any
    /// function's body, its name at `column`, and on `line` when the
    /// source's lines are its file's, as iced_widget's `combo_box` declares
    /// `VERSION` (D1198.3).
    #[must_use]
    pub fn module(
        &self,
        file: &Path,
        (line, column): (Option<usize>, usize),
        name: &str,
    ) -> Found<'_> {
        let canonical = std::fs::canonicalize(file).unwrap_or_else(|_| file.to_path_buf());
        let written = |recorded: &Path| {
            recorded == canonical || (file.is_relative() && recorded.ends_with(file))
        };
        let mut named = self
            .by_site
            .iter()
            .filter(|(site, _)| {
                written(&site.file)
                    && site.column == column
                    && line.is_none_or(|line| site.line == line)
            })
            .flat_map(|(_, indices)| indices)
            .map(|&index| &self.statics[index])
            .filter(|found| &*found.name == name && found.within.is_none());
        match (named.next(), named.next()) {
            (None, _) => Found::None,
            (Some(found), None) => Found::One(found),
            (Some(_), Some(_)) => Found::Ambiguous,
        }
    }

    /// Rawr's value of the static at `symbol`, whose type `witness`
    /// attests: a handle to it where Rawr holds its type as std's own, as
    /// an atomic's, and its native place otherwise.
    ///
    /// # Errors
    ///
    /// When no static at `symbol` was bound at admission.
    pub fn place(&self, symbol: &str, witness: &Witness) -> RawrResult {
        let exported = self
            .bound
            .get(symbol)
            .ok_or_else(|| super::failure(Unbound::Symbol(symbol.into()).to_string()))?;
        if let Some(value) = crate::std_facade::exported(exported) {
            return Ok(value);
        }
        super::native::exported(witness, exported.clone())
    }

    /// Look up each static that binds with `lookup`, keeping each address
    /// it finds, once the anchor's lookup gives `anchor`. A floor whose
    /// anchor is elsewhere, or missing, binds nothing (D1198.4).
    ///
    /// # Safety
    ///
    /// `lookup` gives, for a symbol, the address where the running process
    /// holds that symbol's static, or `None`; and the records are the
    /// running floor's, admitted under its digest.
    unsafe fn bind(
        &mut self,
        anchor: NonNull<u8>,
        lookup: impl Fn(&str) -> Option<NonNull<u8>>,
    ) -> Result<(), Unbound> {
        let anchored = self
            .statics
            .iter()
            .find(|found| found.path.ends_with(ANCHOR_PATH) && &*found.name == "ANCHOR")
            .and_then(|found| lookup(&found.symbol));
        if anchored != Some(anchor) {
            return Err(Unbound::RouteOff);
        }
        for found in self.statics.iter().filter(|found| found.binds()) {
            let Some(address) = lookup(&found.symbol) else {
                continue;
            };
            // SAFETY: the caller's: the address is where the process holds
            // the static the running floor's record describes, of its
            // recorded type, for the program's life.
            let exported =
                unsafe { Exported::new(address, found.size, found.align, &found.type_name) };
            self.bound.insert(found.symbol.clone(), exported);
        }
        Ok(())
    }

    /// The statics of the floor this process runs on, admitted once from
    /// the file its build wrote beside the executable, under the digest
    /// written beside it, each that binds looked up then.
    ///
    /// # Errors
    ///
    /// [`Unbound::NoFloor`] when the process stands on no floor whose
    /// build recorded statics, and [`Unbound::RouteOff`] when its records
    /// were refused or its anchor didn't check (D1198.4).
    pub fn running() -> Result<&'static Self, Unbound> {
        static RUNNING: OnceLock<Result<Exports, Unbound>> = OnceLock::new();
        RUNNING
            .get_or_init(|| {
                let floor = crate::piece::Digest::running().map_err(|_| Unbound::NoFloor)?;
                let directory = std::env::current_exe()
                    .ok()
                    .and_then(|executable| executable.parent().map(Path::to_path_buf))
                    .ok_or(Unbound::NoFloor)?;
                let path = directory.join(STATICS_FILE);
                let text = std::fs::read_to_string(&path).map_err(|_| Unbound::NoFloor)?;
                let mut exports =
                    Self::parse(&text, &floor.to_string()).map_err(|_| Unbound::RouteOff)?;
                // SAFETY: the floor's build wrote the file beside the
                // runner it built, under its digest, from rustc's own
                // record of the symbols each crate exports; `dlsym` gives
                // where the process holds each.
                unsafe { exports.bind(NonNull::from(&ANCHOR), loader::symbol) }?;
                Ok(exports)
            })
            .as_ref()
            .map_err(Clone::clone)
    }
}

/// The process's loader.
mod loader {
    use super::{c_char, c_void, CString, NonNull};

    /// Every image the process has loaded, the floor's among them.
    #[cfg(target_os = "macos")]
    const DEFAULT: *mut c_void = -2_isize as *mut c_void;
    #[cfg(not(target_os = "macos"))]
    const DEFAULT: *mut c_void = std::ptr::null_mut();

    #[cfg_attr(target_os = "linux", link(name = "dl"))]
    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    /// Where the process holds the symbol `name`, when it has one.
    pub(super) fn symbol(name: &str) -> Option<NonNull<u8>> {
        let name = CString::new(name).ok()?;
        // SAFETY: `RTLD_DEFAULT` searches every loaded image; `name` is
        // NUL-terminated and outlives the call.
        NonNull::new(unsafe { dlsym(DEFAULT, name.as_ptr()) }.cast())
    }
}

#[cfg(test)]
mod tests;
