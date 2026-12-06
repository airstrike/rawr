use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::Directory;

fn write(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A project `app` at `root` that depends on `itoa` from the registry
/// and on its own path package `model`, whose function is `call`.
fn project(root: &Path, call: &str) {
    write(
        &root.join("Cargo.toml"),
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
         [dependencies]\nitoa = \"1\"\nmodel = { path = \"model\" }\n",
    );
    write(&root.join("src/main.rs"), "fn main() {}\n");
    write(
        &root.join("model/Cargo.toml"),
        "[package]\nname = \"model\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    );
    write(
        &root.join("model/src/lib.rs"),
        &format!("pub fn {call}() {{}}\n"),
    );
}

/// The context of a runner build of `project`, with a Cargo home of its
/// own under `root` so rawr's home is never the user's.
fn context(root: &Path, project: &Path) -> crate::context::Context {
    let cargo_home = root.join("cargo-home");
    fs::create_dir_all(&cargo_home).unwrap();
    crate::context::Context::capture(
        project,
        crate::cargo::config::Environment::from_pairs([(
            "CARGO_HOME",
            cargo_home.to_str().unwrap(),
        )])
        .unwrap(),
        crate::cargo::toolchain::HOST,
        &crate::cargo::Limits::standard(),
    )
    .unwrap()
}

/// What one runner build of `project` in `directory` did: the registry
/// units Cargo compiled, and the runner's and `model`'s units.
struct Built {
    compiled_registry: usize,
    runner: Vec<String>,
    model: Vec<String>,
}

/// Build `project`'s runner as a runner build places it in `directory`:
/// the runner versioned and its path package placed by its key, calling
/// `call` on it, under the directory's lock, then record and retire as a
/// runner build does.
fn build(directory: &Directory, context: &crate::context::Context, call: &str) -> Built {
    let project = context.project();
    let runner = context.rawr().join("runner");
    let keyed = directory.keyed(context);
    let key = keyed.as_deref().and_then(crate::runner::mirror::key_of);
    let version = keyed
        .as_deref()
        .map_or_else(|| "0.0.0".to_owned(), super::runner_version);
    let manifest = format!(
        "[workspace]\n\n[package]\nname = \"rawr-generated-runner\"\n\
         version = \"{version}\"\nedition = \"2021\"\n\n[dependencies]\n\
         itoa = \"1\"\nmodel = {{ path = \"{}\" }}\n",
        project.join("model").display()
    );
    let mirrored = crate::runner::mirror::mirror(project, &runner, key.as_deref(), &manifest);
    write(&runner.join("Cargo.toml"), &mirrored);
    write(
        &runner.join("src/main.rs"),
        &format!("fn main() {{ model::{call}(); }}\n"),
    );
    if let Ok(lock) = fs::read(project.join("Cargo.lock")) {
        fs::write(runner.join("Cargo.lock"), lock).unwrap();
    }
    let build = crate::deps::directory(directory.path()).unwrap();
    let held = directory.lock(context).unwrap();
    let before = crate::deps::project::Before::take(&build);
    let output = Command::new("cargo")
        .args([
            "build",
            "--offline",
            "--message-format=json",
            "--manifest-path",
        ])
        .arg(runner.join("Cargo.toml"))
        .arg("--config")
        .arg(format!("build.build-dir={:?}", build.display().to_string()))
        .arg("--target-dir")
        .arg(runner.join("target"))
        .current_dir(project)
        .env_remove("CARGO_TARGET_DIR")
        .env_remove("CARGO_BUILD_TARGET_DIR")
        .env_remove("CARGO_BUILD_BUILD_DIR")
        .env_remove("RUSTFLAGS")
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let messages = crate::cargo::messages::Messages::parse(&output.stdout);
    crate::deps::project::prune(
        &build,
        &messages,
        &before,
        &runner,
        match directory {
            Directory::Env(_) => crate::deps::project::Holder::Env,
            Directory::Project(_) => crate::deps::project::Holder::Project,
        },
    );
    if let Directory::Env(env) = directory {
        crate::deps::generations::retire(env, &runner);
    }
    drop(held);
    let mut built = Built {
        compiled_registry: 0,
        runner: Vec::new(),
        model: Vec::new(),
    };
    for line in output.stdout.split(|byte| *byte == b'\n') {
        let Ok(message) = serde_json::from_slice::<serde_json::Value>(line) else {
            continue;
        };
        if message["reason"] != "compiler-artifact" {
            continue;
        }
        let package = message["package_id"].as_str().unwrap_or_default();
        let files = message["filenames"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|file| file.as_str().map(str::to_owned));
        if package.starts_with("registry+") && message["fresh"] == false {
            built.compiled_registry += 1;
        } else if package.contains("#rawr-generated-runner@") {
            built.runner.extend(files);
        } else if package.contains("model") {
            built.model.extend(files);
        }
    }
    built
}

fn scratch(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "rawr-runner-directory-{name}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::canonicalize(root).unwrap()
}

/// Two projects named alike, each with its own `model`, build their
/// runners in one generation of the global env. The second, on the
/// first's lock, compiles no registry unit; each builds its own runner
/// and `model`, the second's older on disk than the first's build, so a
/// shared unit would have been taken as fresh (D1153.3, D699.2(a)).
#[test]
fn a_second_project_reuses_the_registry_units_and_keeps_its_own_packages() {
    let root = scratch("env");
    let (first, second) = (root.join("first"), root.join("second"));
    project(&first, "old");
    let lock = Command::new("cargo")
        .args(["generate-lockfile", "--offline", "--manifest-path"])
        .arg(first.join("Cargo.toml"))
        .status()
        .unwrap();
    assert!(lock.success());
    project(&second, "new");
    fs::copy(first.join("Cargo.lock"), second.join("Cargo.lock")).unwrap();
    let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(86_400);
    fs::File::options()
        .write(true)
        .open(second.join("model/src/lib.rs"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    // A rustc of this test's own, so its generation is no other test's.
    let version = format!("rustc test {}", root.display());
    let directory =
        |context: &crate::context::Context| Directory::new(context, Some(&version), &[]);
    let (first, second) = (context(&root, &first), context(&root, &second));
    let (first_directory, second_directory) = (directory(&first), directory(&second));
    assert!(matches!(first_directory, Directory::Env(_)));
    assert_eq!(first_directory.path(), second_directory.path());

    let one = build(&first_directory, &first, "old");
    let two = build(&second_directory, &second, "new");
    assert!(one.compiled_registry > 0, "the first compiles `itoa`");
    assert_eq!(two.compiled_registry, 0, "the second reuses it");
    assert!(!one.runner.is_empty() && !two.runner.is_empty());
    assert!(one.runner.iter().all(|file| !two.runner.contains(file)));
    assert!(!one.model.is_empty() && !two.model.is_empty());
    assert!(one.model.iter().all(|file| !two.model.contains(file)));
    let records = fs::read_dir(first_directory.path().join("rawr-units"))
        .unwrap()
        .count();
    assert_eq!(records, 2, "each project's record names the generation");
    let _ = fs::remove_dir_all(&root);
}

/// A project with a `.renv` folder builds its runner in the `.renv`'s
/// generation, never the global env's, and records and retires there as
/// the global env does (D1153.4).
#[test]
fn a_renv_builds_in_its_own_generation() {
    let root = scratch("renv");
    let local = root.join("local");
    project(&local, "old");
    rawr_location::env::Env::create_local(&local).unwrap();
    let context = context(&root, &local);
    let version = format!("rustc test {}", root.display());
    let directory = Directory::new(&context, Some(&version), &[]);
    let Directory::Env(generation) = &directory else {
        panic!("a `.renv` builds in its own generation");
    };
    assert_eq!(
        generation.as_path().parent(),
        Some(local.join(".renv/build").as_path())
    );
    let built = build(&directory, &context, "old");
    assert!(built.compiled_registry > 0);
    let records = fs::read_dir(directory.path().join("rawr-units"))
        .unwrap()
        .count();
    assert_eq!(records, 1);
    let home = rawr_location::env::home_in(context.cargo_home());
    assert!(
        !home.join("envs/global/build").exists(),
        "the global env is untouched"
    );
    let _ = fs::remove_dir_all(&root);
}

/// A project whose Cargo output a variable places builds in its own build
/// directory, as `cargo build` does, and holds the project's own lock
/// (D1153.4).
#[test]
fn a_placed_env_builds_in_its_own_directory() {
    let root = scratch("placed");
    let local = root.join("local");
    project(&local, "old");
    let cargo_home = root.join("cargo-home");
    fs::create_dir_all(&cargo_home).unwrap();
    let target = root.join("elsewhere");
    let context = crate::context::Context::capture(
        &local,
        crate::cargo::config::Environment::from_pairs([
            ("CARGO_HOME", cargo_home.to_str().unwrap()),
            ("CARGO_TARGET_DIR", target.to_str().unwrap()),
        ])
        .unwrap(),
        crate::cargo::toolchain::HOST,
        &crate::cargo::Limits::standard(),
    )
    .unwrap();
    let directory = Directory::new(&context, Some("rustc test"), &[]);
    assert!(matches!(directory, Directory::Project(_)));
    assert_eq!(directory.path(), target);
    drop(directory.lock(&context).unwrap());
    assert!(context.rawr().join("build.lock").is_file());
    let _ = fs::remove_dir_all(&root);
}
