//! The runner's floor (D1149): its resident crates linked once into one
//! Rust dylib, which the runner's binary links, and which a piece built
//! later links against.
//!
//! Every image of the build takes `-C prefer-dynamic`, so std is one dylib
//! the floor, the runner and each piece share. The runner finds std's dylib
//! through an rpath to the toolchain's, and the floor through an rpath to
//! its own directory: the bundle holds a copy of the floor beside the copy
//! of the runner. A bundle is written once at a new path and frozen, so a
//! mapped floor is never overwritten.
//!
//! The floor's digest is sealed beside it. A piece is built naming it, and
//! loads only into a runner whose floor has it (`rawr::piece`).
//!
//! The floor's units stay where Cargo built them, in the env's build
//! directory, which every project in the env shares (D1153.3), and rawr
//! never copies them (D1153.1). A later build there may rewrite one, so
//! the unit list records each one's digest, and a piece whose units
//! changed since the floor was built is refused ([`changed_unit`]); a new
//! runner builds instead.

use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Command;

use sha2::{Digest as _, Sha256};

use crate::node;

/// The floor's package.
const PACKAGE: &str = "rawr-generated-runner-floor";
/// The runner's own package, whose binary changes with every build and is
/// not resident.
const RUNNER: &str = "rawr-generated-runner";
/// What the digest covers.
const DOMAIN: &[u8] = b"rawr.floor/v1";
/// The file beside the runner that holds its floor's digest, which
/// `rawr::piece::DIGEST_FILE` reads.
pub(crate) const DIGEST_FILE: &str = "rawr-floor.digest";
/// The file beside the runner that holds what a piece builds against
/// (`crate::runner::piece`): the compiler, the floor's flags, each unit
/// the floor linked with its seal, and the link search its build scripts
/// added.
pub(crate) const UNITS_FILE: &str = "rawr-floor.units";
/// The file beside the runner that holds its floor's layout records,
/// which `rawr::scope::layout::LAYOUT_FILE` reads (D1197.3).
pub(crate) const LAYOUT_FILE: &str = "rawr-floor.layout";
/// The first column of [`LAYOUT_FILE`]'s header, with its format's version.
const LAYOUT_HEADER: &str = "rawr.layout/v1";
/// The file beside the runner that holds the statics its floor exports,
/// which `rawr::place::exported::STATICS_FILE` reads (D1198.2).
pub(crate) const STATICS_FILE: &str = "rawr-floor.statics";
/// The first column of [`STATICS_FILE`]'s header, with its format's
/// version.
const STATICS_HEADER: &str = "rawr.statics/v1";
/// The file in the runner's target directory the compile of its root
/// writes its layout records to; its static records go beside it
/// (`static_records`).
const RECORDS: &str = "rawr-runner.layout";
/// The variable that names the wrapper Cargo runs the workspace's own
/// units through.
const WORKSPACE_WRAPPER: &str = "RUSTC_WORKSPACE_WRAPPER";
/// The environment variables that give Cargo its flags before any config.
const RUSTFLAGS: &str = "RUSTFLAGS";
const ENCODED_RUSTFLAGS: &str = "CARGO_ENCODED_RUSTFLAGS";

/// How a runner on a floor builds: the flags every image takes, and the
/// compiler they are for.
pub(super) struct Floor {
    flags: Vec<String>,
    /// `rustc -vV`.
    version: String,
    rustc: std::path::PathBuf,
    /// How rawr's driver observes the build, when it does.
    observed: Option<Observed>,
}

/// rawr's driver as the runner build's workspace wrapper, which records
/// rustc's layout of each struct the runner's root binds a private field
/// of while it compiles the root (D1197.3). Every other unit runs rustc
/// itself, so each compiles as rustc makes it of its unchanged source.
struct Observed {
    driver: std::path::PathBuf,
    /// The manifest directory of the runner's root.
    root: std::path::PathBuf,
    /// The file the root's compile writes its records to.
    records: std::path::PathBuf,
}

/// Whether a runner built for `target` stands on a floor. One built for
/// another target than the host's, as a browser's, one built on a platform
/// without rpaths, and one delivered out of its bundle, as `?play`'s image
/// and `run --web` take theirs (`universe::delivery::deliver`), link their crates
/// statically, as the floor is an rlib too.
pub(crate) fn applies(target: &str) -> bool {
    cfg!(unix) && target == crate::cargo::toolchain::HOST && !crate::universe::delivery::delivers()
}

impl Floor {
    /// The floor of a runner `toolchain` builds for `target`, when it
    /// [`applies`].
    pub(super) fn new(toolchain: &crate::runner::runtime::Toolchain, target: &str) -> Option<Self> {
        if !applies(target) {
            return None;
        }
        let origin = if cfg!(target_os = "macos") {
            "@executable_path"
        } else {
            "$ORIGIN"
        };
        let std = toolchain.std_libraries(target);
        let flags = [
            "-C".to_owned(),
            "prefer-dynamic".to_owned(),
            // A Rust dylib is named by `@rpath` only with this.
            "-C".to_owned(),
            "rpath".to_owned(),
            "-C".to_owned(),
            format!("link-arg=-Wl,-rpath,{}", std.display()),
            "-C".to_owned(),
            format!("link-arg=-Wl,-rpath,{origin}"),
        ];
        Some(Self {
            flags: flags.into(),
            version: toolchain.version().to_owned(),
            rustc: toolchain.rustc().to_path_buf(),
            observed: None,
        })
    }

    /// Have `driver`, rawr's driver for the floor's compiler, observe the
    /// build of the runner whose root is the package at `root`, and record
    /// the layouts its root binds (`Observed`).
    #[cfg_attr(
        not(feature = "rustc-driver"),
        allow(
            dead_code,
            reason = "only a build with rawr's driver observes the runner's"
        )
    )]
    pub(super) fn observe(&mut self, driver: std::path::PathBuf, root: &Path) {
        let root = fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
        let records = root.join("target").join(RECORDS);
        self.observed = Some(Observed {
            driver,
            root,
            records,
        });
    }

    /// Write [`LAYOUT_FILE`] and [`STATICS_FILE`] into `destination`
    /// beside the floor whose digest is `digest`: each the header that
    /// names the digest, then the records the runner's root's compile
    /// wrote, when the driver observed it and it recorded any. A root fresh
    /// from an earlier build keeps the records its compile wrote then, of
    /// the same crates on the same compiler.
    fn join_records(&self, destination: &Path, digest: &str) -> Result<(), node::Error> {
        let Some(observed) = &self.observed else {
            return Ok(());
        };
        let statics = static_records(&observed.records);
        join(
            &observed.records,
            &destination.join(LAYOUT_FILE),
            LAYOUT_HEADER,
            digest,
        )?;
        join(
            &statics,
            &destination.join(STATICS_FILE),
            STATICS_HEADER,
            digest,
        )
    }

    /// Give the runner's Cargo build the floor's flags after the ones
    /// Cargo would pass `project`'s units for `target` anyway (D1155.1):
    /// its environment's own, else its config's `target.<triple>`, else
    /// its `build.rustflags`, which a `target` table overrides. They go in
    /// `CARGO_ENCODED_RUSTFLAGS`, which Cargo reads before any config. The
    /// build runs the floor's compiler, rawr's nightly.
    pub(super) fn configure(
        &self,
        project: &Path,
        cargo_home: &Path,
        target: &str,
        environment: &mut Vec<(OsString, OsString)>,
    ) {
        let cfgs = self.cfgs_without_flags();
        let cfgs = cfgs.lines().collect::<Vec<_>>();
        let mut flags = {
            let value = |name: &str| {
                environment
                    .iter()
                    .find(|(key, _)| key.to_str() == Some(name))
                    .and_then(|(_, value)| value.to_str())
            };
            rawr_location::env::rustflags(project, value, Some(cargo_home), target, &cfgs)
        };
        flags.extend(self.flags.iter().cloned());
        environment.retain(|(key, _)| !matches!(key.to_str(), Some(RUSTFLAGS | ENCODED_RUSTFLAGS)));
        environment.push((
            OsString::from(ENCODED_RUSTFLAGS),
            OsString::from(flags.join("\u{1f}")),
        ));
        // The floor builds on rawr's nightly, the compiler its records are
        // of, through Cargo's own variable over any the project's config
        // names (D1197.6).
        let [toolchain, rustc, configured] = crate::runner::runtime::COMPILER_VARIABLES;
        environment.retain(|(key, _)| {
            !key.to_str()
                .is_some_and(|key| [toolchain, rustc, configured].contains(&key))
        });
        environment.push((
            OsString::from(toolchain),
            OsString::from(crate::cargo::toolchain::active().name()),
        ));
        environment.push((OsString::from(rustc), self.rustc.clone().into_os_string()));
        environment.retain(|(key, _)| {
            !matches!(
                key.to_str(),
                Some(WORKSPACE_WRAPPER | rawr_import_model::record::LAYOUT)
            )
        });
        if let Some(observed) = &self.observed {
            environment.push((
                OsString::from(WORKSPACE_WRAPPER),
                observed.driver.clone().into_os_string(),
            ));
            let mut named = observed.root.clone().into_os_string();
            named.push("\t");
            named.push(&observed.records);
            environment.push((OsString::from(rawr_import_model::record::LAYOUT), named));
        }
    }

    /// Copy the floor that the build whose JSON is `messages` linked into
    /// `destination`, beside the runner's copy, with its digest. `Ok(())`
    /// with nothing copied when the build linked no floor, as a runner whose
    /// manifest has none.
    pub(super) fn seal(
        &self,
        messages: &crate::cargo::messages::Messages<'_>,
        destination: &Path,
        runner: &Path,
        environment: &[(OsString, OsString)],
    ) -> Result<(), node::Error> {
        let Some(built) = messages
            .iter()
            .filter(|message| is_artifact_of(message, PACKAGE))
            .flat_map(|message| message.paths())
            .find(|path| path.ends_with(std::env::consts::DLL_SUFFIX))
            .map(Path::new)
        else {
            return Ok(());
        };
        let name = built
            .file_name()
            .ok_or_else(|| node::Error::Transform("the runner's floor has no file name".into()))?;
        loads(runner, &name.to_string_lossy())?;
        let copy = destination.join(name);
        fs::copy(built, &copy).map_err(|source| node::Error::Io {
            operation: "copy the runner's floor into its bundle",
            path: copy.clone(),
            source,
        })?;
        crate::store::bundle::freeze_file(&copy)?;
        // Streamed: a floor is hundreds of megabytes.
        let mut hasher = Sha256::new();
        fs::File::open(&copy)
            .and_then(|mut file| std::io::copy(&mut file, &mut hasher))
            .map_err(|source| node::Error::Io {
                operation: "read the runner's floor for its digest",
                path: copy.clone(),
                source,
            })?;
        let digest = self.digest(messages, hasher.finalize().into(), environment);
        let file = destination.join(DIGEST_FILE);
        fs::write(&file, &digest).map_err(|source| node::Error::Io {
            operation: "write the runner's floor digest",
            path: file.clone(),
            source,
        })?;
        crate::store::bundle::freeze_file(&file)?;
        self.join_records(destination, &digest)?;
        let file = destination.join(UNITS_FILE);
        fs::write(&file, self.units(messages, &copy)).map_err(|source| node::Error::Io {
            operation: "write the runner's floor units",
            path: file.clone(),
            source,
        })?;
        crate::store::bundle::freeze_file(&file)
    }

    /// What a piece built against the floor at `floor` names, one line to
    /// each, its fields split by tabs (D1155.2): `rustc`, each of the
    /// floor's flags, `floor`, each unit the floor linked as `extern`
    /// with its package, crate and metadata file, each such file's
    /// [`Seal`] as `unit`, and each directory of the link search. A piece
    /// names these exact files and starts no Cargo resolution of its own.
    fn units(&self, messages: &crate::cargo::messages::Messages<'_>, floor: &Path) -> String {
        let mut lines = vec![
            format!("rustc\t{}", self.rustc.display()),
            format!("floor\t{}", floor.display()),
        ];
        lines.extend(self.flags.iter().map(|flag| format!("flag\t{flag}")));
        let mut searched = std::collections::BTreeSet::new();
        for message in messages.iter() {
            for linked in message.linked_paths() {
                searched.insert(linked.to_owned());
            }
            let package = message.package_id().map(package_name);
            let library = message
                .target_kind()
                .is_some_and(|kind| matches!(kind, "lib" | "rlib" | "dylib" | "proc-macro"));
            if message.reason() != Some("compiler-artifact")
                || !library
                || matches!(package, Some(RUNNER | PACKAGE) | None)
            {
                continue;
            }
            let paths = message.paths().collect::<Vec<_>>();
            let file = paths
                .iter()
                .find(|path| path.ends_with(".rmeta"))
                .or_else(|| paths.iter().find(|path| path.ends_with(".rlib")))
                .or_else(|| paths.first());
            let (Some(package), Some(name), Some(file)) = (package, message.target_name(), file)
            else {
                continue;
            };
            if let Some(directory) = Path::new(file).parent() {
                searched.insert(format!("dependency={}", directory.display()));
            }
            lines.push(format!("extern\t{package}\t{name}\t{file}"));
            if let Some(seal) = Seal::of(Path::new(file)) {
                lines.push(seal.line(file));
            }
        }
        lines.extend(
            searched
                .into_iter()
                .map(|search| format!("search\t{search}")),
        );
        lines.push(String::new());
        lines.join("\n")
    }

    /// The digest of the floor whose own digest is `floor` (D1149.3): of the
    /// compiler, every flag the build passed, the target's cfgs under them
    /// (its target-cpu features, panic strategy and debug assertions among
    /// them), each resident unit's package, profile settings and files,
    /// which Cargo names by their `-C metadata`, and the floor itself.
    fn digest(
        &self,
        messages: &crate::cargo::messages::Messages<'_>,
        floor: [u8; 32],
        environment: &[(OsString, OsString)],
    ) -> String {
        let mut units = messages
            .iter()
            .filter(|message| message.reason() == Some("compiler-artifact"))
            .filter(|message| message.package_id().map(package_name) != Some(RUNNER))
            .map(|message| {
                let mut unit = String::new();
                unit.push_str(message.package_id().unwrap_or_default());
                unit.push('\n');
                unit.push_str(&message.settings().unwrap_or_default());
                for path in message.paths() {
                    unit.push('\n');
                    unit.push_str(path);
                }
                unit
            })
            .collect::<Vec<_>>();
        // Cargo reports units in the order they finish.
        units.sort();
        let user = environment
            .iter()
            .filter(|(key, _)| matches!(key.to_str(), Some(RUSTFLAGS | ENCODED_RUSTFLAGS)))
            .map(|(key, value)| format!("{}={}", key.to_string_lossy(), value.to_string_lossy()))
            .collect::<Vec<_>>();
        let mut hasher = Sha256::new();
        for part in [DOMAIN, self.version.as_bytes()]
            .into_iter()
            .chain(self.flags.iter().map(String::as_bytes))
            .chain(user.iter().map(String::as_bytes))
        {
            hasher.update(part);
            hasher.update([0]);
        }
        hasher.update(self.cfgs().as_bytes());
        hasher.update([0]);
        for unit in &units {
            hasher.update(unit.as_bytes());
            hasher.update([0]);
        }
        hasher.update(floor);
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// `rustc --print cfg` under the floor's flags. Empty when it fails, as
    /// the floor's bytes still differ with any cfg that changes its code.
    fn cfgs(&self) -> String {
        self.print_cfgs(&self.flags)
    }

    /// `rustc --print cfg` with no flags, which a config's
    /// `target.<cfg>.rustflags` keys are matched against.
    fn cfgs_without_flags(&self) -> String {
        self.print_cfgs(&[])
    }

    fn print_cfgs(&self, flags: &[String]) -> String {
        Command::new(&self.rustc)
            .args(["--print", "cfg"])
            .args(flags)
            .stdin(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())
            .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
            .unwrap_or_default()
    }
}

/// A unit file as the floor's build left it: its length, its modification
/// time and its digest.
struct Seal {
    bytes: u64,
    /// Nanoseconds since the epoch.
    modified: u128,
    digest: String,
}

impl Seal {
    /// The seal of the file at `path`, read whole. `None` when it can't be
    /// read.
    fn of(path: &Path) -> Option<Self> {
        let metadata = fs::metadata(path).ok()?;
        let mut hasher = Sha256::new();
        std::io::copy(&mut fs::File::open(path).ok()?, &mut hasher).ok()?;
        Some(Self {
            bytes: metadata.len(),
            modified: modified(&metadata)?,
            digest: hex(&hasher.finalize()),
        })
    }

    /// Its `unit` line in the unit list, for the file `path`.
    fn line(&self, path: &str) -> String {
        format!(
            "unit\t{}\t{}\t{}\t{path}",
            self.bytes, self.modified, self.digest
        )
    }

    /// Whether the file at `path` still holds what this seal records: its
    /// length and time unchanged, or, when Cargo wrote it again, the same
    /// bytes.
    fn holds(&self, path: &Path) -> bool {
        let Ok(metadata) = fs::metadata(path) else {
            return false;
        };
        if metadata.len() != self.bytes {
            return false;
        }
        if modified(&metadata) == Some(self.modified) {
            return true;
        }
        Self::of(path).is_some_and(|now| now.digest == self.digest)
    }
}

fn modified(metadata: &fs::Metadata) -> Option<u128> {
    let since = metadata
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?;
    Some(since.as_nanos())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The first unit the floor beside the runner bundle `bundle` linked whose
/// file no longer holds what the floor's build left there, as a later build
/// in the shared build directory rewrote it. A piece built against it would
/// not match the floor. `None` when every unit holds, and for a unit list
/// sealed before units had seals.
pub(crate) fn changed_unit(bundle: &Path) -> Option<std::path::PathBuf> {
    let units = fs::read_to_string(bundle.join(UNITS_FILE)).ok()?;
    units.lines().find_map(|line| {
        let fields = line.split('\t').collect::<Vec<_>>();
        let ["unit", bytes, modified, digest, path] = fields.as_slice() else {
            return None;
        };
        let seal = Seal {
            bytes: bytes.parse().ok()?,
            modified: modified.parse().ok()?,
            digest: (*digest).to_owned(),
        };
        let path = Path::new(path);
        (!seal.holds(path)).then(|| path.to_path_buf())
    })
}

/// Check that the runner at `runner` loads the floor named `floor` and
/// std's dylib (D1155.1): a build whose flags lost `-C prefer-dynamic`
/// links its crates statically, beside a floor no piece can grow. Read
/// with `otool -L` on macOS; elsewhere, and where `otool` isn't there, it
/// isn't checked.
fn loads(runner: &Path, floor: &str) -> Result<(), node::Error> {
    if !cfg!(target_os = "macos") {
        return Ok(());
    }
    let Ok(output) = Command::new("otool").arg("-L").arg(runner).output() else {
        return Ok(());
    };
    if !output.status.success() {
        return Ok(());
    }
    let listed = String::from_utf8_lossy(&output.stdout);
    let named = |name: &str| {
        listed.lines().skip(1).any(|line| {
            line.trim_start()
                .split(' ')
                .next()
                .is_some_and(|path| path.ends_with(name))
        })
    };
    let std = listed
        .lines()
        .skip(1)
        .any(|line| line.contains("/libstd-") || line.contains("@rpath/libstd-"));
    if named(floor) && std {
        return Ok(());
    }
    Err(node::Error::Transform(
        format!("the runner doesn't load its floor `{floor}` and std's dylib").into(),
    ))
}

/// Whether `message` is a compiled artifact of `package`.
fn is_artifact_of(message: &crate::cargo::messages::Message<'_>, package: &str) -> bool {
    message.reason() == Some("compiler-artifact")
        && message.package_id().map(package_name) == Some(package)
}

/// The package a Cargo package id names: `path+file:///a/b#name@1.0`, or
/// `path+file:///a/name#1.0` when its directory takes its name.
fn package_name(id: &str) -> &str {
    let (source, rest) = id.rsplit_once('#').unwrap_or(("", id));
    match rest.split_once('@') {
        Some((name, _)) => name,
        None => source.rsplit('/').next().unwrap_or(source),
    }
}

/// The file the root's compile writes its static records to, beside its
/// layout records at `layouts`, as rawr's driver names it.
fn static_records(layouts: &Path) -> std::path::PathBuf {
    layouts.with_extension("statics")
}

/// Write `file` with the header `header` naming the floor's `digest`, then
/// the records at `records`, when it holds any.
fn join(records: &Path, file: &Path, header: &str, digest: &str) -> Result<(), node::Error> {
    let text = match fs::read_to_string(records) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(source) => {
            return Err(node::Error::Io {
                operation: "read the records the runner's root wrote",
                path: records.to_path_buf(),
                source,
            });
        }
    };
    if text.is_empty() {
        return Ok(());
    }
    fs::write(file, format!("{header}\t{digest}\n{text}")).map_err(|source| node::Error::Io {
        operation: "write the runner's floor records",
        path: file.to_path_buf(),
        source,
    })?;
    crate::store::bundle::freeze_file(file)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;

    fn floor() -> super::Floor {
        super::Floor {
            flags: vec!["-C".to_owned(), "prefer-dynamic".to_owned()],
            version: "rustc 1.0.0\n".to_owned(),
            rustc: std::path::PathBuf::from("/absent/rustc"),
            observed: None,
        }
    }

    /// The floor's flags follow the ones Cargo would pass the project's
    /// units, in `CARGO_ENCODED_RUSTFLAGS`: the environment's own, or a
    /// config's `target.<triple>.rustflags`, which overrides its
    /// `build.rustflags` (D1155.1).
    #[test]
    fn the_floors_flags_follow_the_projects_effective_ones() {
        let project = std::env::temp_dir().join(format!("rawr-floor-flags-{}", std::process::id()));
        let home = project.join("home");
        std::fs::create_dir_all(project.join(".cargo")).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let encoded = |environment: &[(OsString, OsString)]| {
            environment
                .iter()
                .filter(|(key, _)| key == "CARGO_ENCODED_RUSTFLAGS")
                .map(|(_, value)| value.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        let configure = |environment: &mut Vec<(OsString, OsString)>| {
            floor().configure(&project, &home, "aarch64-apple-darwin", environment);
        };
        let mut environment = vec![(OsString::from("RUSTFLAGS"), OsString::from("-Dwarnings"))];
        configure(&mut environment);
        assert_eq!(
            encoded(&environment),
            ["-Dwarnings\u{1f}-C\u{1f}prefer-dynamic"]
        );
        assert!(environment.iter().all(|(key, _)| key != "RUSTFLAGS"));
        std::fs::write(
            project.join(".cargo/config.toml"),
            "[build]\nrustflags = [\"--cfg\", \"built\"]\n\
             [target.aarch64-apple-darwin]\nrustflags = [\"--cfg\", \"targeted\"]\n",
        )
        .unwrap();
        let mut environment = Vec::new();
        configure(&mut environment);
        assert_eq!(
            encoded(&environment),
            ["--cfg\u{1f}targeted\u{1f}-C\u{1f}prefer-dynamic"]
        );
        let _ = std::fs::remove_dir_all(&project);
    }

    /// The floor's build runs the floor's compiler, rawr's nightly, over
    /// any compiler the project's environment names (D1197.6).
    #[test]
    fn the_floor_builds_on_rawrs_nightly_over_the_projects_compiler() {
        let project =
            std::env::temp_dir().join(format!("rawr-floor-nightly-{}", std::process::id()));
        let home = project.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let mut environment = [
            ("RUSTUP_TOOLCHAIN", "stable"),
            ("RUSTC", "/project/rustc"),
            ("CARGO_BUILD_RUSTC", "/project/rustc"),
        ]
        .map(|(key, value)| (OsString::from(key), OsString::from(value)))
        .to_vec();
        floor().configure(&project, &home, "aarch64-apple-darwin", &mut environment);
        let value = |name: &str| {
            environment
                .iter()
                .filter(|(key, _)| key == name)
                .map(|(_, value)| value.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            value("RUSTUP_TOOLCHAIN"),
            [crate::cargo::toolchain::active().name()]
        );
        assert_eq!(value("RUSTC"), ["/absent/rustc"]);
        assert!(value("CARGO_BUILD_RUSTC").is_empty());
        let _ = std::fs::remove_dir_all(&project);
    }

    /// rawr's driver observes the build of the runner's root, and the
    /// records its compile wrote join the floor's digest beside it, one
    /// header over them (D1197.3).
    #[test]
    fn the_roots_layout_records_join_under_the_floors_digest() {
        let root = std::env::temp_dir().join(format!("rawr-floor-layouts-{}", std::process::id()));
        let destination = root.join("bundle");
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::create_dir_all(&destination).unwrap();
        let mut floor = floor();
        floor.observe(std::path::PathBuf::from("/driver"), &root);
        let mut environment = Vec::new();
        floor.configure(&root, &root, "aarch64-apple-darwin", &mut environment);
        let value = |name: &str| {
            environment
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.to_string_lossy().into_owned())
        };
        assert_eq!(value("RUSTC_WORKSPACE_WRAPPER").as_deref(), Some("/driver"));
        let named = value(rawr_import_model::record::LAYOUT).unwrap();
        let (manifest, records) = named.split_once('\t').unwrap();
        assert_eq!(
            std::path::Path::new(manifest),
            std::fs::canonicalize(&root).unwrap()
        );
        floor.join_records(&destination, "digest-a").unwrap();
        assert!(
            !destination.join(super::LAYOUT_FILE).exists(),
            "no records, no file"
        );
        let record = "type\tk\tk\tdep::T\t8\t8\tnone\nfield\tx\t0\t8\t8\t0\tu64\n";
        std::fs::write(records, record).unwrap();
        floor.join_records(&destination, "digest-a").unwrap();
        assert_eq!(
            std::fs::read_to_string(destination.join(super::LAYOUT_FILE)).unwrap(),
            format!("rawr.layout/v1\tdigest-a\n{record}")
        );
        assert!(!destination.join(super::STATICS_FILE).exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The statics the root's compile recorded beside its layouts join the
    /// floor's digest in their own file, one header over them (D1198.2).
    #[test]
    fn the_roots_static_records_join_under_the_floors_digest() {
        let root = std::env::temp_dir().join(format!("rawr-floor-statics-{}", std::process::id()));
        let destination = root.join("bundle");
        std::fs::create_dir_all(root.join("target")).unwrap();
        std::fs::create_dir_all(&destination).unwrap();
        let mut floor = floor();
        floor.observe(std::path::PathBuf::from("/driver"), &root);
        let layouts = std::fs::canonicalize(&root)
            .unwrap()
            .join("target")
            .join(super::RECORDS);
        let record = "function\t_RNvCs1_3dep4next\tdep::next\n";
        std::fs::write(super::static_records(&layouts), record).unwrap();
        floor.join_records(&destination, "digest-b").unwrap();
        assert!(
            !destination.join(super::LAYOUT_FILE).exists(),
            "no layouts, no file"
        );
        assert_eq!(
            std::fs::read_to_string(destination.join(super::STATICS_FILE)).unwrap(),
            format!("rawr.statics/v1\tdigest-b\n{record}")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A package id names its package after `#`, or by its directory when
    /// the directory takes the package's name.
    #[test]
    fn a_package_id_names_its_package() {
        assert_eq!(
            super::package_name(
                "path+file:///w/rawr-crates/floor#rawr-generated-runner-floor@0.0.0"
            ),
            "rawr-generated-runner-floor"
        );
        assert_eq!(
            super::package_name("path+file:///w/rawr-generated-runner#0.0.0"),
            "rawr-generated-runner"
        );
        assert_eq!(
            super::package_name(
                "registry+https://github.com/rust-lang/crates.io-index#iced@0.14.0"
            ),
            "iced"
        );
    }

    /// A unit the floor linked that a later build in the shared build
    /// directory rewrote with other bytes is changed; one rewritten with
    /// the same bytes, or untouched, still holds.
    #[test]
    fn a_unit_rewritten_with_other_bytes_is_changed() {
        let bundle = std::env::temp_dir().join(format!("rawr-floor-seals-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&bundle);
        std::fs::create_dir_all(&bundle).unwrap();
        let unit = bundle.join("libdep-0123456789abcdef.rmeta");
        std::fs::write(&unit, b"metadata").unwrap();
        let path = unit.display().to_string();
        let seal = super::Seal::of(&unit).unwrap();
        std::fs::write(
            bundle.join(super::UNITS_FILE),
            format!("extern\tdep\tdep\t{path}\n{}\n", seal.line(&path)),
        )
        .unwrap();
        assert_eq!(super::changed_unit(&bundle), None);
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
        let rewrite = |bytes: &[u8]| {
            std::fs::write(&unit, bytes).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&unit)
                .unwrap()
                .set_modified(later)
                .unwrap();
        };
        rewrite(b"metadata");
        assert_eq!(super::changed_unit(&bundle), None, "the same bytes");
        rewrite(b"metadatb");
        assert_eq!(super::changed_unit(&bundle), Some(unit.clone()));
        std::fs::remove_file(&unit).unwrap();
        assert_eq!(super::changed_unit(&bundle), Some(unit));
        let _ = std::fs::remove_dir_all(&bundle);
    }

    /// The digest changes with the floor's bytes and with the build's
    /// units, whatever order Cargo reported them in.
    #[test]
    fn the_digest_covers_the_floor_and_its_units_in_any_order() {
        let unit = |name: &str| {
            format!(
                "{{\"reason\":\"compiler-artifact\",\"package_id\":\"registry+x#{name}@1.0.0\",\
                 \"filenames\":[\"/b/lib{name}-0123.rlib\"],\"profile\":{{\"opt_level\":\"3\",\
                 \"debug_assertions\":false,\"overflow_checks\":false}}}}\n"
            )
        };
        let forward = [unit("a"), unit("b")].concat();
        let backward = [unit("b"), unit("a")].concat();
        let digest = |output: &str, floor: &[u8]| {
            let messages = crate::cargo::messages::Messages::parse(output.as_bytes());
            let floor = <sha2::Sha256 as sha2::Digest>::digest(floor).into();
            super::Floor::digest(&self::floor(), &messages, floor, &[])
        };
        assert_eq!(digest(&forward, b"floor"), digest(&backward, b"floor"));
        assert_ne!(digest(&forward, b"floor"), digest(&forward, b"other floor"));
        assert_ne!(digest(&forward, b"floor"), digest(&unit("a"), b"floor"));
    }
}
