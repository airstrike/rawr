//! The env's installed set grows where a start succeeds: after the runner
//! is admitted, whether or not it was rebuilt, so a warm start grows it too
//! and a failing project adds nothing (D1153.2, D1153.10).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::{Command, Stdio};

use rawr_location::env;

/// Grow the installed set of the env of the project at `project`, in
/// Rawr's home `home`, from the project's lock. Best effort: a set that
/// can't grow leaves the program as it runs, and the next start tries
/// again.
pub(crate) fn grow(project: &Path, home: &Path) {
    let root = rawr_location::workspace_root(project);
    let lock = root.join("Cargo.lock");
    if !lock.is_file() {
        return;
    }
    let manifest = root.join("Cargo.toml");
    drop(env::Env::with_home(project, home).grow(&lock, |packages| {
        let declared = rust_versions(&manifest);
        for package in packages {
            let version = declared
                .get(&(package.name().to_owned(), package.version().to_owned()))
                .and_then(|version| version.parse().ok());
            package.set_rust_version(version);
        }
    }));
}

/// The `rust-version` each package of the workspace at `manifest` declares,
/// by its name and version, as `cargo metadata` reports it. Empty when
/// Cargo can't say.
fn rust_versions(manifest: &Path) -> BTreeMap<(String, String), String> {
    let output = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(["metadata", "--format-version", "1", "--offline", "--locked"])
        .arg("--manifest-path")
        .arg(manifest)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()
        .filter(|output| output.status.success());
    let Some(output) = output else {
        return BTreeMap::new();
    };
    let Ok(metadata) = serde_json::from_slice::<serde_json::Value>(&output.stdout) else {
        return BTreeMap::new();
    };
    let packages = metadata
        .get("packages")
        .and_then(serde_json::Value::as_array)
        .map_or(&[][..], Vec::as_slice);
    packages
        .iter()
        .filter_map(|package| {
            let field = |key: &str| package.get(key)?.as_str().map(str::to_owned);
            Some(((field("name")?, field("version")?), field("rust_version")?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rawr_location::env::Env;

    #[test]
    fn a_warm_locked_start_still_grows_the_set_once() {
        let root = std::env::temp_dir().join(format!("rawr-installed-grow-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        let project = root.join("app");
        fs::create_dir_all(&project).unwrap();
        fs::write(
            project.join("Cargo.toml"),
            "[package]\nname = \"app\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::write(
            project.join("Cargo.lock"),
            "version = 4\n\n[[package]]\nname = \"app\"\nversion = \"0.1.0\"\n\n\
             [[package]]\nname = \"itoa\"\nversion = \"1.0.18\"\n\
             source = \"registry+https://github.com/rust-lang/crates.io-index\"\n",
        )
        .unwrap();
        let home = root.join("home");
        super::grow(&project, &home);
        let installed = Env::global(&home).installed().unwrap();
        assert_eq!(installed.len(), 1);
        super::grow(&project, &home);
        assert_eq!(Env::global(&home).installed().unwrap(), installed);
    }
}
