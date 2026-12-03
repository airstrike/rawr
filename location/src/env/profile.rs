use std::fs;
use std::path::Path;

use toml_edit::DocumentMut;

/// What a Cargo profile sets that changes what a crate's source means:
/// its `debug-assertions`, `overflow-checks` and panic strategy, which
/// `cfg(debug_assertions)`, `cfg(overflow_checks)` and `cfg(panic = ...)`
/// read (D1153.7).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Profile {
    debug_assertions: bool,
    overflow_checks: bool,
    panic: Box<str>,
}

impl Profile {
    /// The profile `name` as Cargo builds `project` with it: each setting
    /// from `CARGO_PROFILE_<NAME>_<SETTING>`, else the Cargo config files,
    /// else the workspace root's manifest, else the profile it inherits,
    /// else Cargo's default for `dev` or `release`.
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
        let setting = |profile: &str, key: &str| -> Option<String> {
            let variable = format!(
                "CARGO_PROFILE_{}_{}",
                profile.to_uppercase().replace('-', "_"),
                key.to_uppercase().replace('-', "_")
            );
            if let Some(value) = environment(&variable) {
                return Some(value.to_owned());
            }
            documents.iter().find_map(|document| {
                let value = document.get("profile")?.get(profile)?.get(key)?;
                value
                    .as_str()
                    .map(str::to_owned)
                    .or_else(|| value.as_bool().map(|value| value.to_string()))
            })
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
        Self {
            debug_assertions: flag("debug-assertions"),
            overflow_checks: flag("overflow-checks"),
            panic: first("panic").unwrap_or_else(|| "unwind".to_owned()).into(),
        }
    }

    /// The rustc flags that set what the profile sets.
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
}
