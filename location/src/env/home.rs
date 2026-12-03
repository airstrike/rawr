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
/// otherwise `<cargo_home>/rawr`. A relative `$RAWR_HOME` is taken against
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
        None => cargo_home.join("rawr"),
    }
}
