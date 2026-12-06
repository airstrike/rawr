//! The configuration options rustc sets for a target: what `rustc --print
//! cfg` prints for the target and profile Cargo builds a unit with
//! (`target_os = ".."`, `unix`, `debug_assertions`, ..). Rawr keeps no
//! table of them; the package tier asks rustc (`project::cargo`).

use std::sync::Arc;

/// One target's options, as `rustc --print cfg` prints them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Target {
    /// Each option's line, sorted: `unix`, or `target_os="macos"`.
    options: Arc<[Box<str>]>,
}

impl Target {
    /// The options written as rustc prints them, one to a line: `name` or
    /// `name="value"`.
    pub fn of_lines<'a>(lines: impl IntoIterator<Item = &'a str>) -> Self {
        let mut options = lines
            .into_iter()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(Box::from)
            .collect::<Vec<_>>();
        options.sort_unstable();
        options.dedup();
        Self {
            options: options.into(),
        }
    }

    /// Whether the option `name`, with `value` when it has one, is set:
    /// `cfg(unix)` or `cfg(target_os = "macos")`.
    #[must_use]
    pub fn holds(&self, name: &str, value: Option<&str>) -> bool {
        let line = match value {
            Some(value) => format!("{name}=\"{value}\""),
            None => name.to_owned(),
        };
        self.options
            .binary_search_by(|set| (**set).cmp(line.as_str()))
            .is_ok()
    }

    /// The options as rustc prints them, sorted.
    pub fn lines(&self) -> impl Iterator<Item = &str> {
        self.options.iter().map(AsRef::as_ref)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_hold_by_name_and_value_as_rustc_prints_them() {
        let target = Target::of_lines(["unix", "target_os=\"macos\"", "debug_assertions", ""]);
        assert!(target.holds("unix", None) && target.holds("target_os", Some("macos")));
        assert!(!target.holds("target_os", None) && !target.holds("windows", None));
        assert!(!target.holds("target_os", Some("linux")));
        assert_eq!(
            target.lines().collect::<Vec<_>>(),
            ["debug_assertions", "target_os=\"macos\"", "unix"]
        );
    }
}
