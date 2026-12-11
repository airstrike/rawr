//! The native instances of marked generics (D866): what rawr's own
//! workspace wrapper records when it checks a generated app crate, beside
//! the unit's artifact, so a fresh unit keeps the record its last check
//! wrote. The driver writes it ([`Record::write`]); rawr reads it
//! ([`Record::read`]) to compile each marked generic native code calls at
//! the types it calls it with.
//!
//! The driver and the library both compile this file.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The record's layout. A record of another is read as none.
pub const SCHEMA: u32 = 1;

/// The environment variable that names, one per line, the manifest
/// directories of the generated crates the wrapper records. Its value is
/// part of each recorded unit's fingerprint.
pub const ROOTS: &str = "RAWR_IMPORT_RECORD";

/// The environment variable that names, one per line, the manifest
/// directory of each crate whose calls the wrapper records (D1131.1).
pub const CALLS: &str = "RAWR_IMPORT_CALLS";

/// The environment variable that names the manifest directory of a
/// runner's root crate and, after a tab, the file its compile writes
/// rustc's layout of each struct it binds a private field of to (D1197.3).
/// The driver is the runner build's workspace wrapper, and observes every
/// other unit without changing it: each runs rustc itself.
pub const LAYOUT: &str = "RAWR_IMPORT_LAYOUT";

/// What starts a row of a crate's cell of calls that records a touch of a
/// type's structure rather than a call (D1157.1), which no caller's path
/// starts with: `+`, the caller, the touch's kind, the type, its
/// arguments and the member, apart by tabs. The kind is `field` (a field
/// read, borrowed, lent or stored, by its name), `construct` (a struct
/// built by its fields), `variant` (an enum's variant built), `match` (a
/// pattern that tests or binds a variant) or `discriminant` (an enum cast
/// to its discriminant).
pub const TOUCH: &str = "+";

/// The variable a unit of the crate at `manifest` tracks in its env
/// dep-info when [`CALLS`] names it, which the caller sets to the
/// extraction protocol beside [`CALLS`]: the unit's own entry, so naming
/// another crate checks no other unit again (D1132.3), and a new protocol
/// checks it again.
#[must_use]
pub fn calls_entry(manifest: &Path) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(manifest.as_os_str().as_encoded_bytes());
    let mut entry = format!("{CALLS}_");
    for byte in &digest[..8] {
        entry.push_str(&format!("{byte:02x}"));
    }
    entry
}

/// The prefix of the variable that gives a unit of one package the
/// project build's output of the package's build script, as a [`Script`]
/// in JSON ([`script_entry`]). The wrapper compiles the unit with that
/// output in place of the nightly's own (D609.4).
pub const SCRIPT: &str = "RAWR_IMPORT_SCRIPT";

/// The variable [`SCRIPT`] names for the package `name` at `version` with
/// `features` enabled, as Cargo gives a unit `CARGO_PKG_NAME`,
/// `CARGO_PKG_VERSION` and a `--cfg feature=".."` for each: a build
/// script's outputs are a function of all three, so a unit built with other
/// features finds no entry and takes its own run. A unit tracks the
/// variable in its env dep-info, so another output compiles it again.
#[must_use]
pub fn script_entry<S: AsRef<str>>(name: &str, version: &str, features: &[S]) -> String {
    use sha2::Digest as _;
    let mut features = features.iter().map(AsRef::as_ref).collect::<Vec<_>>();
    features.sort_unstable();
    features.dedup();
    let digest = sha2::Sha256::digest(format!("{name}@{version}[{}]", features.join(",")));
    let mut entry = format!("{SCRIPT}_");
    for byte in &digest[..8] {
        entry.push_str(&format!("{byte:02x}"));
    }
    entry
}

/// One build script's `cfg`s and `rustc-env` values, as the project's
/// build gave them. In a [`script_entry`] a value under the script's
/// `OUT_DIR` starts with `$OUT_DIR`; in the note beside a run
/// ([`replayed_beside`]) each value is as the unit was given it.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Script {
    pub cfgs: Vec<String>,
    pub env: Vec<(String, String)>,
}

/// Where the wrapper notes the [`Script`] a unit given a [`script_entry`]
/// was compiled with, for the build-script run whose `OUT_DIR` is
/// `out_dir`: beside the run's own `output`, so Cargo's message of the run
/// can be read as the compile took it. Each compile of the unit replaces or
/// removes it, and a run with none was compiled before its entry was given.
#[must_use]
pub fn replayed_beside(out_dir: &Path) -> Option<PathBuf> {
    Some(out_dir.parent()?.join(REPLAYED))
}

/// The name of the note [`replayed_beside`] gives.
const REPLAYED: &str = "rawr-replayed.json";

/// Whether `key` is a variable rawr's wrapper tracks in a unit's env
/// dep-info: [`ROOTS`], a unit's own [`calls_entry`] or its
/// [`script_entry`]. Rawr sets them for its own checks; they decide which
/// record the wrapper writes and are in the unit's fingerprint, but no
/// compiled API reads them.
#[must_use]
pub fn is_tracked_by_wrapper(key: &str) -> bool {
    let entry = |prefix: &str| {
        key.strip_prefix(prefix)
            .and_then(|rest| rest.strip_prefix('_'))
            .is_some_and(|digest| {
                digest.len() == 16 && digest.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
    };
    key == ROOTS || entry(CALLS) || entry(SCRIPT)
}

/// The file the calls of the unit whose artifact is `artifact` go to,
/// beside it, so a replayed check keeps them (D1132.2).
#[must_use]
pub fn calls_beside(artifact: &Path) -> PathBuf {
    artifact.with_extension("rawr-calls")
}

/// Removes Cargo's fingerprint of the unit whose artifact is `artifact`,
/// `<profile>/deps/lib<name>-<hash>.rmeta`, so the next build checks it
/// again: a unit checked before its entry was tracked is kept fresh and
/// writes no calls (D1135.2). Says whether a fingerprint was removed.
///
/// # Errors
///
/// The fingerprint's directory can't be read or removed.
pub fn invalidate(artifact: &Path) -> io::Result<bool> {
    let Some(hash) = artifact
        .file_stem()
        .and_then(|stem| stem.to_str())
        .and_then(|stem| stem.rsplit_once('-'))
        .map(|(_, hash)| hash)
    else {
        return Ok(false);
    };
    let Some(profile) = artifact.parent().and_then(Path::parent) else {
        return Ok(false);
    };
    let suffix = format!("-{hash}");
    let mut removed = false;
    let entries = match fs::read_dir(profile.join(".fingerprint")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error),
    };
    for entry in entries {
        let entry = entry?;
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.ends_with(&suffix))
        {
            fs::remove_dir_all(entry.path())?;
            removed = true;
        }
    }
    Ok(removed)
}

/// The directory of a path package by its Cargo package id,
/// `path+file:///dir#name@version`, as the file system names it.
#[must_use]
pub fn package_directory(package: &str) -> Option<PathBuf> {
    let url = package.strip_prefix("path+file://")?;
    let path = url.split('#').next()?;
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        if byte == b'%'
            && let Some(hex) = tail.get(..2)
            && let Ok(decoded) = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16)
        {
            bytes.push(decoded);
            rest = &tail[2..];
            continue;
        }
        bytes.push(byte);
        rest = tail;
    }
    let path = PathBuf::from(String::from_utf8(bytes).ok()?);
    Some(fs::canonicalize(&path).unwrap_or(path))
}

/// The extension of a record beside its unit's `.rmeta`.
const EXTENSION: &str = "rawr-instances";

/// One check's instances, in the order the driver found them.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    schema: u32,
    instances: Vec<Instance>,
}

/// One instance of a generic trampoline: the path its `Call` names, from
/// the crate root, as `widget::list::row_group`; the `type_name` of the
/// tuple of its type arguments, which the trampoline sends, as
/// `(islands_theme::Message,)`; and each argument as a Rust path from the
/// crate root, as `crate::Message`.
#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Instance {
    pub path: String,
    pub name: String,
    pub types: Vec<String>,
}

impl Record {
    /// A record of `instances`, each once, in a stable order.
    #[must_use]
    pub fn new(mut instances: Vec<Instance>) -> Self {
        instances.sort();
        instances.dedup();
        Self {
            schema: SCHEMA,
            instances,
        }
    }

    /// The instances native code calls.
    #[must_use]
    pub fn instances(&self) -> &[Instance] {
        &self.instances
    }

    /// Where the record of the unit whose artifact is `artifact` is.
    #[must_use]
    pub fn beside(artifact: &Path) -> PathBuf {
        artifact.with_extension(EXTENSION)
    }

    /// The record beside `artifact`: `None` when there is none, or it is
    /// of another layout.
    ///
    /// # Errors
    ///
    /// The record can't be read, or isn't a record.
    pub fn read(artifact: &Path) -> io::Result<Option<Self>> {
        let bytes = match fs::read(Self::beside(artifact)) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let record: Self = serde_json::from_slice(&bytes)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        Ok((record.schema == SCHEMA).then_some(record))
    }

    /// Write the record beside `artifact`, replacing the one there.
    ///
    /// # Errors
    ///
    /// The record can't be written.
    pub fn write(&self, artifact: &Path) -> io::Result<()> {
        let bytes = serde_json::to_vec(self).map_err(io::Error::other)?;
        fs::write(Self::beside(artifact), bytes)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    #[test]
    fn each_crate_has_its_own_calls_entry() {
        let iced = super::calls_entry(Path::new("/w/iced/core"));
        assert_eq!(iced, super::calls_entry(Path::new("/w/iced/core")));
        assert_ne!(iced, super::calls_entry(Path::new("/w/iced/widget")));
        assert!(iced.starts_with("RAWR_IMPORT_CALLS_"), "{iced}");
        assert_eq!(iced.len(), "RAWR_IMPORT_CALLS_".len() + 16);
        assert!(super::is_tracked_by_wrapper(&iced));
    }

    #[test]
    fn a_unit_without_calls_loses_only_its_own_fingerprint() {
        let profile = std::env::temp_dir().join(format!("rawr-invalidate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile);
        let core = profile.join(".fingerprint/iced_core-0a1b");
        let widget = profile.join(".fingerprint/iced_widget-2c3d");
        for directory in [&core, &widget, &profile.join("deps")] {
            std::fs::create_dir_all(directory).unwrap();
        }
        let artifact = profile.join("deps/libiced_core-0a1b.rmeta");
        assert!(super::invalidate(&artifact).unwrap());
        assert!(!core.exists());
        assert!(widget.exists());
        assert!(!super::invalidate(&artifact).unwrap());
        std::fs::remove_dir_all(&profile).unwrap();
    }
}
