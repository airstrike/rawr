use std::fmt;
use std::path::Path;
use std::str::FromStr;

/// A Rust release, as a package's `rust-version` names one and as
/// `rustc --version` reports the toolchain's. A nightly or beta counts as
/// its release, as Cargo counts it.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct RustVersion {
    major: u64,
    minor: u64,
    patch: u64,
}

/// A `rust-version` that is not one.
#[derive(Debug, thiserror::Error)]
#[error("`{0}` is not a Rust version")]
pub struct Malformed(Box<str>);

impl FromStr for RustVersion {
    type Err = Malformed;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let release = text.split(['-', '+']).next().unwrap_or(text);
        let mut parts = release.split('.').map(str::parse::<u64>);
        let malformed = || Malformed(text.into());
        let major = parts.next().and_then(Result::ok).ok_or_else(malformed)?;
        let minor = match parts.next() {
            Some(minor) => minor.map_err(|_| malformed())?,
            None => 0,
        };
        let patch = match parts.next() {
            Some(patch) => patch.map_err(|_| malformed())?,
            None => 0,
        };
        if parts.next().is_some() {
            return Err(malformed());
        }
        Ok(Self {
            major,
            minor,
            patch,
        })
    }
}

impl fmt::Display for RustVersion {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}

impl RustVersion {
    /// The release of the toolchain rustc runs in `directory`, where rustup
    /// picks it: `$RUSTC` when set, else `rustc`. `None` when rustc can't
    /// be asked.
    #[must_use]
    pub fn of(directory: &Path) -> Option<Self> {
        let rustc = std::env::var_os("RUSTC")
            .filter(|rustc| !rustc.is_empty())
            .unwrap_or_else(|| "rustc".into());
        let output = std::process::Command::new(rustc)
            .arg("--version")
            .current_dir(directory)
            .stdin(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|output| output.status.success())?;
        String::from_utf8_lossy(&output.stdout)
            .split_whitespace()
            .nth(1)?
            .parse()
            .ok()
    }
}

#[cfg(test)]
mod tests {
    use super::RustVersion;

    #[test]
    fn a_nightly_counts_as_its_release_and_a_short_version_as_its_zeros() {
        let nightly: RustVersion = "1.99.0-nightly".parse().unwrap();
        let short: RustVersion = "1.99".parse().unwrap();
        assert_eq!(nightly, short);
        assert!("1.100".parse::<RustVersion>().unwrap() > nightly);
        assert!("1.x".parse::<RustVersion>().is_err());
    }
}
