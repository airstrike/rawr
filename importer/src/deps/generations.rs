//! The global env's build directories, one per toolchain generation
//! (D1153.3). A project's runner builds compile in its generation's
//! directory under rawr's home, so a second project on the same crates
//! finds their units fresh there. Each directory's `rawr-units` records
//! ([`super::project`]) are the registry of what it holds: a generation no
//! live record names goes once no build holds it. Nothing goes by age
//! (D986).

use std::fs;
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

use rawr_location::env::units;
use rawr_location::env::BuildDir;

/// The prefix of a generation's directory renamed aside to be removed, so
/// no build mistakes a half-removed one for a live one.
const RETIRED: &str = ".retired-";

/// Hold the generation `build` for a runner build of `project`. A wait
/// says so in rawr's own words, naming the directory, the process that
/// holds it and the project it builds (D664). A retirement that removed
/// the directory while this waited sends it to a new one.
pub(crate) fn lock(build: &BuildDir, project: &Path) -> io::Result<crate::blocking::Exclusive> {
    lock_saying(build, project, crate::progress::blocked)
}

/// [`lock`], saying a wait through `say`.
fn lock_saying(
    build: &BuildDir,
    project: &Path,
    say: impl FnOnce(&str),
) -> io::Result<crate::blocking::Exclusive> {
    let directory = build.as_path();
    let path = build.lock_path();
    let what = format!("rawr's shared build directory {}", directory.display());
    let mut say = Some(say);
    loop {
        fs::create_dir_all(directory)?;
        let file = super::open_lock(&path)?;
        let opened = file.metadata()?.ino();
        let held =
            crate::blocking::Exclusive::in_rawr_words(file, &path, &what, project, |line| {
                if let Some(say) = say.take() {
                    say(line);
                }
            })?;
        if fs::metadata(&path).is_ok_and(|on_disk| on_disk.ino() == opened) {
            return Ok(held);
        }
    }
}

/// After a successful runner build of the workspace `work` in `build`,
/// which the caller holds: remove `work`'s records from the other
/// generations of the same profile, which differ from this one only in the
/// rustc commit or the rustflags and which this build supersedes, then
/// every other generation no live record names, unless a build holds it.
/// A generation of another profile that `work` still names stays, as a
/// test's beside a run's.
pub(crate) fn retire(build: &BuildDir, work: &Path) {
    if build.generation().is_none() {
        return;
    }
    units::supersede(build, &super::project::record_file(work));
    for other in build.siblings().iter().filter(|sibling| *sibling != build) {
        retire_unnamed(other);
    }
    if let Some(parent) = build.as_path().parent() {
        clear_retired(parent);
    }
}

/// `rawr cache clean`: remove every generation of the global env in the
/// Rawr home `home` that no live record names and no build holds.
pub fn clean(home: &Path) {
    let builds = BuildDir::all(home);
    for build in &builds {
        retire_unnamed(build);
    }
    if let Some(parent) = builds.first().and_then(|build| build.as_path().parent()) {
        clear_retired(parent);
    }
}

/// Remove `build` when no live record names it and its lock is free. It
/// never waits: a held one stays for a later build to retire.
fn retire_unnamed(build: &BuildDir) {
    let directory = build.as_path();
    if units::named_any(directory) {
        return;
    }
    let Ok(file) = super::open_lock(&build.lock_path()) else {
        return;
    };
    if file.try_lock().is_err() {
        return;
    }
    // A build that finished while this looked may have written a record.
    if units::named_any(directory) {
        return;
    }
    let Some(name) = directory.file_name() else {
        return;
    };
    let mut retired = std::ffi::OsString::from(RETIRED);
    retired.push(name);
    retired.push(format!("-{}", std::process::id()));
    let retired = directory.with_file_name(retired);
    if fs::rename(directory, &retired).is_ok() {
        let _ = fs::remove_dir_all(&retired);
    }
    // The lock goes with the directory; a build that waited on it takes a
    // new one ([`lock`]).
    drop(file);
}

/// Finish removing the generations an interrupted retirement renamed
/// aside in `builds`, an env's build directories' parent.
fn clear_retired(builds: &Path) {
    for entry in fs::read_dir(builds).into_iter().flatten().flatten() {
        if entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.starts_with(RETIRED))
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

#[cfg(test)]
mod tests;
