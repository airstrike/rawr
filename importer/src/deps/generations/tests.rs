use std::fs;
use std::path::{Path, PathBuf};

use rawr_location::env::{BuildDir, Env, Generation};

/// The build directory of the generation of `commit` and `profile` in the
/// global env of `home`.
fn generation(home: &Path, commit: &str, profile: &str) -> BuildDir {
    let generation = Generation::new(commit, &[], profile);
    let build = BuildDir::new(&Env::global(home), &generation)
        .expect("the global env has build directories");
    fs::create_dir_all(build.as_path().join("debug/.fingerprint")).unwrap();
    build
}

/// A runner workspace whose record in `build` names one unit.
fn record(build: &BuildDir, work: &Path) {
    fs::create_dir_all(work).unwrap();
    fs::write(work.join("Cargo.toml"), "[package]\n").unwrap();
    let path = super::super::project::record_path(build.as_path(), work);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        format!(
            r#"{{"version":2,"workspace":"{}","named":["0123456789abcdef"],"made":[]}}"#,
            work.display()
        ),
    )
    .unwrap();
}

fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("rawr-generations-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

/// A project's run on a new toolchain writes its record in the new dev
/// generation, which supersedes its record in the old one; the old
/// generation, which no other record names, goes (MAP S2).
#[test]
fn a_toolchain_change_then_a_run_retires_the_old_dev_generation() {
    let root = scratch("toolchain");
    let work = root.join("app/target/rawr/runner");
    let old = generation(&root, "commit-old", "dev");
    record(&old, &work);
    let new = generation(&root, "commit-new", "dev");
    record(&new, &work);
    super::retire(&new, &work);
    let left = new.siblings();
    assert_eq!(left.len(), 1, "{left:?}");
    assert_eq!(left[0], new);
    fs::remove_dir_all(root).unwrap();
}

/// A test builds with another profile than a run: its record supersedes
/// none of the run's, and both generations stay.
#[test]
fn a_run_then_a_test_keeps_both_generations() {
    let root = scratch("profiles");
    let work = root.join("app/target/rawr/runner");
    let run = generation(&root, "commit", "dev");
    record(&run, &work);
    let test = generation(&root, "commit", "test");
    record(&test, &work);
    super::retire(&test, &work);
    assert_eq!(test.siblings().len(), 2);
    fs::remove_dir_all(root).unwrap();
}

/// A generation another project still names stays, one whose only
/// workspace is gone goes, and one a build holds stays, with no wait.
/// `rawr cache clean` reaches them the same way.
#[test]
fn a_generation_goes_only_when_no_live_record_names_it_and_nothing_holds_it() {
    let root = scratch("named");
    let (first, second) = (
        root.join("first/target/rawr/runner"),
        root.join("second/target/rawr/runner"),
    );
    let shared = generation(&root, "commit-a", "dev");
    record(&shared, &first);
    record(&shared, &second);
    let current = generation(&root, "commit-b", "dev");
    record(&current, &first);
    super::retire(&current, &first);
    assert_eq!(current.siblings().len(), 2, "the second project names it");

    let gone = generation(&root, "commit-c", "release");
    let workspace = root.join("gone/target/rawr/runner");
    record(&gone, &workspace);
    fs::remove_dir_all(root.join("gone")).unwrap();
    let held = generation(&root, "commit-d", "release");
    let lock = super::lock(&held, &root.join("holder")).unwrap();
    super::clean(&root);
    let left = current.siblings();
    assert_eq!(left.len(), 3, "{left:?}");
    assert!(!left.contains(&gone) && left.contains(&held));
    drop(lock);
    super::clean(&root);
    assert_eq!(
        current.siblings().len(),
        2,
        "a free one with no record goes"
    );
    fs::remove_dir_all(root).unwrap();
}

/// A build that finds the generation held waits for it, saying so in
/// rawr's words with the env build directory, the holder's process and
/// its project. Once the holder retired the directory, the waiter holds a
/// new one at the same path.
#[test]
fn a_wait_names_the_env_build_directory_and_its_holder() {
    let root = scratch("wait");
    let build = generation(&root, "commit", "dev");
    let held = super::lock(&build, &root.join("first")).unwrap();
    let (said, message) = std::sync::mpsc::channel();
    let waiting = build.clone();
    let project = root.join("second");
    let waiter = std::thread::spawn(move || {
        let lock = super::lock_saying(&waiting, &project, |line| {
            said.send(line.to_owned()).unwrap();
        })
        .unwrap();
        assert!(waiting.as_path().join(super::LOCK).is_file());
        drop(lock);
    });
    let message = message.recv().unwrap();
    assert_eq!(
        message,
        format!(
            "    Waiting for rawr's env build directory {}, used by process {} for {}",
            build.as_path().display(),
            std::process::id(),
            root.join("first").display()
        )
    );
    fs::remove_dir_all(build.as_path()).unwrap();
    drop(held);
    waiter.join().unwrap();
    fs::remove_dir_all(root).unwrap();
}
