//! Canonical paths inside a static host facade.

use crate::tokenizer::is_valid_identifier;
use crate::{host, ImmutableString};
use std::fmt;

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Path(Box<[ImmutableString]>);

impl Path {
    #[cfg(feature = "rust-import")]
    pub(super) fn take(&mut self) -> Self {
        Self(std::mem::take(&mut self.0))
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn try_clone(&self) -> Result<Self, host::Error> {
        let mut segments = Vec::new();
        segments
            .try_reserve_exact(self.0.len())
            .map_err(|_| host::Error::Allocation)?;
        segments.extend(self.0.iter().cloned());
        Ok(Self(segments.into_boxed_slice()))
    }

    pub fn parse(path: impl Into<ImmutableString>) -> Result<Self, host::Error> {
        let path = path.into();
        let count = segments(&path).count();
        let mut parts = Vec::<ImmutableString>::new();
        parts
            .try_reserve_exact(count)
            .map_err(|_| host::Error::Allocation)?;
        parts.extend(segments(&path).map(Into::into));

        // A tuple field's reader ends in its index: `touch::Finger::0`.
        let tuple_field = |segment: &ImmutableString| {
            !segment.is_empty() && segment.bytes().all(|byte| byte.is_ascii_digit())
        };
        if path.is_empty()
            || parts
                .iter()
                .enumerate()
                .any(|(index, segment): (usize, &ImmutableString)| {
                    !is_valid_identifier(segment)
                        && !(index + 1 == parts.len() && index > 0 && tuple_field(segment))
                })
        {
            return Err(host::Error::InvalidFacadePath(path));
        }

        Ok(Self(parts.into_boxed_slice()))
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn parse_imported<A: host::ImportAllocation + ?Sized>(
        path: &str,
        allocation: &mut A,
    ) -> Result<Self, host::Error> {
        let count = segments(path).count();
        let string_bytes =
            segments(path).try_fold(0_usize, |bytes, segment| bytes.checked_add(segment.len()));
        let bytes = count
            .checked_mul(std::mem::size_of::<ImmutableString>())
            .and_then(|bytes| bytes.checked_add(string_bytes?));
        allocation
            .retain_checked(Some(1), bytes)
            .map_err(|_| host::Error::Allocation)?;
        Self::parse(path)
    }

    pub fn qualify(root: &Self, relative: &Self) -> Self {
        let mut segments = Vec::with_capacity(root.0.len() + relative.0.len());
        segments.extend(root.0.iter().cloned());
        segments.extend(relative.0.iter().cloned());
        Self(segments.into_boxed_slice())
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn qualify_imported<A: host::ImportAllocation + ?Sized>(
        root: &Self,
        relative: Self,
        allocation: &mut A,
    ) -> Result<Self, host::Error> {
        let segment_count = root
            .0
            .len()
            .checked_add(relative.0.len())
            .ok_or(host::Error::Allocation)?;
        let bytes = segment_count
            .checked_mul(std::mem::size_of::<ImmutableString>())
            .and_then(|bytes| {
                root.0
                    .iter()
                    .try_fold(bytes, |bytes, segment| bytes.checked_add(segment.len()))
            })
            .ok_or(host::Error::Allocation)?;
        allocation
            .retain_checked(Some(1), Some(bytes))
            .map_err(|_| host::Error::Allocation)?;
        let mut segments = Vec::new();
        segments
            .try_reserve_exact(segment_count)
            .map_err(|_| host::Error::Allocation)?;
        segments.extend(root.0.iter().cloned());
        segments.extend(relative.0.into_vec());
        Ok(Self(segments.into_boxed_slice()))
    }

    /// The path of `segments`, each a segment of a path already parsed.
    #[cfg(feature = "rust-import")]
    pub fn from_segments(segments: &[ImmutableString]) -> Self {
        Self(segments.into())
    }

    /// This path with its leading `from` segments replaced by `to`, when it
    /// starts with them: a re-exported path's canonical spelling.
    pub fn rebase(&self, from: &Self, to: &Self) -> Option<Self> {
        let rest = self.0.strip_prefix(&*from.0)?;
        Some(Self(to.0.iter().chain(rest).cloned().collect()))
    }

    /// The path one segment below this one, at `name`.
    #[cfg(feature = "rust-import")]
    pub(crate) fn child(&self, name: &ImmutableString) -> Self {
        Self(self.0.iter().chain([name]).cloned().collect())
    }

    pub(crate) fn parent(&self) -> Option<Self> {
        (self.0.len() > 1).then(|| Self(self.0[..self.0.len() - 1].into()))
    }

    pub fn name(&self) -> &str {
        self.0
            .last()
            .expect("validated host paths contain one segment")
    }

    #[cfg(feature = "rust-import")]
    pub(crate) fn name_owned(&self) -> crate::ImmutableString {
        self.0
            .last()
            .expect("validated host paths contain one segment")
            .clone()
    }

    pub fn segments(&self) -> &[ImmutableString] {
        &self.0
    }

    #[cfg(feature = "rust-import")]
    pub fn retained_bytes(&self) -> Option<usize> {
        std::mem::size_of::<Self>()
            .checked_add(
                self.0
                    .len()
                    .checked_mul(std::mem::size_of::<ImmutableString>())?,
            )?
            .checked_add(
                self.0
                    .iter()
                    .try_fold(0_usize, |bytes, segment| bytes.checked_add(segment.len()))?,
            )
    }

    pub fn display_len(&self) -> Option<usize> {
        self.0
            .iter()
            .enumerate()
            .try_fold(0_usize, |bytes, (index, segment)| {
                bytes
                    .checked_add(usize::from(index != 0).checked_mul(2)?)?
                    .checked_add(segment.len())
            })
    }
}

impl fmt::Display for Path {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut segments = self.0.iter();
        if let Some(first) = segments.next() {
            formatter.write_str(first)?;
        }
        for segment in segments {
            write!(formatter, "::{segment}")?;
        }
        Ok(())
    }
}

/// The segments of the written path `text`, as `text.split("::")` gives
/// them, found by its colons: a lookup splits a path at each step of a
/// search, and a substring search costs more than the comparison.
pub fn segments(text: &str) -> Segments<'_> {
    Segments { rest: Some(text) }
}

/// The segments of a written path ([`segments`]).
pub struct Segments<'a> {
    rest: Option<&'a str>,
}

impl<'a> Iterator for Segments<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let rest = self.rest?;
        let bytes = rest.as_bytes();
        let mut from = 0;
        while let Some(at) = rest[from..].find(':').map(|at| from + at) {
            if bytes.get(at + 1) == Some(&b':') {
                self.rest = Some(&rest[at + 2..]);
                return Some(&rest[..at]);
            }
            from = at + 1;
        }
        self.rest = None;
        Some(rest)
    }
}

/// The segment the importer gives a crate a macro's `$crate` names, after
/// the root of the dependency the macro came through:
/// `__rawr_crate_<name>_<16 hex digits>`.
const HIDDEN_CRATE: &str = "__rawr_crate_";

/// Whether `path` reaches its item through a crate's hidden segment
/// (`iced::__rawr_crate_iced_core_83b4d3c3e0fc96fe::text::Span`), or is
/// in the table of a crate no root alias opens, which that segment names
/// (D1211.1).
pub fn is_hidden(path: &str) -> bool {
    path.contains(HIDDEN_CRATE)
        && path
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(is_crate_segment)
}

/// Whether `segment` is a crate's hidden segment, `__rawr_crate_` and a
/// crate's name, its version where the segment carries one, and 16 hex
/// digits of its stable crate id: never a program module's name that
/// shares the prefix (`naming::name`).
fn is_crate_segment(segment: &str) -> bool {
    segment
        .strip_prefix(HIDDEN_CRATE)
        .and_then(|rest| rest.rsplit_once('_'))
        .is_some_and(|(name, id)| {
            !name.is_empty() && id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
        })
}

/// The root a crate module run from source reaches a dependency's items
/// through: `__rawr_source_iced_widget::Theme` is `iced_widget`'s `Theme`
/// as the program's hidden dependency on it names it.
#[cfg(feature = "rust-import")]
const SOURCE_DEPENDENCY: &str = "__rawr_source_";

/// Whether `path` reaches its item through the program's hidden dependency
/// on a crate whose modules run from source (`__rawr_source_<crate>::..`),
/// which only some generations have: a name shown to the user, or written
/// where two generations compare, prefers a path the program itself has.
#[cfg(feature = "rust-import")]
pub fn through_source_dependency(path: &str) -> bool {
    path.starts_with(SOURCE_DEPENDENCY)
}

/// `path` with any crate's hidden segment below its root left out, so
/// `events::__rawr_crate_<..>::widgets::Row::boxed` is the item at
/// `events::widgets::Row::boxed`. A segment at the root is the table of a
/// crate no root alias opens (D1211.1), and stays.
pub(crate) fn visible(path: &str) -> String {
    segments(path)
        .enumerate()
        .filter(|(position, segment)| *position == 0 || !is_crate_segment(segment))
        .map(|(_, segment)| segment)
        .collect::<Vec<_>>()
        .join("::")
}

/// `text` with each path through a crate's hidden segment written from
/// that crate's own root, as rustc names an item of a crate the program
/// does not name: `iced::__rawr_crate_iced_core_83b4d3c3e0fc96fe::text::Span`
/// is `iced_core::text::Span`, and so is the path through a segment that
/// carries the crate's version. A type of Rawr's std is std's own, at its
/// `std` path: `rawr_std::io::Error` is `std::io::Error`.
pub fn public(text: &str) -> std::borrow::Cow<'_, str> {
    match std_root(text) {
        std::borrow::Cow::Borrowed(text) => hidden(text),
        std::borrow::Cow::Owned(text) => std::borrow::Cow::Owned(hidden(&text).into_owned()),
    }
}

/// `text` with each path from Rawr's std root written from `std`.
fn std_root(text: &str) -> std::borrow::Cow<'_, str> {
    const ROOT: &str = "rawr_std::";
    if !text.contains(ROOT) {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(ROOT) {
        let starts = rest[..at]
            .chars()
            .next_back()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == ':'));
        output.push_str(&rest[..at]);
        output.push_str(if starts { "std::" } else { ROOT });
        rest = &rest[at + ROOT.len()..];
    }
    output.push_str(rest);
    std::borrow::Cow::Owned(output)
}

fn hidden(text: &str) -> std::borrow::Cow<'_, str> {
    if !is_hidden(text) {
        return std::borrow::Cow::Borrowed(text);
    }
    let identifier = |c: char| c.is_alphanumeric() || c == '_';
    let mut output = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(HIDDEN_CRATE) {
        let after = &rest[at + HIDDEN_CRATE.len()..];
        let end = after.find(|c: char| !identifier(c)).unwrap_or(after.len());
        let crate_name = after[..end]
            .rsplit_once('_')
            .filter(|(name, id)| {
                !name.is_empty() && id.len() == 16 && id.bytes().all(|b| b.is_ascii_hexdigit())
            })
            .map(|(name, _)| name)
            // A crate the graph holds at two versions has its version in
            // its segment, `iced_core__0_15_0_dev`, which rustc never
            // writes, as the runner's coverage reads the segment
            // (`segment::named`): `iced_core` (#2810).
            .map(|name| match name.rsplit_once("__") {
                Some((crate_name, version)) if !crate_name.is_empty() && !version.is_empty() => {
                    crate_name
                }
                _ => name,
            });
        let Some(crate_name) = crate_name else {
            output.push_str(&rest[..at + HIDDEN_CRATE.len()]);
            rest = after;
            continue;
        };
        // The dependency's root before the segment, `iced::`, goes too.
        let before = &rest[..at];
        let root = before
            .strip_suffix("::")
            .map(|head| head.trim_end_matches(identifier))
            .filter(|head| head.len() + 2 < before.len())
            .unwrap_or(before);
        output.push_str(root);
        output.push_str(crate_name);
        rest = &after[end..];
    }
    output.push_str(rest);
    std::borrow::Cow::Owned(output)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_path_splits_at_each_pair_of_colons() {
        for text in [
            "",
            "a",
            "a::b",
            "iced::widget::Text",
            "a:::b",
            "::a::",
            "a:b::c",
            "a::::b",
            ":",
        ] {
            assert_eq!(
                super::segments(text).collect::<Vec<_>>(),
                text.split("::").collect::<Vec<_>>(),
                "{text:?}"
            );
        }
    }

    #[test]
    fn a_std_type_reads_from_std() {
        assert_eq!(
            super::public("Result<_, rawr_std::io::Error> and &rawr_std::path::PathBuf"),
            "Result<_, std::io::Error> and &std::path::PathBuf"
        );
        assert_eq!(super::public("my_rawr_std::X"), "my_rawr_std::X");
    }

    #[test]
    fn a_hidden_crate_path_reads_from_its_crate() {
        assert_eq!(
            super::public("iced::__rawr_crate_iced_core_83b4d3c3e0fc96fe::text::Span<u64>"),
            "iced_core::text::Span<u64>"
        );
        assert_eq!(
            super::public(
                "Option<iced::__rawr_crate_iced_widget_275a8d59b45cb72a::Slider<f32, Message>>"
            ),
            "Option<iced_widget::Slider<f32, Message>>"
        );
        assert_eq!(
            super::public(
                "fn(&a::__rawr_crate_b_0000000000000001::X) -> c::__rawr_crate_d_e_000000000000000f::Y"
            ),
            "fn(&b::X) -> d_e::Y"
        );
        assert_eq!(super::public("iced::widget::Text"), "iced::widget::Text");
        assert_eq!(
            super::public(
                "iced::__rawr_crate_iced_core__0_15_0_dev_2dcfb0c592682c5c::widget::Text"
            ),
            "iced_core::widget::Text"
        );
    }

    /// A crate's own table under its segment reads from the crate, and keeps
    /// its root when the hidden segments below a root go, while a program
    /// module whose name shares the segment's prefix is no segment
    /// (D1211.1, D1211.4).
    #[test]
    fn a_segments_own_table_keeps_its_root() {
        const TABLE: &str = "__rawr_crate_iced_widget__0_14_0_275a8d59b45cb72a";
        assert_eq!(
            super::public(&format!("{TABLE}::button::Button")),
            "iced_widget::button::Button"
        );
        assert_eq!(
            super::visible(&format!("{TABLE}::button::Button")),
            format!("{TABLE}::button::Button")
        );
        assert_eq!(
            super::visible(&format!("iced::{TABLE}::button::Button")),
            "iced::button::Button"
        );
        assert!(super::is_hidden(&format!("{TABLE}::button::Button")));
        assert!(!super::is_hidden(
            "crate::__rawr_crate__events__tinted::Tint"
        ));
        assert_eq!(
            super::visible("crate::__rawr_crate__events__tinted::Tint"),
            "crate::__rawr_crate__events__tinted::Tint"
        );
    }
}
