//! The units one Cargo build named, read from its JSON messages.
//!
//! In the pinned Cargo's build-dir layout every file of a unit lies in the
//! unit's own `build/<package>/<hash>/` (`out/libserde.rlib`, `fingerprint`,
//! `out` of a build script's run), so a unit is its hash. A message that
//! names only an uplifted copy (a binary, which Cargo copies out of the
//! unit's `out`) is matched to the unit's file of its name and bytes.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::runner::workspace::member;

/// The units a build named, by hash.
#[derive(Default)]
pub(crate) struct Named {
    units: BTreeMap<String, Unit>,
}

/// One unit a build named.
pub(crate) struct Unit {
    /// Its crate, as its package's name with dashes as underscores.
    krate: String,
    /// Whether this build compiled it.
    rebuilt: bool,
    /// Whether its package is one rawr generates: the runner's, a member's,
    /// or one whose manifest lies in rawr's own directory. A project's path
    /// package reached through one of the runner's links is not (#1777).
    generated: bool,
    /// Whether it is a crate rustc compiles, with an incremental directory
    /// of its crate's name: not a build script or its run.
    crate_target: bool,
}

impl Named {
    /// The units `messages` name, whose hashed files lie in `profiles`.
    /// `rawr` is the directory rawr generates packages under, if any.
    pub(crate) fn read(
        messages: &crate::cargo::messages::Messages<'_>,
        profiles: &[PathBuf],
        rawr: Option<&Path>,
    ) -> Self {
        let mut named = Self::default();
        let mut hashed = None;
        let rawr = rawr.map(super::Generated::new);
        for message in messages.iter() {
            let generated = message
                .package_id()
                .and_then(super::package_name)
                .is_some_and(member::is_runner_package)
                || message
                    .manifest_path()
                    .zip(rawr.as_ref())
                    .is_some_and(|(manifest, rawr)| rawr.holds(Path::new(manifest)));
            let crate_target = message.reason() == Some("compiler-artifact")
                && message.target_kind() != Some("custom-build");
            let rebuilt = message.fresh() == Some(false);
            for path in message.paths() {
                let hashed = &mut hashed;
                let Some((krate, hash)) = unit_of(Path::new(path), move || {
                    hashed.get_or_insert_with(|| listing(profiles)).as_slice()
                }) else {
                    continue;
                };
                let unit = named.units.entry(hash).or_insert(Unit {
                    krate,
                    rebuilt: false,
                    generated: false,
                    crate_target: false,
                });
                unit.crate_target |= crate_target;
                unit.rebuilt |= rebuilt;
                unit.generated |= generated;
            }
        }
        named
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.units.is_empty()
    }

    /// Each unit's hash and what the build said of it.
    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Unit)> {
        self.units.iter().map(|(hash, unit)| (hash.as_str(), unit))
    }

    /// The hashes, in order.
    pub(crate) fn hashes(&self) -> impl Iterator<Item = &str> {
        self.units.keys().map(String::as_str)
    }
}

impl Unit {
    pub(crate) fn krate(&self) -> &str {
        &self.krate
    }

    pub(crate) const fn rebuilt(&self) -> bool {
        self.rebuilt
    }

    pub(crate) const fn generated(&self) -> bool {
        self.generated
    }

    pub(crate) const fn crate_target(&self) -> bool {
        self.crate_target
    }
}

/// The unit `path` belongs to: the unit whose directory holds it, or, for
/// an uplifted copy, the unit in `listing` whose output has its name and
/// bytes.
fn unit_of<'listing>(
    path: &Path,
    listing: impl FnOnce() -> &'listing [Output],
) -> Option<(String, String)> {
    if let Some(unit) = super::Unit::of(path) {
        return Some(unit);
    }
    let name = path.file_name()?.to_str()?.replace('-', "_");
    let length = fs::metadata(path).ok()?.len();
    // Of one name and length there is almost always one; only then do the
    // bytes need comparing.
    let mut alike = Vec::new();
    for output in listing() {
        let Some(file) = output.path.file_name().and_then(|file| file.to_str()) else {
            continue;
        };
        if unhashed(file, &output.hash) == name
            && fs::metadata(&output.path).is_ok_and(|original| original.len() == length)
        {
            alike.push(output);
        }
    }
    if alike.len() > 1 {
        let bytes = fs::read(path).ok()?;
        alike.retain(|output| fs::read(&output.path).is_ok_and(|other| other == bytes));
    }
    let [output] = <[_; 1]>::try_from(alike).ok()?;
    Some((output.krate.clone(), output.hash.clone()))
}

/// A file in a unit's `out`, with its unit.
struct Output {
    path: PathBuf,
    krate: String,
    hash: String,
}

/// The files in each profile's units' `out`.
fn listing(profiles: &[PathBuf]) -> Vec<Output> {
    let mut files = Vec::new();
    for profile in profiles {
        for unit in super::Unit::all(profile) {
            files.extend(unit.outputs().into_iter().map(|path| Output {
                path,
                krate: unit.krate.clone(),
                hash: unit.hash.clone(),
            }));
        }
    }
    files
}

/// `file` with any `-<hash>` taken out and dashes as underscores, as Cargo
/// names the uplifted copy.
fn unhashed(file: &str, hash: &str) -> String {
    file.replacen(&format!("-{hash}"), "", 1).replace('-', "_")
}

#[cfg(test)]
mod tests {
    use std::fs;

    #[test]
    fn a_build_names_its_units_by_hash_and_an_uplifted_copy_by_its_original() {
        let project = crate::store::TestProject::new("rawr-deps-named");
        let profile = project.path().join("build/debug");
        let hash = |digit: char| std::iter::repeat_n(digit, 16).collect::<String>();
        let out = |package: &str, digit: char| {
            let out = profile.join(format!("build/{package}/{}/out", hash(digit)));
            fs::create_dir_all(&out).unwrap();
            out
        };
        let rlib = out("serde", 'a').join("libserde.rlib");
        fs::write(&rlib, b"rlib").unwrap();
        let binary = out("rawr-generated-runner", 'b').join("rawr_generated_runner");
        fs::write(&binary, b"runner").unwrap();
        fs::write(
            out("rawr-generated-runner", 'c').join("rawr_generated_runner"),
            b"older",
        )
        .unwrap();
        let artifacts = project.path().join("artifacts");
        fs::create_dir_all(&artifacts).unwrap();
        let copy = artifacts.join("rawr-generated-runner");
        fs::write(&copy, b"runner").unwrap();
        let run = profile.join(format!("build/serde/{}/out", hash('d')));
        let messages = [
            format!(
                r#"{{"reason":"compiler-artifact","package_id":"registry+https://x#serde@1.0.0","fresh":true,"filenames":["{}"]}}"#,
                rlib.display()
            ),
            format!(
                r#"{{"reason":"compiler-artifact","package_id":"path+file:///r#rawr-generated-runner@0.0.0","fresh":false,"filenames":["{}"],"executable":"{}"}}"#,
                copy.display(),
                copy.display()
            ),
            format!(
                r#"{{"reason":"build-script-executed","package_id":"registry+https://x#serde@1.0.0","out_dir":"{}"}}"#,
                run.display()
            ),
        ]
        .join("\n");
        let messages = crate::cargo::messages::Messages::parse(messages.as_bytes());
        let named = super::Named::read(&messages, &[profile], None);
        let units: Vec<(&str, &str, bool, bool)> = named
            .iter()
            .map(|(hash, unit)| (hash, unit.krate(), unit.rebuilt(), unit.generated()))
            .collect();
        assert_eq!(
            units,
            [
                (hash('a').as_str(), "serde", false, false),
                (hash('b').as_str(), "rawr_generated_runner", true, true),
                (hash('d').as_str(), "serde", false, false),
            ]
        );
    }
}
