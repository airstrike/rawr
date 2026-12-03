//! The project's remembered crate demand, `cache/demand` in its Rawr directory
//! ([`crate::location::rawr_directory`]), and the demanded path it holds.
//!
//! Each line is one Rust path Rawr names through a wholesale crate re-export
//! (`iced::futures::stream`), after its level (`selected iced::futures::stream`).
//! Every preparation starts from this set, so a demanded path is discovered
//! once, not on every launch. The file is sorted and joined; a missing or
//! malformed file is an empty set.

use std::path::{Path, PathBuf};

/// How much of what a demanded path names the extraction reads (D1127.1).
/// A crate module's demand reads its items' shapes and trait impl
/// headers; the program's reads their inherent members and public
/// surface too. Levels join by max.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Shapes and trait impl headers, with signature types at their
    /// shapes: what a crate module's prepared items need.
    Headers,
    /// Shapes, impl tables and public surface: what a program names.
    Selected,
}

impl Level {
    /// The word a demand file writes for this level.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Headers => "headers",
            Self::Selected => "selected",
        }
    }

    /// The level `word` names, as [`Self::word`] writes it.
    #[must_use]
    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "headers" => Some(Self::Headers),
            "selected" => Some(Self::Selected),
            _ => None,
        }
    }
}

/// One Rust path Rawr demands, root alias first and joined by `::`, at
/// the level its demander reads it at.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Demanded {
    pub path: Box<str>,
    pub level: Level,
}

impl Demanded {
    /// `path` at `level`.
    #[must_use]
    pub fn new(path: impl Into<Box<str>>, level: Level) -> Self {
        Self {
            path: path.into(),
            level,
        }
    }

    /// `path`, as the program demands it.
    #[must_use]
    pub fn selected(path: impl Into<Box<str>>) -> Self {
        Self::new(path, Level::Selected)
    }
}

/// Sort `paths` by path, each once at the highest level it is demanded at.
pub fn join(paths: &mut Vec<Demanded>) {
    paths.sort_unstable();
    paths.dedup_by(|later, kept| {
        if later.path != kept.path {
            return false;
        }
        kept.level = kept.level.max(later.level);
        true
    });
}

/// Whether `joined`, sorted and joined as [`join`] leaves it, demands
/// `wanted`'s path at its level or above.
#[must_use]
pub fn covers(joined: &[Demanded], wanted: &Demanded) -> bool {
    joined
        .binary_search_by(|held| held.path.cmp(&wanted.path))
        .is_ok_and(|at| joined[at].level >= wanted.level)
}

/// `joined`, sorted and joined as [`join`] leaves it, without each path
/// that only qualifies a longer one: demanding the longer path extracts
/// every item on the way. A longer path reads the short one's item at its
/// own level only, so it stands for the short one only at that level or
/// above (D1127.1).
#[must_use]
pub fn drop_qualifiers(joined: &[Demanded]) -> Vec<Demanded> {
    // The paths a path qualifies start with it and `::`, so they sit
    // together in sorted order from that prefix on.
    let qualifies = |short: &Demanded| {
        let prefix = format!("{}::", short.path);
        let at = joined.partition_point(|path| *path.path < *prefix);
        joined[at..]
            .iter()
            .take_while(|long| long.path.starts_with(&prefix))
            .any(|long| long.level >= short.level)
    };
    joined
        .iter()
        .filter(|path| !qualifies(path))
        .cloned()
        .collect()
}

fn file(rawr: &Path) -> PathBuf {
    rawr.join("cache/demand")
}

/// The remembered demand, joined; empty when the file is missing or malformed.
#[must_use]
pub fn load(project: &Path) -> Vec<Demanded> {
    load_in(&crate::location::rawr_directory_here(project))
}

/// [`load`] for the project whose Rawr directory is `rawr`.
#[must_use]
pub fn load_in(rawr: &Path) -> Vec<Demanded> {
    load_file(&file(rawr))
}

/// The demand the file at `file` keeps, joined; empty when it is missing
/// or malformed.
#[must_use]
pub fn load_file(file: &Path) -> Vec<Demanded> {
    let Ok(text) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    for line in text.lines() {
        let Some(demanded) = parse(line) else {
            return Vec::new();
        };
        paths.push(demanded);
    }
    join(&mut paths);
    paths
}

/// One line of a demand file, as [`line`] writes it.
#[must_use]
pub fn parse(line: &str) -> Option<Demanded> {
    let (word, path) = line.split_once(' ')?;
    let level = Level::from_word(word)?;
    let valid = path.split("::").count() >= 2
        && path.split("::").all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        });
    valid.then(|| Demanded::new(path, level))
}

/// The line a demand file writes for `demanded`, with no newline.
#[must_use]
pub fn line(demanded: &Demanded) -> String {
    format!("{} {}", demanded.level.word(), demanded.path)
}

/// Replace the remembered demand with `paths`, joined, written atomically.
/// A write failure only costs the next preparation one rediscovery.
pub fn store(project: &Path, paths: &[Demanded]) {
    store_in(&crate::location::rawr_directory_here(project), paths);
}

/// [`store`] for the project whose Rawr directory is `rawr`.
pub fn store_in(rawr: &Path, paths: &[Demanded]) {
    store_file(&file(rawr), paths);
}

/// Keep `paths`, joined, in the file at `file`, written atomically.
pub fn store_file(file: &Path, paths: &[Demanded]) {
    let mut joined = paths.to_vec();
    join(&mut joined);
    let temporary = file.with_extension(format!("partial.{}", std::process::id()));
    let mut text = String::new();
    for demanded in &joined {
        text.push_str(&line(demanded));
        text.push('\n');
    }
    let written = file
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&temporary, text))
        .and_then(|()| std::fs::rename(&temporary, file));
    if written.is_err() {
        let _ = std::fs::remove_file(&temporary);
    }
}

#[cfg(test)]
mod tests {
    use super::{covers, drop_qualifiers, join, Demanded, Level};

    #[test]
    fn a_path_demanded_at_two_levels_joins_at_the_higher() {
        let mut paths = vec![
            Demanded::new("a::B", Level::Selected),
            Demanded::new("a::C", Level::Headers),
            Demanded::new("a::B", Level::Headers),
        ];
        join(&mut paths);
        assert_eq!(
            paths,
            [
                Demanded::new("a::B", Level::Selected),
                Demanded::new("a::C", Level::Headers),
            ]
        );
        assert!(covers(&paths, &Demanded::new("a::C", Level::Headers)));
        assert!(!covers(&paths, &Demanded::new("a::C", Level::Selected)));
        assert!(covers(&paths, &Demanded::new("a::B", Level::Headers)));
    }

    #[test]
    fn a_short_path_is_dropped_only_for_a_longer_one_at_its_level_or_above() {
        let mut paths = vec![
            Demanded::new("a::B", Level::Selected),
            Demanded::new("a::B::new", Level::Headers),
            Demanded::new("a::C", Level::Headers),
            Demanded::new("a::C::new", Level::Selected),
            Demanded::new("a::D", Level::Selected),
            Demanded::new("a::D::new", Level::Selected),
        ];
        join(&mut paths);
        assert_eq!(
            drop_qualifiers(&paths),
            [
                Demanded::new("a::B", Level::Selected),
                Demanded::new("a::B::new", Level::Headers),
                Demanded::new("a::C::new", Level::Selected),
                Demanded::new("a::D::new", Level::Selected),
            ]
        );
    }
}
