//! The path segment a crate reached only as a macro's `$crate` is, or as no
//! root re-exports it, is named by: `__rawr_crate_<name>__<version>_<id>`,
//! where `<id>` is rustc's stable crate id in 16 hex digits and `<version>`
//! the version of the package that built the crate, each character outside
//! `[0-9A-Za-z]` written `_`. Two locked versions of one crate are two
//! crates, so the runner depends on the one the segment names. A crate of
//! the sysroot, which no package builds, is `__rawr_crate_<name>_<id>`.
//!
//! The driver includes this file (`driver/src/main.rs`), so it names
//! nothing outside `core` and `alloc`.

/// The prefix of every crate segment.
pub const CRATE_SEGMENT: &str = "__rawr_crate_";

/// What separates a crate's name from its package's version.
const VERSION: &str = "__";

/// The segment of the crate `name` of the package at `version`, whose
/// stable crate id is `id`, as 16 hex digits. A crate no package builds has
/// no version.
#[must_use]
pub fn crate_segment(name: &str, version: Option<&str>, id: &str) -> String {
    match version.filter(|version| !version.is_empty()) {
        Some(version) => format!(
            "{CRATE_SEGMENT}{name}{VERSION}{}_{id}",
            segment_version(version)
        ),
        None => format!("{CRATE_SEGMENT}{name}_{id}"),
    }
}

/// `version` as a segment writes it: each character outside `[0-9A-Za-z]`
/// is `_`, and a run of them one, so a version never holds the `__` that
/// ends a name.
#[must_use]
pub fn segment_version(version: &str) -> String {
    let mut written = String::with_capacity(version.len());
    for character in version.chars() {
        if character.is_ascii_alphanumeric() {
            written.push(character);
        } else if !written.ends_with('_') {
            written.push('_');
        }
    }
    while written.ends_with('_') {
        written.pop();
    }
    written
}

/// The crate a segment names.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Named<'s> {
    /// The crate's name, as rustc names it.
    pub name: &'s str,
    /// Its package's version as the segment writes it (`segment_version`),
    /// or `None` for a crate of the sysroot.
    pub version: Option<&'s str>,
    /// Its stable crate id, in 16 hex digits.
    pub id: &'s str,
}

/// The crate `segment` names, when it is a crate segment.
#[must_use]
pub fn named(segment: &str) -> Option<Named<'_>> {
    let (head, id) = segment.strip_prefix(CRATE_SEGMENT)?.rsplit_once('_')?;
    if id.len() != 16 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let (name, version) = match head.rsplit_once(VERSION) {
        Some((name, version)) if !version.is_empty() => (name, Some(version)),
        _ => (head, None),
    };
    (!name.is_empty()).then_some(Named { name, version, id })
}

#[cfg(test)]
mod tests {
    use super::{crate_segment, named, Named};

    #[test]
    fn a_segment_names_its_crate_and_version() {
        let segment = crate_segment("hashbrown", Some("0.16.1"), "97908a3bd6b4f862");
        assert_eq!(segment, "__rawr_crate_hashbrown__0_16_1_97908a3bd6b4f862");
        assert_eq!(
            named(&segment),
            Some(Named {
                name: "hashbrown",
                version: Some("0_16_1"),
                id: "97908a3bd6b4f862"
            })
        );
        let segment = crate_segment("my_crate_", Some("1.0.0-rc.1+build"), "0123456789abcdef");
        assert_eq!(
            named(&segment).map(|named| (named.name, named.version)),
            Some(("my_crate_", Some("1_0_0_rc_1_build")))
        );
    }

    #[test]
    fn a_sysroot_segment_has_no_version() {
        let segment = crate_segment("core", None, "0123456789abcdef");
        assert_eq!(segment, "__rawr_crate_core_0123456789abcdef");
        assert_eq!(
            named(&segment).map(|named| (named.name, named.version)),
            Some(("core", None))
        );
        assert_eq!(named("__rawr_crate_core_0123"), None);
        assert_eq!(named("core"), None);
    }
}
