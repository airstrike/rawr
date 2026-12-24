//! The Cargo build directories rawr's builds compile in: the global env's
//! for the project's toolchain generation ([`generations`], D1153.3), or,
//! for a project in a local env, the one `cargo build` uses
//! (`build.build-dir`, else the target directory), where a unit `cargo
//! build` compiled is reused, and the reverse. Rawr removes only its own
//! units there, and never a unit another project's last build named.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub(crate) mod generations;
mod named;
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) mod nightly;
pub(crate) mod project;

/// The project's Cargo build directory, created if absent.
pub(crate) fn directory(build: &Path) -> io::Result<PathBuf> {
    fs::create_dir_all(build)?;
    Ok(build.to_path_buf())
}

/// Held by every runner build in the project across its Cargo run and any
/// read of what Cargo wrote, so no other Rawr build changes the shared files
/// in between. It lives in `<target>/rawr`, which `cargo clean` removes with
/// the rest. Every worktree on one target directory shares it. A wait for
/// it says so, naming the process that holds it and the project it builds.
/// The nightly build has its own ([`nightly_lock`]).
pub(crate) fn lock(rawr: &Path, project: &Path) -> io::Result<crate::blocking::Exclusive> {
    fs::create_dir_all(rawr)?;
    let path = rawr.join("build.lock");
    crate::blocking::Exclusive::building(open_lock(&path)?, &path, BUILD_DIRECTORY, project)
}

/// The lock file at `path`, kept as it is: it names its holder.
fn open_lock(path: &Path) -> io::Result<File> {
    fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
}

/// The pinned nightly's check build directory, which feeds extraction: one
/// per volume per pinned toolchain (D700), for the project whose rawr
/// directory is `rawr`. Cargo alone judges what in it is fresh. A path
/// crate's units are keyed there by its absolute path, since the harness's
/// workspace root never contains it, so a same-named crate of another
/// project never stands in for it.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn nightly_directory(home: &Path, rawr: &Path) -> PathBuf {
    nightly_home(home, rawr)
        .join(NIGHTLY)
        .join(crate::cargo::toolchain::active().name())
}

/// The home of the nightly directories a project whose rawr directory is
/// `rawr` builds in: rawr's `home` where the two share a volume, else
/// `.rawr` at the root of the project's volume. A build's outputs are
/// copied into the project's bundles, and a copy within a volume is a
/// clone (`relocate`), where one across volumes writes every byte again.
fn nightly_home(home: &Path, rawr: &Path) -> PathBuf {
    use std::os::unix::fs::MetadataExt as _;
    let existing = |path: &Path| {
        path.ancestors()
            .find_map(|path| Some((fs::canonicalize(path).ok()?, fs::metadata(path).ok()?.dev())))
    };
    let (Some((_, home_volume)), Some((project, volume))) = (existing(home), existing(rawr)) else {
        return home.to_path_buf();
    };
    if home_volume == volume {
        return home.to_path_buf();
    }
    project
        .ancestors()
        .take_while(|path| fs::metadata(path).is_ok_and(|metadata| metadata.dev() == volume))
        .last()
        .map_or_else(|| home.to_path_buf(), |root| root.join(".rawr"))
}

const NIGHTLY: &str = "nightly";

/// What a wait for a build directory names, as Cargo's "Blocking waiting
/// for file lock on build directory" does, with the holder's pid (D664).
const BUILD_DIRECTORY: &str = "build directory";

/// What a wait for the nightly's directory names: it is rawr's, shared by
/// every project on the machine, and no build directory of the user's.
const NIGHTLY_DIRECTORY: &str = "rawr's shared check directory";

/// Lock the nightly `directory` for one Cargo run and the copy of what it
/// wrote, so no other project's build rewrites those files in between and
/// cleanup skips the directory. A wait names the directory as rawr's, with
/// the process that uses it and the project it extracts for. The rawr
/// executable that locks it is recorded among its users, as a runtime's
/// are (#963), which keeps it while that rawr stays installed.
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn nightly_lock(
    directory: &Path,
    project: &Path,
) -> io::Result<crate::blocking::Exclusive> {
    use std::os::unix::fs::MetadataExt as _;
    let path = directory.join(".lock");
    loop {
        fs::create_dir_all(directory)?;
        let file = open_lock(&path)?;
        let opened = file.metadata()?.ino();
        let held = crate::blocking::Exclusive::extracting(file, &path, NIGHTLY_DIRECTORY, project)?;
        // Cleanup renames an unlocked directory aside before removing it; a
        // lock taken on the retired one is retaken on a new directory.
        if fs::metadata(&path).is_ok_and(|on_disk| on_disk.ino() == opened) {
            if let Ok(executable) = std::env::current_exe() {
                crate::runner::runtime::users::Users::of(directory).enroll(&executable);
            }
            return Ok(held);
        }
    }
}

/// Retire, in the background, the nightly directories of other pins that
/// no installed rawr uses and no build holds: by reference, never by age
/// (D986). It never waits for a lock or reads free disk (D608.7).
#[cfg_attr(not(feature = "rustc-driver"), allow(dead_code))]
pub(crate) fn retire_nightly(current: &Path) {
    let Some(root) = current.parent().map(Path::to_path_buf) else {
        return;
    };
    let current = current.to_path_buf();
    let _ = std::thread::Builder::new()
        .name("rawr-nightly-cleanup".into())
        .spawn(move || {
            crate::runner::runtime::prune(&root, &[current.as_path()], Duration::ZERO);
        });
}

/// `rawr cache clean`: remove every nightly directory no installed rawr
/// uses, the current pin's included, unless a build holds it.
pub fn clean_nightly(home: &Path) {
    crate::runner::runtime::prune(&home.join(NIGHTLY), &[], Duration::ZERO);
}

/// After a successful build in `shared`, remove Rawr's own crates left by
/// other Rawr installs: units whose dep-info names sources outside the Rawr
/// root this build used. `used` is the build's Cargo JSON or dep-info, which
/// names the `rawr` crate's `src/lib.rs`. Third-party crates, per-project
/// generated crates and the units in `kept`, which another project's last
/// build named ([`project::named_elsewhere`]), are kept: in an env's build
/// directory another install's units may be another project's (D1153.3).
/// Best effort; the caller holds the build lock.
pub(crate) fn prune_rawr(shared: &Path, used: &[u8], kept: &BTreeSet<String>) {
    let contains = |needle: &str| {
        used.windows(needle.len())
            .any(|window| window == needle.as_bytes())
    };
    let (profiles, units) = rawr_units(shared);
    let Some(root) = units
        .iter()
        .find(|(krate, _, source)| krate == "rawr" && contains(&source.to_string_lossy()))
        .and_then(|(_, _, source)| source.parent()?.parent())
        .map(Path::to_path_buf)
    else {
        return;
    };
    let stale = units
        .iter()
        .filter(|(_, hash, source)| !source.starts_with(&root) && !kept.contains(hash))
        .map(|(_, hash, _)| hash.as_str())
        .collect::<Vec<_>>();
    remove_units(&profiles, &stale);
}

/// Remove Rawr's own units in `shared` whose sources lie under any of
/// `sources`: the copies of rawr a runner compiled in the project before it
/// linked rawr's shared runtime (D620). A crate the project itself takes
/// from a registry is kept, and so are the units in `kept`, as
/// [`prune_rawr`] keeps them. Best effort; the caller holds the build lock.
pub(crate) fn prune_rawr_from(shared: &Path, sources: &[PathBuf], kept: &BTreeSet<String>) {
    let (profiles, units) = rawr_units(shared);
    let stale = units
        .iter()
        .filter(|(_, hash, source)| {
            sources.iter().any(|root| source.starts_with(root)) && !kept.contains(hash)
        })
        .map(|(_, hash, _)| hash.as_str())
        .collect::<Vec<_>>();
    remove_units(&profiles, &stale);
}

/// The profile directories in `shared` and Rawr's own units in them: each
/// unit's crate, hash and first source file, from its dep-info.
#[allow(clippy::type_complexity)]
fn rawr_units(shared: &Path) -> (Vec<PathBuf>, Vec<(String, String, PathBuf)>) {
    // The runner's crates and its members' (`runner::workspace::member`) are
    // the project's, wherever rawr's sources are.
    let own = |name: &str| {
        name == "rawr"
            || (name.starts_with("rawr_")
                && !name.starts_with("rawr_generated_runner")
                && name != "rawr_resolution_harness")
    };
    let profiles = profiles(shared);
    let mut units = Vec::new();
    for profile in &profiles {
        for unit in Unit::all(profile)
            .into_iter()
            .filter(|unit| own(&unit.krate))
        {
            // Only Rawr's own units' dep-info is read (#1848).
            let source = unit.dep_info().into_iter().find_map(|path| {
                let text = fs::read_to_string(path).ok()?;
                let (_, sources) = text.lines().next()?.split_once(": ")?;
                sources.split(' ').next().map(PathBuf::from)
            });
            if let Some(source) = source {
                units.push((unit.krate, unit.hash, source));
            }
        }
    }
    (profiles, units)
}

/// Remove the Rawr units with the `stale` hashes from each profile.
fn remove_units(profiles: &[PathBuf], stale: &[&str]) {
    if stale.is_empty() {
        return;
    }
    for profile in profiles {
        for unit in Unit::all(profile) {
            if unit.krate.contains("rawr") && stale.contains(&unit.hash.as_str()) {
                let _ = fs::remove_dir_all(&unit.directory);
            }
        }
    }
}

/// A unit in a profile directory. In the pinned Cargo's build-dir layout
/// each unit has its own `build/<package>/<hash>/`: its outputs and rustc's
/// dep-info in `out`, its fingerprint in `fingerprint` and a build script's
/// run in `run`.
struct Unit {
    /// Its package's name with dashes as underscores, as its crate and its
    /// incremental directories spell it.
    krate: String,
    /// The 16-hex hash Cargo names its directory with.
    hash: String,
    directory: PathBuf,
}

impl Unit {
    /// The units of `profile`.
    fn all(profile: &Path) -> Vec<Self> {
        let mut units = Vec::new();
        for package in fs::read_dir(profile.join(BUILD))
            .into_iter()
            .flatten()
            .flatten()
        {
            let name = package.file_name();
            let Some(krate) = name.to_str().map(|name| name.replace('-', "_")) else {
                continue;
            };
            for unit in fs::read_dir(package.path()).into_iter().flatten().flatten() {
                let Some(hash) = unit
                    .file_name()
                    .to_str()
                    .filter(|hash| is_hash(hash))
                    .map(str::to_owned)
                else {
                    continue;
                };
                units.push(Self {
                    krate: krate.clone(),
                    hash,
                    directory: unit.path(),
                });
            }
        }
        units
    }

    /// The crate and hash of the unit `path` lies in: a path under
    /// `build/<package>/<hash>/`.
    fn of(path: &Path) -> Option<(String, String)> {
        path.ancestors().find_map(|directory| {
            let hash = directory
                .file_name()?
                .to_str()
                .filter(|hash| is_hash(hash))?;
            let package = directory.parent()?;
            (package.parent()?.file_name()? == BUILD).then_some(())?;
            let krate = package.file_name()?.to_str()?.replace('-', "_");
            Some((krate, hash.to_owned()))
        })
    }

    /// The files the unit's `out` holds.
    fn outputs(&self) -> Vec<PathBuf> {
        fs::read_dir(self.directory.join(OUT))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .collect()
    }

    /// rustc's dep-info of the unit, in its `out`.
    fn dep_info(&self) -> Vec<PathBuf> {
        let mut dep_info: Vec<PathBuf> = self
            .outputs()
            .into_iter()
            .filter(|path| path.extension().is_some_and(|extension| extension == "d"))
            .collect();
        dep_info.sort();
        dep_info
    }
}

/// The directory of a profile's units.
const BUILD: &str = "build";
/// A unit's outputs, in its directory.
const OUT: &str = "out";

/// Whether `name` is a unit's 16-hex hash.
fn is_hash(name: &str) -> bool {
    name.len() == 16 && name.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The object files a 64-bit Mach-O executable's debug map (`N_OSO` stabs)
/// names; `None` for any other format, which keeps every object.
fn debug_map_objects(binary: &Path) -> Option<std::collections::HashSet<String>> {
    let bytes = fs::read(binary).ok()?;
    let u32_at = |offset: usize| -> Option<u32> {
        Some(u32::from_le_bytes(
            bytes.get(offset..offset + 4)?.try_into().ok()?,
        ))
    };
    if u32_at(0)? != 0xfeed_facf {
        return None;
    }
    let commands = usize::try_from(u32_at(16)?).ok()?;
    let mut offset = 32;
    let mut symtab = None;
    for _ in 0..commands {
        let (command, size) = (u32_at(offset)?, usize::try_from(u32_at(offset + 4)?).ok()?);
        if command == 0x2 {
            symtab = Some((
                usize::try_from(u32_at(offset + 8)?).ok()?,
                usize::try_from(u32_at(offset + 12)?).ok()?,
                usize::try_from(u32_at(offset + 16)?).ok()?,
            ));
        }
        offset = offset.checked_add(size.max(8))?;
    }
    let (symbols, count, strings) = symtab?;
    let mut objects = std::collections::HashSet::new();
    for index in 0..count {
        let entry = symbols.checked_add(index.checked_mul(16)?)?;
        if *bytes.get(entry + 4)? != 0x66 {
            continue;
        }
        let start = strings.checked_add(usize::try_from(u32_at(entry)?).ok()?)?;
        let length = bytes.get(start..)?.iter().position(|byte| *byte == 0)?;
        let name = std::str::from_utf8(&bytes[start..start + length]).ok()?;
        // Named by file: the build directory may be spelled differently.
        if let Some(file) = Path::new(name).file_name().and_then(|file| file.to_str()) {
            objects.insert(file.to_owned());
        }
    }
    Some(objects)
}

/// The profile directories of the build directory `shared`:
/// `<shared>/<profile>` and `<shared>/<target>/<profile>`, each with Cargo's
/// `.cargo-build-lock` and its units' `build`.
fn profiles(shared: &Path) -> Vec<PathBuf> {
    let profile =
        |path: &Path| path.join(".cargo-build-lock").is_file() && path.join(BUILD).is_dir();
    let mut profiles = Vec::new();
    for child in fs::read_dir(shared).into_iter().flatten().flatten() {
        let child = child.path();
        if profile(&child) {
            profiles.push(child.clone());
        }
        for grandchild in fs::read_dir(&child).into_iter().flatten().flatten() {
            if profile(&grandchild.path()) {
                profiles.push(grandchild.path());
            }
        }
    }
    profiles
}

/// The directory rawr generates its packages in, and where it resolves to.
/// A path in it is rawr's unless it resolves outside, as a project's path
/// package reached through one of the runner's links does (#1777): that
/// package's units are the ones the project's own `cargo build` makes.
pub(crate) struct Generated<'a> {
    directory: &'a Path,
    resolved: PathBuf,
}

impl<'a> Generated<'a> {
    pub(crate) fn new(directory: &'a Path) -> Self {
        Self {
            directory,
            resolved: fs::canonicalize(directory).unwrap_or_else(|_| directory.to_path_buf()),
        }
    }

    /// Whether `path` lies in the directory and resolves there. A path that
    /// no longer resolves, as a removed generated file, is judged by where
    /// it is.
    pub(crate) fn holds(&self, path: &Path) -> bool {
        path.starts_with(self.directory)
            && fs::canonicalize(path).map_or(true, |path| path.starts_with(&self.resolved))
    }
}

/// The member names of the archive at `path`, an rlib: BSD names
/// (`#1/<length>`, the name after the header) or GNU ones (`/<offset>` into
/// the `//` table). `None` when it is not an archive.
fn archive_members(path: &Path) -> Option<std::collections::HashSet<String>> {
    let bytes = fs::read(path).ok()?;
    if !bytes.starts_with(b"!<arch>\n") {
        return None;
    }
    let text = |range: std::ops::Range<usize>| -> Option<&str> {
        std::str::from_utf8(bytes.get(range)?).ok()
    };
    let mut members = std::collections::HashSet::new();
    let mut table = None;
    let mut offset = 8;
    while let Some(header) = bytes.get(offset..offset + 60) {
        if &header[58..60] != b"`\n" {
            break;
        }
        let id = text(offset..offset + 16)?.trim_end();
        let length: usize = text(offset + 48..offset + 58)?.trim().parse().ok()?;
        let body = offset + 60;
        if let Some(size) = id.strip_prefix("#1/") {
            let size: usize = size.parse().ok()?;
            members.insert(text(body..body + size)?.trim_end_matches('\0').to_owned());
        } else if id == "//" {
            table = Some(body..body + length);
        } else if let Some(start) = id
            .strip_prefix('/')
            .and_then(|start| start.parse::<usize>().ok())
        {
            let names = text(table.clone()?)?;
            let name = names.get(start..)?;
            members.insert(name[..name.find("/\n")?].to_owned());
        } else {
            members.insert(id.trim_end_matches('/').to_owned());
        }
        offset = body + length + length % 2;
    }
    Some(members)
}

/// The package name of a Cargo package id: `path+file:///a#name@0.1.0`,
/// `path+file:///a/name#0.1.0` or `name 0.1.0 (path+file:///a)`.
fn package_name(id: &str) -> Option<&str> {
    let Some((url, fragment)) = id.split_once('#') else {
        return id.split_once(' ').map(|(name, _)| name);
    };
    match fragment.split_once('@') {
        Some((name, _)) => Some(name),
        None => url.rsplit('/').next(),
    }
}

/// Update `record`, rawr's incremental directories in a project's build
/// directory, from a runner build. A directory is `<crate>-<stable crate
/// id>`, which no message names, so a project crate of the same name has one
/// of the same shape; only a recorded one is rawr's. Each directory of a
/// crate in `rebuilt` that the build touched is recorded and kept. A crate
/// keeps at most one directory for each of its units this build named
/// (`current`), the touched ones first and then its newest recorded ones;
/// the rest go. Each kept one keeps only its last session.
fn prune_incremental(
    profiles: &[PathBuf],
    current: &BTreeMap<&str, usize>,
    rebuilt: &BTreeSet<&str>,
    record: &Path,
    before: &dyn Fn(&Path) -> bool,
) {
    let krate = |path: &Path| {
        path.file_name()
            .and_then(|name| name.to_str())
            .and_then(|name| name.rsplit_once('-'))
            .map(|(krate, _)| krate.to_owned())
    };
    let mut kept = BTreeMap::<String, Vec<PathBuf>>::new();
    for profile in profiles {
        for entry in fs::read_dir(profile.join("incremental"))
            .into_iter()
            .flatten()
            .flatten()
        {
            let path = entry.path();
            if let Some(name) = krate(&path).filter(|name| rebuilt.contains(name.as_str()))
                && !before(&path)
            {
                kept.entry(name).or_default().push(path);
            }
        }
    }
    let mut untouched = Vec::new();
    for recorded in fs::read_to_string(record).unwrap_or_default().lines() {
        let recorded = PathBuf::from(recorded);
        let touched = kept.values().flatten().any(|path| *path == recorded);
        if !touched && profiles.iter().any(|profile| recorded.starts_with(profile)) {
            let time = fs::metadata(&recorded)
                .and_then(|metadata| metadata.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            untouched.push((time, recorded));
        }
    }
    untouched.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    for (_, recorded) in untouched {
        let Some(name) = krate(&recorded) else {
            continue;
        };
        let room = current.get(name.as_str()).copied().unwrap_or(0);
        let directories = kept.entry(name).or_default();
        if directories.len() < room {
            directories.push(recorded);
        } else if before(&recorded) {
            let _ = fs::remove_dir_all(&recorded);
        }
    }
    let mut text = String::new();
    for path in kept.values().flatten() {
        prune_sessions(path);
        text.push_str(&path.to_string_lossy());
        text.push('\n');
    }
    let _ = fs::write(record, text);
}

/// Remove every session in the incremental directory `directory` but the
/// last one written, with their `.lock`s: each compile writes a new
/// `s-<time>-<id>[-<svh>]` session and rustc may leave the earlier ones
/// (#1782). The caller holds the build directory, so no compile is
/// writing one.
fn prune_sessions(directory: &Path) {
    let mut sessions: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("s-") && !name.ends_with(".lock"))
        })
        .map(|path| {
            let time = fs::metadata(&path)
                .and_then(|metadata| metadata.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            (time, path)
        })
        .collect();
    sessions.sort_by_key(|(time, _)| std::cmp::Reverse(*time));
    // A session's lock is `s-<time>-<id>.lock`.
    let lock = |path: &Path| {
        let name = path.file_name()?.to_str()?;
        let stem: Vec<&str> = name.splitn(4, '-').take(3).collect();
        Some(path.with_file_name(format!("{}.lock", stem.join("-"))))
    };
    let newest = sessions.first().and_then(|(_, path)| lock(path));
    for (_, path) in sessions.iter().skip(1) {
        let _ = fs::remove_dir_all(path);
        if let Some(stale) = lock(path).filter(|stale| Some(stale) != newest.as_ref()) {
            let _ = fs::remove_file(stale);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    #[test]
    fn the_build_directory_is_the_projects_and_the_lock_is_rawrs() {
        let root = std::env::temp_dir().join(format!("rawr-project-build-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (target, rawr) = (root.join("target"), root.join("target/rawr"));
        assert_eq!(super::directory(&target).unwrap(), target);
        let held = super::lock(&rawr, &root.join("worktree")).unwrap();
        // The holder records its pid and the project it builds, which a
        // wait from another worktree names.
        assert_eq!(
            fs::read_to_string(rawr.join("build.lock")).unwrap(),
            format!("{} {}", std::process::id(), root.join("worktree").display())
        );
        drop(held);
        assert_eq!(fs::read_to_string(rawr.join("build.lock")).unwrap(), "");
        fs::remove_dir_all(root).unwrap();
    }

    /// The nightly check build's directory is one per pin in rawr's home.
    /// Cleanup reaches it by reference, never by age (D986): another pin's
    /// goes once no installed rawr uses it, `rawr cache clean` takes the
    /// current pin's on the same terms, and a held one stays, with no wait
    /// (D608.7, D700).
    #[test]
    fn nightly_directories_go_once_no_installed_rawr_uses_them() {
        use std::path::Path;
        use std::time::{Duration, SystemTime};
        let home = std::env::temp_dir().join(format!("rawr-nightly-home-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let current = super::nightly_directory(&home, &home);
        assert_eq!(
            current,
            home.join("nightly").join(crate::cargo::toolchain::CHANNEL)
        );
        let root = home.join("nightly");
        // An installed rawr, outside any Cargo profile directory.
        let installed = home.join("bin/rawr-import");
        fs::create_dir_all(installed.parent().unwrap()).unwrap();
        fs::write(&installed, b"rawr").unwrap();
        let used = |name: &str, user: Option<&Path>| {
            let directory = root.join(name);
            let held = super::nightly_lock(&directory, &home).unwrap();
            if let Some(user) = user {
                crate::runner::runtime::users::Users::of(&directory).enroll(user);
            }
            drop(held);
        };
        used(crate::cargo::toolchain::CHANNEL, None);
        used("nightly-old", None);
        used("nightly-held", None);
        used("nightly-installed", Some(&installed));
        let held = super::nightly_lock(&root.join("nightly-held"), &home).unwrap();
        let left = || {
            let mut names = fs::read_dir(&root)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            names.sort();
            names
        };
        // Each build: other pins no installed rawr uses, the current one
        // kept, however recently each was used.
        crate::runner::runtime::prune(&root, &[current.as_path()], Duration::ZERO);
        assert_eq!(
            left(),
            [
                crate::cargo::toolchain::CHANNEL,
                "nightly-held",
                "nightly-installed"
            ]
        );
        // `rawr cache clean`: the current pin's too, unless held.
        super::clean_nightly(&home);
        assert_eq!(left(), ["nightly-held", "nightly-installed"]);
        drop(held);
        super::clean_nightly(&home);
        assert_eq!(left(), ["nightly-installed"]);
        // A reinstall replaces its user, which then reaches nothing.
        fs::write(&installed, b"reinstalled").unwrap();
        fs::File::options()
            .write(true)
            .open(&installed)
            .unwrap()
            .set_modified(SystemTime::now() + Duration::from_secs(5))
            .unwrap();
        super::clean_nightly(&home);
        assert!(left().is_empty());
        fs::remove_dir_all(home).unwrap();
    }

    /// A build that finds the nightly directory held waits for it, and the
    /// directory it then holds is the live one.
    #[test]
    fn a_nightly_lock_waits_for_the_holder() {
        let home = std::env::temp_dir().join(format!("rawr-nightly-wait-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let directory = super::nightly_directory(&home, &home);
        let held = super::nightly_lock(&directory, &home).unwrap();
        let (sender, receiver) = std::sync::mpsc::channel();
        let waiting = directory.clone();
        let waiter = std::thread::spawn(move || {
            let lock = super::nightly_lock(&waiting, std::path::Path::new("/project")).unwrap();
            sender.send(()).unwrap();
            drop(lock);
        });
        assert!(receiver
            .recv_timeout(std::time::Duration::from_millis(300))
            .is_err());
        drop(held);
        receiver.recv().unwrap();
        waiter.join().unwrap();
        fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn prune_removes_only_rawr_units_of_another_install() {
        let project = crate::store::TestProject::new("rawr-deps-prune");
        let shared = project.path().join("shared");
        let (current, old) = (
            project.path().join("hosts/a"),
            project.path().join("hosts/b"),
        );
        let mut kept = Vec::new();
        let mut removed = Vec::new();
        for (profile, krate, hash, root) in [
            ("debug", "rawr", "1111111111111111", &current),
            ("debug", "rawr_iced", "2222222222222222", &current),
            (
                "aarch64-apple-darwin/debug",
                "rawr",
                "3333333333333333",
                &old,
            ),
            (
                "aarch64-apple-darwin/debug",
                "rawr_import",
                "4444444444444444",
                &old,
            ),
            (
                "aarch64-apple-darwin/debug",
                "serde",
                "5555555555555555",
                &old,
            ),
            ("debug", "rawr_resolution_harness", "6666666666666666", &old),
        ] {
            // The pinned Cargo's build-dir layout: each unit in its own
            // `build/<package>/<hash>/`.
            let profile = shared.join(profile);
            let unit = profile
                .join("build")
                .join(krate.replace('_', "-"))
                .join(hash);
            let deps = unit.join("out");
            let fingerprint = unit.join("fingerprint");
            fs::create_dir_all(&deps).unwrap();
            fs::create_dir_all(&fingerprint).unwrap();
            fs::write(profile.join(".cargo-build-lock"), b"").unwrap();
            let rlib = deps.join(format!("lib{krate}.rlib"));
            fs::write(&rlib, b"").unwrap();
            let source = root.join("src/lib.rs");
            fs::write(
                deps.join(format!("{krate}.d")),
                format!("{}: {}\n", rlib.display(), source.display()),
            )
            .unwrap();
            let stale = root == &old && krate != "serde" && krate != "rawr_resolution_harness";
            if stale {
                removed.extend([rlib, fingerprint]);
            } else {
                kept.extend([rlib, fingerprint]);
            }
        }
        // This build used the current install's `rawr`.
        let used = format!(
            r#"{{"target":{{"src_path":"{}"}}}}"#,
            current.join("src/lib.rs").display()
        );
        super::prune_rawr(&shared, used.as_bytes(), &std::collections::BTreeSet::new());
        assert!(kept.iter().all(|path| path.exists()), "{kept:?}");
        assert!(removed.iter().all(|path| !path.exists()), "{removed:?}");
    }

    /// Two projects in one env's build directory, each run by its own rawr
    /// install. Each build keeps the other install's `rawr` units, which the
    /// other project's record names, and removes a third install's, which
    /// no record names (D1153.3).
    #[test]
    fn two_installs_dont_prune_each_others_units() {
        let project = crate::store::TestProject::new("rawr-deps-installs");
        let shared = project.path().join("shared");
        // The pinned Cargo's build-dir layout: each unit in its own
        // `build/<package>/<hash>/`.
        fs::create_dir_all(shared.join("debug/build")).unwrap();
        fs::write(shared.join("debug/.cargo-build-lock"), b"").unwrap();
        let unit = |hash: &str, install: &str| {
            let deps = shared.join("debug/build/rawr").join(hash).join("out");
            fs::create_dir_all(&deps).unwrap();
            let rlib = deps.join("librawr.rlib");
            fs::write(&rlib, b"").unwrap();
            let source = project.path().join(install).join("src/lib.rs");
            fs::write(
                deps.join("rawr.d"),
                format!("{}: {}\n", rlib.display(), source.display()),
            )
            .unwrap();
            (rlib, source)
        };
        let (first, first_source) = unit("1111111111111111", "hosts/a");
        let (second, second_source) = unit("2222222222222222", "hosts/b");
        let (third, _) = unit("3333333333333333", "hosts/c");
        let workspace = |name: &str, hash: &str| {
            let work = project.path().join(name).join("target/rawr/runner");
            fs::create_dir_all(&work).unwrap();
            fs::write(work.join("Cargo.toml"), "[package]\n").unwrap();
            let record = super::project::record_path(&shared, &work);
            fs::create_dir_all(record.parent().unwrap()).unwrap();
            fs::write(
                record,
                format!(
                    r#"{{"version":2,"workspace":"{}","named":["{hash}"],"made":[]}}"#,
                    work.display()
                ),
            )
            .unwrap();
            work
        };
        let first_work = workspace("first", "1111111111111111");
        let second_work = workspace("second", "2222222222222222");
        let used = |source: &std::path::Path| format!(r#"{{"src_path":"{}"}}"#, source.display());
        super::prune_rawr(
            &shared,
            used(&second_source).as_bytes(),
            &super::project::named_elsewhere(&shared, &second_work),
        );
        super::prune_rawr(
            &shared,
            used(&first_source).as_bytes(),
            &super::project::named_elsewhere(&shared, &first_work),
        );
        let left = [&first, &second, &third]
            .into_iter()
            .filter(|rlib| rlib.exists())
            .count();
        assert_eq!(left, 2);
        assert!(!third.exists(), "no record names the third install's");
    }
}
