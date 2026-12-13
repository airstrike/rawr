use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::{environment, Dependency};
use crate::cargo::{toolchain, Limits};
use crate::input::{Allocation, Usage};
use crate::Error;

static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Fixture(PathBuf);

impl Fixture {
    fn open() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rawr-dep-info-scan-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).expect("isolated dep-info directory");
        let path = fs::canonicalize(path).expect("canonical dep-info fixture root");
        fs::write(path.join("a.rs"), b"pub fn a() {}\n").expect("first source");
        fs::write(path.join("b file.rs"), b"pub fn b() {}\n").expect("escaped source");
        Self(path)
    }

    fn read(&self, text: &str, allocation: &mut Allocation) -> crate::Result<Dependency> {
        let path = self.0.join("target.d");
        fs::write(&path, text).expect("fixture dep-info");
        Dependency::read(
            toolchain::supported_cargo_commit(),
            &path,
            &self.0,
            allocation,
        )
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).expect("retire dep-info fixture");
    }
}

#[test]
fn legacy_reader_retains_canonical_sorted_sources_and_raw_environment() {
    let fixture = Fixture::open();
    let limits = Limits::standard();
    let dependency = fixture.read(
        "target: b\\ file.rs a.rs a.rs\n# env-dep:SET=a\\\nb\n# env-dep:EMPTY=\n# env-dep:UNSET\n",
        &mut Allocation::new(&limits),
    ).expect("the shared grammar feeds the existing source resolver");
    assert_eq!(
        dependency.sources.as_ref(),
        [
            fixture
                .0
                .join("a.rs")
                .canonicalize()
                .expect("first canonical source"),
            fixture
                .0
                .join("b file.rs")
                .canonicalize()
                .expect("second canonical source"),
        ]
    );
    assert_eq!(
        dependency.environment.as_ref(),
        [
            (Box::from("EMPTY"), Some(Box::from(""))),
            (Box::from("SET"), Some(Box::from("a\\"))),
            (Box::from("UNSET"), None),
        ]
    );
}

#[test]
fn reader_preserves_environment_and_path_failure_order() {
    let fixture = Fixture::open();
    let limits = Limits::standard();
    for (text, code, reason) in [
        (
            "missing rule\n# env-dep:\n\\\n",
            "malformed-dep-info",
            "trailing line escape",
        ),
        (
            "missing rule\n# env-dep:\n",
            "malformed-env-dep",
            "# env-dep:",
        ),
        (
            "missing rule\n# env-dep:K\n# env-dep:K\n",
            "duplicate-env-dep",
            "K",
        ),
    ] {
        let error = fixture
            .read(text, &mut Allocation::new(&limits))
            .err()
            .expect("the fixture rejects");
        assert!(
            matches!(error, Error::Input { code: actual, reason: actual_reason }
            if actual == code && actual_reason.as_ref() == reason)
        );
    }
    let error = fixture
        .read("target: missing.rs a\\", &mut Allocation::new(&limits))
        .err()
        .expect("source resolution fails at the preceding boundary");
    assert!(matches!(
        error,
        Error::Input {
            code: "missing-dep-info-source",
            ..
        }
    ));
}

#[test]
fn duplicate_environment_storage_spends_the_original_account_before_rejecting() {
    let limits = Limits::standard();
    let prior = Usage {
        items: 7,
        bytes: 23,
    };
    for record in ["# env-dep:K\n# env-dep:K\n", "# env-dep:K=\n# env-dep:K=\n"] {
        let mut allocation = Allocation::for_proof(prior, &limits);
        assert!(matches!(
            environment(record, &mut allocation),
            Err(Error::Input {
                code: "duplicate-env-dep",
                ..
            })
        ));
        assert_eq!(
            allocation.usage(),
            Usage {
                items: prior.items + if record.contains('=') { 6 } else { 4 },
                bytes: prior.bytes + 2,
            }
        );
    }
    let record = "# env-dep:K=V\n";
    let mut allocation = Allocation::for_proof(prior, &limits);
    environment(record, &mut allocation).expect("the environment is admitted");
    assert_eq!(
        allocation.usage(),
        Usage {
            items: prior.items + 4,
            bytes: prior.bytes + 2
        }
    );
    // Only a genuine failure latches, and the latch is terminal.
    allocation.refuse();
    assert!(matches!(
        environment(record, &mut allocation),
        Err(Error::InputAccountRefused)
    ));
}

/// The pinned Cargo's build-dir layout puts a build script's executable at
/// `build/<package>/<hash>/out/build_script_<stem>`, its file's stem as a
/// crate name, so a package with `build = "builder/gen-main.rs"` has
/// `build_script_gen_main`, whose dep-info is `build_script_gen_main.d`
/// beside it. A build script with any other name is no layout rawr knows.
#[test]
fn a_build_script_in_the_new_build_dir_layout_has_dep_info_beside_it() {
    let fixture = Fixture::open();
    let commit = toolchain::supported_cargo_commit();
    for name in [
        "build_script_build",
        "build_script_main",
        "build_script_gen_main",
    ] {
        let directory = fixture.0.join("build/proc-macro2/9d197b8dee132f19/out");
        fs::create_dir_all(&directory).expect("build script directory");
        let executable = directory.join(name);
        fs::write(&executable, b"").expect("build script executable");
        let path = super::build_script_path(commit, &executable)
            .expect("a build script's dep-info path")
            .expect("an executable build script has dep-info");
        assert_eq!(path, directory.join(format!("{name}.d")));
    }
    let dep_info = fixture
        .0
        .join("build/proc-macro2/9d197b8dee132f19/out/build_script_build.d");
    assert_eq!(
        super::build_script_path(commit, &dep_info).expect("a file with an extension"),
        None
    );
    for other in ["build-script-build", "build_script_", "script"] {
        let other = fixture.0.join("build/pkg/0123abcd/out").join(other);
        fs::create_dir_all(other.parent().expect("an output's directory"))
            .expect("other directory");
        fs::write(&other, b"").expect("other executable");
        assert!(super::build_script_path(commit, &other).is_err());
    }
}

/// A library's dep-info is its file's name without `lib` and its
/// extension, beside it: `out/libserde.rlib` has `out/serde.d`, and a
/// proc-macro's `out/libgen_code-6bc26b4f5f9c8003.dylib` has
/// `out/gen_code-6bc26b4f5f9c8003.d`.
#[test]
fn a_library_in_the_new_build_dir_layout_has_dep_info_beside_it() {
    let commit = toolchain::supported_cargo_commit();
    let out = PathBuf::from("/t/debug/build/serde/0123456789abcdef/out");
    for (library, dep_info) in [
        ("libserde.rlib", "serde.d"),
        ("libserde.rmeta", "serde.d"),
        (
            "libgen_code-6bc26b4f5f9c8003.dylib",
            "gen_code-6bc26b4f5f9c8003.d",
        ),
    ] {
        assert_eq!(
            super::rustc_path(commit, &out.join(library)).expect("a pinned Cargo"),
            Some(out.join(dep_info))
        );
    }
    assert_eq!(
        super::rustc_path(commit, &out.join("build_script_build")).expect("a pinned Cargo"),
        None
    );
}
