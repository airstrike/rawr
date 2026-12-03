use std::fs;
use std::io;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use super::{Env, Error, RustVersion};

/// How a project's lock was brought up to date with its manifest.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Settled {
    /// The project had no lock, and Cargo resolved it from the installed
    /// set.
    Seeded,
    /// The project's lock was older than its manifest, and Cargo resolved
    /// what the manifest added from the installed set.
    Merged,
    /// Cargo resolved it with no help from the set: Cargo's settings
    /// place the env, its set is empty or a seeded update failed.
    Plain,
}

impl Env {
    /// Bring the lock of the package whose manifest is `manifest` up to date
    /// with `cargo update --workspace`, the command `cargo` makes with the
    /// arguments it adds. A missing lock starts from the installed set's
    /// [`seed`](super::Installed::seed). An older one keeps its bytes and
    /// gains the set's packages for the names and ranges it lacks
    /// ([`merged`](super::Installed::merged)), and Cargo keeps every
    /// version it locks. When that update fails, the lock goes back to what
    /// it was, byte for byte, and Cargo updates it plainly. A `.renv` seeds
    /// from its own set, and a local env that Cargo's settings place is
    /// never seeded (D1153.4).
    pub fn update(&self, manifest: &Path, cargo: impl Fn() -> Command) -> Result<Settled, Error> {
        let directory = manifest.parent().unwrap_or(Path::new("."));
        let lock = crate::workspace_root(directory).join("Cargo.lock");
        let original = match fs::read(&lock) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == io::ErrorKind::NotFound => None,
            Err(error) => return Err(Error::io("read", &lock, error)),
        };
        let installed = self.installed()?;
        if !installed.is_empty() {
            let toolchain = RustVersion::of(directory);
            match &original {
                None => {
                    let seed = installed.seed(toolchain);
                    fs::write(&lock, &seed).map_err(|error| Error::io("write", &lock, error))?;
                    if run(&cargo, manifest)?.status.success() {
                        let text = fs::read_to_string(&lock)
                            .map_err(|error| Error::io("read", &lock, error))?;
                        self.mark_seeded(&lock, &text)?;
                        return Ok(Settled::Seeded);
                    }
                    fs::remove_file(&lock).map_err(|error| Error::io("remove", &lock, error))?;
                }
                Some(bytes) => {
                    let merged = std::str::from_utf8(bytes)
                        .ok()
                        .and_then(|text| installed.merged(text, toolchain));
                    if let Some(merged) = merged {
                        fs::write(&lock, merged)
                            .map_err(|error| Error::io("write", &lock, error))?;
                        if run(&cargo, manifest)?.status.success() {
                            return Ok(Settled::Merged);
                        }
                        fs::write(&lock, bytes)
                            .map_err(|error| Error::io("restore", &lock, error))?;
                    }
                }
            }
        }
        let output = run(&cargo, manifest)?;
        if output.status.success() {
            return Ok(Settled::Plain);
        }
        Err(Error::Update(
            String::from_utf8_lossy(&output.stderr).trim_end().into(),
        ))
    }
}

fn run(cargo: &impl Fn() -> Command, manifest: &Path) -> Result<Output, Error> {
    cargo()
        .args(["update", "--workspace", "--quiet", "--manifest-path"])
        .arg(manifest)
        .stdin(Stdio::null())
        .output()
        .map_err(Error::Spawn)
}
