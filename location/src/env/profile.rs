use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use toml_edit::{DocumentMut, Item};

/// What a Cargo profile sets that changes what a crate's source means:
/// its `debug-assertions`, `overflow-checks` and panic strategy, which
/// `cfg(debug_assertions)`, `cfg(overflow_checks)` and `cfg(panic = ...)`
/// read (D1153.7), and the overrides of the first two for some packages
/// (`[profile.<name>.package.<package>]`), which set them for those crates
/// alone.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    debug_assertions: bool,
    overflow_checks: bool,
    panic: Box<str>,
    /// The overrides by package name, from `package.<name>`.
    named: BTreeMap<Box<str>, Overrides>,
    /// The override of every package that is not a workspace member, from
    /// `package."*"`.
    others: Overrides,
}

/// The settings a profile's override of some packages gives. Cargo refuses
/// `panic` there: a crate's panic strategy is its build's.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Overrides {
    debug_assertions: Option<bool>,
    overflow_checks: Option<bool>,
}

impl Overrides {
    fn is_empty(&self) -> bool {
        self.debug_assertions.is_none() && self.overflow_checks.is_none()
    }
}

/// The settings an override may give.
const OVERRIDDEN: [&str; 2] = ["debug-assertions", "overflow-checks"];

impl Profile {
    /// The profile `name` as Cargo builds `project` with it: each setting
    /// from `CARGO_PROFILE_<NAME>_<SETTING>`, else the Cargo config files,
    /// else the workspace root's manifest, else the profile it inherits,
    /// else Cargo's default for `dev` or `release`. Each package override
    /// comes from the config files, else the manifest, else the profile
    /// inherited, as Cargo merges a profile's tables over its parent's:
    /// Cargo reads no variable for one.
    pub fn new<'a>(
        project: &Path,
        environment: impl Fn(&str) -> Option<&'a str>,
        cargo_home: Option<&Path>,
        name: &str,
    ) -> Self {
        let mut documents = super::rustflags::configs(project, cargo_home);
        documents.reverse();
        let manifest = fs::read_to_string(crate::workspace_root(project).join("Cargo.toml"))
            .ok()
            .and_then(|text| text.parse::<DocumentMut>().ok());
        documents.extend(manifest);
        let value = |item: &Item| -> Option<String> {
            let value = item.as_value()?;
            value
                .as_str()
                .map(str::to_owned)
                .or_else(|| value.as_bool().map(|value| value.to_string()))
        };
        let setting = |profile: &str, key: &str| -> Option<String> {
            let variable = format!(
                "CARGO_PROFILE_{}_{}",
                profile.to_uppercase().replace('-', "_"),
                key.to_uppercase().replace('-', "_")
            );
            if let Some(value) = environment(&variable) {
                return Some(value.to_owned());
            }
            documents
                .iter()
                .find_map(|document| value(document.get("profile")?.get(profile)?.get(key)?))
        };
        let mut chain = vec![name.to_owned()];
        while let Some(parent) = chain
            .last()
            .and_then(|profile| setting(profile, "inherits"))
        {
            if chain.contains(&parent) {
                break;
            }
            chain.push(parent);
        }
        let release = chain
            .iter()
            .any(|profile| matches!(profile.as_str(), "release" | "bench"));
        let first = |key: &str| chain.iter().find_map(|profile| setting(profile, key));
        let flag = |key: &str| first(key).map_or(!release, |value| value == "true");
        // Each package an override names, with its tables, the nearest
        // profile's first and, within one, the config files' first.
        let mut tables: BTreeMap<String, Vec<&Item>> = BTreeMap::new();
        for profile in &chain {
            for document in &documents {
                let Some(packages) = document
                    .get("profile")
                    .and_then(|profiles| profiles.get(profile))
                    .and_then(|profile| profile.get("package"))
                    .and_then(Item::as_table_like)
                else {
                    continue;
                };
                for (package, table) in packages.iter() {
                    tables.entry(package.to_owned()).or_default().push(table);
                }
            }
        }
        let overrides = |tables: &[&Item]| {
            let [debug_assertions, overflow_checks] = OVERRIDDEN.map(|key| {
                tables
                    .iter()
                    .find_map(|table| value(table.get(key)?))
                    .map(|value| value == "true")
            });
            Overrides {
                debug_assertions,
                overflow_checks,
            }
        };
        let others = tables
            .remove("*")
            .map_or_else(Overrides::default, |tables| overrides(&tables));
        let named = tables
            .into_iter()
            .map(|(package, tables)| (package.into_boxed_str(), overrides(&tables)))
            .filter(|(_, overrides)| !overrides.is_empty())
            .collect();
        Self {
            debug_assertions: flag("debug-assertions"),
            overflow_checks: flag("overflow-checks"),
            panic: first("panic").unwrap_or_else(|| "unwind".to_owned()).into(),
            named,
            others,
        }
    }

    /// The profile the package `package` compiles with: its own override,
    /// else, when it is not a workspace `member`, the override of every
    /// such package, else this profile's settings, for each setting apart.
    #[must_use]
    pub fn package(&self, package: &str, member: bool) -> Self {
        let named = self.named.get(package);
        let others = (!member).then_some(&self.others);
        let pick = |field: fn(&Overrides) -> Option<bool>, base: bool| {
            named
                .and_then(field)
                .or_else(|| others.and_then(field))
                .unwrap_or(base)
        };
        Self {
            debug_assertions: pick(
                |overrides| overrides.debug_assertions,
                self.debug_assertions,
            ),
            overflow_checks: pick(|overrides| overrides.overflow_checks, self.overflow_checks),
            panic: self.panic.clone(),
            named: BTreeMap::new(),
            others: Overrides::default(),
        }
    }

    /// The rustc flags that set what the profile sets for a crate with no
    /// override of its own ([`Profile::package`] gives one's).
    #[must_use]
    pub fn flags(&self) -> [String; 6] {
        let switch = |on: bool| if on { "on" } else { "off" };
        [
            "-C".to_owned(),
            format!("debug-assertions={}", switch(self.debug_assertions)),
            "-C".to_owned(),
            format!("overflow-checks={}", switch(self.overflow_checks)),
            "-C".to_owned(),
            format!("panic={}", self.panic),
        ]
    }
}

impl Default for Profile {
    /// Cargo's `dev` profile.
    fn default() -> Self {
        Self {
            debug_assertions: true,
            overflow_checks: true,
            panic: "unwind".into(),
            named: BTreeMap::new(),
            others: Overrides::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::Profile;

    #[test]
    fn a_profile_setting_comes_from_the_variable_then_the_manifest_then_the_default() {
        let root = std::env::temp_dir().join(format!("rawr-env-profile-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\n\n\
             [profile.dev]\npanic = \"abort\"\n\n\
             [profile.fast]\ninherits = \"release\"\n",
        )
        .unwrap();
        let profile = |name: &str, variables: &[(&str, &str)]| {
            Profile::new(
                &root,
                |key| {
                    variables
                        .iter()
                        .find(|(name, _)| *name == key)
                        .map(|(_, value)| *value)
                },
                None,
                name,
            )
        };
        let dev = profile("dev", &[]);
        assert_eq!(dev.flags()[5], "panic=abort");
        assert_ne!(dev, Profile::default());
        let checked = profile("dev", &[("CARGO_PROFILE_DEV_DEBUG_ASSERTIONS", "false")]);
        assert_eq!(checked.flags()[1], "debug-assertions=off");
        assert_eq!(profile("fast", &[]).flags()[3], "overflow-checks=off");
    }

    /// `[profile.dev.package."*"]` turns overflow checks off for every
    /// package outside the workspace, and `[profile.dev.package.fast]`
    /// turns debug assertions off for `fast` alone, also through a profile
    /// that inherits `dev`'s tables (D1153.7).
    #[test]
    fn a_package_override_sets_its_crate_s_flags_alone() {
        let root =
            std::env::temp_dir().join(format!("rawr-env-profile-package-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        fs::create_dir_all(&root).unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"a\"\nversion = \"0.1.0\"\n\n\
             [profile.dev.package.\"*\"]\noverflow-checks = false\n\n\
             [profile.dev.package.fast]\ndebug-assertions = false\n\n\
             [profile.mine]\ninherits = \"dev\"\n",
        )
        .unwrap();
        let profile = |name: &str| Profile::new(&root, |_| None, None, name);
        for dev in [profile("dev"), profile("mine")] {
            let flags = |package: &str, member: bool| dev.package(package, member).flags();
            assert_eq!(flags("a", true), Profile::default().flags());
            let other = flags("serde", false);
            assert_eq!(
                [&*other[1], &*other[3]],
                ["debug-assertions=on", "overflow-checks=off"]
            );
            let fast = flags("fast", false);
            assert_eq!(
                [&*fast[1], &*fast[3]],
                ["debug-assertions=off", "overflow-checks=off"]
            );
            let member = flags("fast", true);
            assert_eq!(
                [&*member[1], &*member[3]],
                ["debug-assertions=off", "overflow-checks=on"]
            );
        }
        drop(fs::remove_dir_all(&root));
    }
}
