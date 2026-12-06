//! A demanded Rust path, the level it is read at, and how demands join.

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
