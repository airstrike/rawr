//! Keys that tell a project's path packages apart in a build directory
//! several projects share (D1160.2, #1984, #2423).
//!
//! Cargo hashes a path package's units by its name, its version and its
//! path under its workspace root, so two projects whose root packages share
//! a name and a version would read each other's units as their own. A
//! profile override of each path package, keyed by its manifest's path,
//! sets one setting Cargo hashes and a check never reads: `codegen-units`
//! (D459.8). Registry and git packages keep Cargo's own hashes, so every
//! project shares them.

/// Cargo's `--config` assignments that key each path package of the
/// resolve `metadata` (`cargo metadata --format-version 1`) by its
/// manifest's path, in the `dev` profile and those that inherit it. None
/// when `metadata` is no metadata.
#[must_use]
pub fn configs(metadata: &[u8]) -> Vec<String> {
    let Ok(metadata) = serde_json::from_slice::<serde_json::Value>(metadata) else {
        return Vec::new();
    };
    let packages = metadata["packages"].as_array().into_iter().flatten();
    packages
        .filter(|package| package["source"].is_null())
        .filter_map(|package| {
            let name = package["name"].as_str()?;
            let version = package["version"].as_str()?;
            let manifest = package["manifest_path"].as_str()?;
            Some(format!(
                "profile.dev.package.\"{name}@{version}\".codegen-units={}",
                key(manifest)
            ))
        })
        .collect()
}

/// The key of the package whose manifest is at `manifest`: a `codegen-units`
/// Cargo accepts, 2 or more, so it never reads as one unit's default.
fn key(manifest: &str) -> u32 {
    let digest = crate::fnv(manifest.as_bytes());
    u32::try_from(digest >> 32).unwrap_or(u32::MAX).max(2)
}

#[cfg(test)]
mod tests {
    /// Each path package is keyed by its manifest, the same in every run,
    /// and a registry package is left to Cargo's own hash.
    #[test]
    fn each_path_package_is_keyed_by_its_manifest_and_a_registry_package_is_not() {
        let metadata = |path: &str| {
            serde_json::json!({"packages": [
                {"name": "app", "version": "0.1.0", "source": null, "manifest_path": path},
                {"name": "libc", "version": "0.2.183", "manifest_path": "/registry/libc/Cargo.toml",
                 "source": "registry+https://github.com/rust-lang/crates.io-index"}
            ]})
            .to_string()
        };
        let first = super::configs(metadata("/a/app/Cargo.toml").as_bytes());
        assert_eq!(first.len(), 1, "{first:?}");
        assert!(
            first[0].starts_with("profile.dev.package.\"app@0.1.0\".codegen-units="),
            "{first:?}"
        );
        assert_eq!(
            first,
            super::configs(metadata("/a/app/Cargo.toml").as_bytes())
        );
        assert_ne!(
            first,
            super::configs(metadata("/b/app/Cargo.toml").as_bytes())
        );
        assert!(super::configs(b"not json").is_empty());
    }
}
