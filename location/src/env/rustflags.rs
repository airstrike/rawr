use std::fs;
use std::path::{Path, PathBuf};

use toml_edit::{DocumentMut, Item};

/// The rustflags Cargo passes rustc for `project`'s units built for
/// `target`, whose cfgs without flags are `cfgs` (`rustc --print cfg`), as
/// Cargo chooses them: `CARGO_ENCODED_RUSTFLAGS`, else `RUSTFLAGS`, else
/// every matching `target.<triple>.rustflags` and `target.<cfg>.rustflags`
/// with `CARGO_TARGET_<TRIPLE>_RUSTFLAGS`, else `build.rustflags` with
/// `CARGO_BUILD_RUSTFLAGS`. The first source that names any flag wins.
pub fn rustflags<'a>(
    project: &Path,
    environment: impl Fn(&str) -> Option<&'a str>,
    cargo_home: Option<&Path>,
    target: &str,
    cfgs: &[&str],
) -> Vec<String> {
    if let Some(encoded) = environment("CARGO_ENCODED_RUSTFLAGS").filter(|flags| !flags.is_empty())
    {
        return encoded.split('\x1f').map(str::to_owned).collect();
    }
    if let Some(flags) = environment("RUSTFLAGS").filter(|flags| !flags.trim().is_empty()) {
        return split(flags);
    }
    let documents = configs(project, cargo_home);
    let mut targeted = Vec::new();
    for document in &documents {
        let Some(targets) = document.get("target").and_then(Item::as_table_like) else {
            continue;
        };
        for (key, table) in targets.iter() {
            if key == target || cfg_matches(key, cfgs) {
                targeted.extend(flags(table.get("rustflags")));
            }
        }
    }
    let variable = format!(
        "CARGO_TARGET_{}_RUSTFLAGS",
        target.to_uppercase().replace(['-', '.'], "_")
    );
    targeted.extend(environment(&variable).map(split).unwrap_or_default());
    if !targeted.is_empty() {
        return targeted;
    }
    let mut built: Vec<String> = documents
        .iter()
        .flat_map(|document| {
            flags(
                document
                    .get("build")
                    .and_then(|build| build.get("rustflags")),
            )
        })
        .collect();
    built.extend(
        environment("CARGO_BUILD_RUSTFLAGS")
            .map(split)
            .unwrap_or_default(),
    );
    built
}

/// The Cargo config documents Cargo reads for `project`, the least
/// specific first: `$CARGO_HOME`'s, then each `.cargo` from the root down.
pub(super) fn configs(project: &Path, cargo_home: Option<&Path>) -> Vec<DocumentMut> {
    let mut directories: Vec<PathBuf> = project
        .ancestors()
        .map(|directory| directory.join(".cargo"))
        .collect();
    directories.extend(cargo_home.map(Path::to_path_buf));
    directories.dedup();
    directories
        .iter()
        .rev()
        .filter_map(|directory| {
            ["config.toml", "config"].into_iter().find_map(|name| {
                fs::read_to_string(directory.join(name))
                    .ok()?
                    .parse::<DocumentMut>()
                    .ok()
            })
        })
        .collect()
}

/// A config's flags: an array of strings, or a string split on spaces.
fn flags(item: Option<&Item>) -> Vec<String> {
    let Some(value) = item.and_then(Item::as_value) else {
        return Vec::new();
    };
    if let Some(text) = value.as_str() {
        return split(text);
    }
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|flag| flag.as_str().map(str::to_owned))
        .collect()
}

fn split(flags: &str) -> Vec<String> {
    flags.split_whitespace().map(str::to_owned).collect()
}

/// Whether the config key `key`, a `cfg(...)` expression, holds for a
/// target whose cfgs are `cfgs`, each `name` or `name="value"`.
fn cfg_matches(key: &str, cfgs: &[&str]) -> bool {
    let Some(expression) = key
        .trim()
        .strip_prefix("cfg(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return false;
    };
    let mut parser = Predicate {
        text: expression.trim(),
    };
    parser
        .evaluate(cfgs)
        .is_some_and(|holds| holds && parser.text.trim().is_empty())
}

/// What is left of a `cfg(...)` predicate to read.
struct Predicate<'text> {
    text: &'text str,
}

impl<'text> Predicate<'text> {
    /// The next predicate's truth for `cfgs`. `None` when it doesn't parse.
    fn evaluate(&mut self, cfgs: &[&str]) -> Option<bool> {
        let name = self.word()?;
        self.skip_spaces();
        if let Some(rest) = self.text.strip_prefix('(') {
            self.text = rest;
            let mut values = Vec::new();
            loop {
                self.skip_spaces();
                if let Some(rest) = self.text.strip_prefix(')') {
                    self.text = rest;
                    break;
                }
                values.push(self.evaluate(cfgs)?);
                self.skip_spaces();
                if let Some(rest) = self.text.strip_prefix(',') {
                    self.text = rest;
                }
            }
            return match name {
                "all" => Some(values.iter().all(|value| *value)),
                "any" => Some(values.iter().any(|value| *value)),
                "not" if values.len() == 1 => Some(!values[0]),
                _ => None,
            };
        }
        if let Some(rest) = self.text.strip_prefix('=') {
            let rest = rest.trim_start().strip_prefix('"')?;
            let end = rest.find('"')?;
            let value = &rest[..end];
            self.text = &rest[end + 1..];
            let wanted = format!("{name}=\"{value}\"");
            return Some(cfgs.contains(&wanted.as_str()));
        }
        Some(cfgs.contains(&name))
    }

    fn word(&mut self) -> Option<&'text str> {
        self.skip_spaces();
        let end = self
            .text
            .find(|character: char| !(character.is_alphanumeric() || character == '_'))
            .unwrap_or(self.text.len());
        let (word, rest) = self.text.split_at(end);
        self.text = rest;
        (!word.is_empty()).then_some(word)
    }

    fn skip_spaces(&mut self) {
        self.text = self.text.trim_start();
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::{cfg_matches, rustflags};

    const CFGS: [&str; 3] = ["unix", "target_os=\"macos\"", "debug_assertions"];

    #[test]
    fn a_cfg_key_matches_as_cargo_matches_it() {
        assert!(cfg_matches("cfg(unix)", &CFGS));
        assert!(cfg_matches("cfg(all(unix, target_os = \"macos\"))", &CFGS));
        assert!(!cfg_matches("cfg(windows)", &CFGS));
        assert!(cfg_matches("cfg(not(windows))", &CFGS));
        assert!(!cfg_matches(
            "cfg(any(windows, target_os = \"linux\"))",
            &CFGS
        ));
        assert!(!cfg_matches("aarch64-apple-darwin", &CFGS));
    }

    #[test]
    fn the_first_source_that_names_a_flag_wins() {
        let root = std::env::temp_dir().join(format!("rawr-env-rustflags-{}", std::process::id()));
        drop(fs::remove_dir_all(&root));
        fs::create_dir_all(root.join(".cargo")).unwrap();
        fs::write(
            root.join(".cargo/config.toml"),
            "[build]\nrustflags = [\"--cfg\", \"built\"]\n\
             [target.'cfg(windows)']\nrustflags = \"--cfg windows_only\"\n",
        )
        .unwrap();
        let flags = |variables: &[(&str, &str)]| {
            rustflags(
                &root,
                |key| {
                    variables
                        .iter()
                        .find(|(name, _)| *name == key)
                        .map(|(_, value)| *value)
                },
                None,
                "aarch64-apple-darwin",
                &CFGS,
            )
        };
        assert_eq!(flags(&[]), ["--cfg", "built"]);
        assert_eq!(
            flags(&[("RUSTFLAGS", "--cfg from_env")]),
            ["--cfg", "from_env"]
        );
        assert_eq!(
            flags(&[
                ("CARGO_ENCODED_RUSTFLAGS", "--cfg\x1fencoded"),
                ("RUSTFLAGS", "-Cx")
            ]),
            ["--cfg", "encoded"]
        );
        fs::write(
            root.join(".cargo/config.toml"),
            "[build]\nrustflags = [\"--cfg\", \"built\"]\n\
             [target.'cfg(unix)']\nrustflags = \"--cfg unix_only\"\n",
        )
        .unwrap();
        assert_eq!(flags(&[]), ["--cfg", "unix_only"]);
    }
}
