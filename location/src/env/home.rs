use std::path::{Path, PathBuf};

/// The Cargo home: `$CARGO_HOME`, else `~/.cargo`, else `.cargo`.
#[must_use]
pub fn cargo_home() -> PathBuf {
    std::env::var_os("CARGO_HOME")
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cargo")))
        .unwrap_or_else(|| PathBuf::from(".cargo"))
}

/// Rawr's home: [`home_in`] the [`cargo_home`].
#[must_use]
pub fn home() -> PathBuf {
    home_in(&cargo_home())
}

/// Rawr's home for the Cargo home `cargo_home`: `$RAWR_HOME` when set,
/// otherwise `<cargo_home>/rawr`, or the test store when this is a test
/// process kept out of the real one ([`isolate_for_tests`]) and
/// `cargo_home` is the default. A relative `$RAWR_HOME` is taken against
/// the current directory, as Cargo takes a relative `CARGO_HOME`, so every
/// path derived from the home names one place whichever directory a command
/// handed it runs in (#2226).
#[must_use]
pub fn home_in(cargo_home: &Path) -> PathBuf {
    match std::env::var_os("RAWR_HOME").filter(|home| !home.is_empty()) {
        Some(home) => {
            let home = PathBuf::from(home);
            std::path::absolute(&home).unwrap_or(home)
        }
        None => match TEST_HOME.get() {
            Some(test) if is_default_cargo_home(cargo_home) => test.clone(),
            _ => cargo_home.join("rawr"),
        },
    }
}

/// A test process's stand-in for the real default home; fixture Cargo homes
/// keep their own.
static TEST_HOME: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

fn is_default_cargo_home(cargo_home: &Path) -> bool {
    let default = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".cargo")));
    default.is_some_and(|default| {
        std::fs::canonicalize(&default).unwrap_or(default)
            == std::fs::canonicalize(cargo_home).unwrap_or_else(|_| cargo_home.to_path_buf())
    })
}

/// Keep this test process out of the real store: the default Cargo home's
/// Rawr home becomes `<workspace>/target/test-store/rawr`, one store every
/// test process shares and reuses, as they would share the real one.
#[cfg(feature = "test-fixtures")]
pub fn isolate_for_tests() -> PathBuf {
    TEST_HOME
        .get_or_init(|| {
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .expect("rawr-location lives in the workspace")
                .join("target/test-store/rawr")
        })
        .clone()
}
