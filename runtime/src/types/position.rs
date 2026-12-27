//! Script character position type.

use std::{
    fmt,
    ops::{Add, AddAssign},
};

/// A location (line number + character position) in the input script.
///
/// Lines and character positions have 32-bit resolution, as Rust sets no
/// limit on either: a generated file runs past 65,535 lines, as
/// chrono-tz's `timezones.rs` does.
#[derive(Eq, PartialEq, Ord, PartialOrd, Clone, Copy)]
#[cfg_attr(feature = "rust-import", derive(serde::Serialize))]
pub struct Position {
    /// Line number: 0 = none
    line: u32,
    /// Character position: 0 = BOL
    pos: u32,
}

/// A position as it is written, which [`Position`] reads through
/// [`shifted`].
#[cfg(feature = "rust-import")]
#[derive(serde::Deserialize)]
#[serde(rename = "Position")]
struct Written {
    line: u32,
    pos: u32,
}

/// The lines a [`shifted`] read moves, by how many, and whether it read a
/// position outside them.
#[cfg(feature = "rust-import")]
struct Shift {
    lines: std::ops::RangeInclusive<u32>,
    by: i32,
    /// Each line an edit wrote within, with what it wrote ([`Edited`]).
    edits: Box<[Edited]>,
    outside: bool,
}

/// An edit within one line, which an [`edited`] read reads positions
/// through: the columns `columns` of `line` it wrote over, and how many
/// characters longer the line is for it, `by`.
#[cfg(feature = "rust-import")]
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Edited {
    /// The line it wrote within.
    pub line: u32,
    /// The columns the edit wrote over, as the line was, from the first
    /// it changed up to the first after it, each counted from 1.
    pub columns: std::ops::Range<u32>,
    /// How many characters longer the line is for it.
    pub by: i32,
}

#[cfg(feature = "rust-import")]
std::thread_local! {
    static SHIFT: std::cell::RefCell<Option<Shift>> = const { std::cell::RefCell::new(None) };
}

/// Where line `line`, counted from 1, of `text` starts: past its
/// `line - 1`th newline. `None` when the text has fewer newlines. The
/// newlines of each 64 bytes are counted at once, so a line far down a
/// long text is found in a pass the compiler widens, not one search per
/// line before it.
#[must_use]
pub fn line_start(text: &str, line: usize) -> Option<usize> {
    let mut wanted = line.checked_sub(1)?;
    if wanted == 0 {
        return Some(0);
    }
    let mut start = 0;
    for chunk in text.as_bytes().chunks(64) {
        let newlines = chunk.iter().filter(|&&byte| byte == b'\n').count();
        if newlines >= wanted {
            let (at, _) = chunk
                .iter()
                .enumerate()
                .filter(|&(_, &byte)| byte == b'\n')
                .nth(wanted - 1)?;
            return Some(start + at + 1);
        }
        wanted -= newlines;
        start += chunk.len();
    }
    None
}

/// Where each line of a text starts, found in one pass over the text, so
/// the text of many spans of one long text is read without a pass over
/// the text before each, as [`Span::text`] makes. The newlines of each 64
/// bytes are counted at once, as [`line_start`] counts them, and only a
/// chunk that holds one is searched.
#[derive(Clone, Debug)]
pub struct Lines<'t> {
    text: &'t str,
    /// The byte each line starts at, the first line's 0.
    starts: Vec<usize>,
}

impl<'t> Lines<'t> {
    /// The lines of `text`.
    #[must_use]
    pub fn new(text: &'t str) -> Self {
        let mut starts = vec![0];
        let mut start = 0;
        for chunk in text.as_bytes().chunks(64) {
            if chunk.iter().filter(|&&byte| byte == b'\n').count() > 0 {
                starts.extend(
                    chunk
                        .iter()
                        .enumerate()
                        .filter(|&(_, &byte)| byte == b'\n')
                        .map(|(at, _)| start + at + 1),
                );
            }
            start += chunk.len();
        }
        Self { text, starts }
    }

    /// The text these are the lines of.
    #[must_use]
    pub const fn source(&self) -> &'t str {
        self.text
    }

    /// Where line `line`, counted from 1, starts, as [`line_start`]
    /// finds it.
    #[must_use]
    pub fn start(&self, line: usize) -> Option<usize> {
        self.starts.get(line.checked_sub(1)?).copied()
    }

    /// The text `span` covers, as [`Span::text`] reads it.
    #[must_use]
    pub fn text(&self, span: Span) -> &'t str {
        span.covered(self.text, |line| self.start(line))
    }
}

/// Run `read`, which reads positions, each on a line among `lines` moved
/// `by` lines: what a kept body's lowering holds of the body, read where
/// the body now is (D1167.2). With whether it read a position outside
/// `lines`, which the move leaves where it was but which may have moved,
/// so the caller keeps nothing of the read.
#[cfg(feature = "rust-import")]
pub fn shifted<T>(
    lines: std::ops::RangeInclusive<u32>,
    by: i32,
    read: impl FnOnce() -> T,
) -> (T, bool) {
    /// Puts back the shift before, as `read` ends or unwinds, and says
    /// whether `read` read a position outside its lines.
    struct Restore(Option<Shift>);

    impl Drop for Restore {
        fn drop(&mut self) {
            SHIFT.set(self.0.take());
        }
    }

    let restore = Restore(SHIFT.replace(Some(Shift {
        lines,
        by,
        edits: Box::default(),
        outside: false,
    })));
    let read = read();
    let outside = SHIFT.with_borrow(|shift| shift.as_ref().is_some_and(|shift| shift.outside));
    drop(restore);
    (read, outside)
}

/// Run `read`, which reads positions, each on a line among `lines`, with
/// the columns after each of `edits` moved as far as its line grew: what
/// a reading holds of a body a save edited within its lines, read where
/// its text now is (#2698). With whether it read a position outside
/// `lines`, or among the columns an edit wrote over, which it can't tell
/// where the edit put, so the caller keeps nothing of the read.
#[cfg(feature = "rust-import")]
pub fn edited<T>(
    lines: std::ops::RangeInclusive<u32>,
    edits: &[Edited],
    read: impl FnOnce() -> T,
) -> (T, bool) {
    /// Puts back the shift before, as `read` ends or unwinds.
    struct Restore(Option<Shift>);

    impl Drop for Restore {
        fn drop(&mut self) {
            SHIFT.set(self.0.take());
        }
    }

    let restore = Restore(SHIFT.replace(Some(Shift {
        lines,
        by: 0,
        edits: edits.into(),
        outside: false,
    })));
    let read = read();
    let outside = SHIFT.with_borrow(|shift| shift.as_ref().is_some_and(|shift| shift.outside));
    drop(restore);
    (read, outside)
}

#[cfg(feature = "rust-import")]
impl<'de> serde::Deserialize<'de> for Position {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let Written { line, pos } = Written::deserialize(deserializer)?;
        let (line, pos) = SHIFT.with_borrow_mut(|shift| match shift {
            Some(shift) if line != 0 && shift.lines.contains(&line) => {
                let pos = match shift.edits.iter().find(|edit| edit.line == line) {
                    Some(edit) if pos >= edit.columns.end => {
                        u32::try_from(i64::from(pos) + i64::from(edit.by)).unwrap_or(pos)
                    }
                    Some(edit) if pos >= edit.columns.start => {
                        shift.outside = true;
                        pos
                    }
                    _ => pos,
                };
                (
                    u32::try_from(i64::from(line) + i64::from(shift.by)).unwrap_or(line),
                    pos,
                )
            }
            Some(shift) if line != 0 => {
                shift.outside = true;
                (line, pos)
            }
            _ => (line, pos),
        });
        Ok(Self { line, pos })
    }
}

impl Position {
    /// A [`Position`] representing no position.
    pub const NONE: Self = Self { line: 0, pos: 0 };
    /// A [`Position`] representing the first position.
    pub const START: Self = Self { line: 1, pos: 0 };

    /// Create a new [`Position`].
    ///
    /// `line` must not be zero.
    ///
    /// If `position` is zero, then it is at the beginning of a line.
    ///
    /// # Panics
    ///
    /// Panics if `line` is zero.
    #[inline]
    #[must_use]
    pub const fn new(line: u32, position: u32) -> Self {
        assert!(line != 0, "line cannot be zero");

        let _pos = position;

        Self { line, pos: _pos }
    }
    /// Get the line number (1-based), or [`None`] if there is no position.
    #[inline]
    #[must_use]
    pub const fn line(self) -> Option<usize> {
        if self.is_none() {
            None
        } else {
            Some(self.line as usize)
        }
    }
    /// Get the character position (1-based), or [`None`] if at beginning of a line.
    #[inline]
    #[must_use]
    pub const fn position(self) -> Option<usize> {
        if self.is_none() || self.pos == 0 {
            None
        } else {
            Some(self.pos as usize)
        }
    }
    /// Advance by one character position.
    #[inline]
    pub fn advance(&mut self) {
        assert!(!self.is_none(), "cannot advance Position::NONE");
        self.pos = self.pos.saturating_add(1);
    }
    /// Go backwards by one character position.
    ///
    /// # Panics
    ///
    /// Panics if already at beginning of a line - cannot rewind to a previous line.
    #[inline]
    pub fn rewind(&mut self) {
        assert!(!self.is_none(), "cannot rewind Position::NONE");
        assert!(self.pos > 0, "cannot rewind at position 0");
        self.pos = self.pos.saturating_sub(1);
    }
    /// Advance to the next line.
    #[inline]
    pub fn new_line(&mut self) {
        assert!(!self.is_none(), "cannot advance Position::NONE");

        // Advance up to maximum position
        self.line = self.line.saturating_add(1);
        self.pos = 0;
    }
    /// Is this [`Position`] at the beginning of a line?
    #[inline]
    #[must_use]
    pub const fn is_beginning_of_line(self) -> bool {
        self.pos == 0 && !self.is_none()
    }
    /// Is there no [`Position`]?
    #[inline]
    #[must_use]
    pub const fn is_none(self) -> bool {
        self.line == 0 && self.pos == 0
    }
    /// Returns an fallback [`Position`] if it is [`NONE`][Position::NONE]?
    #[inline]
    #[must_use]
    pub const fn or_else(self, pos: Self) -> Self {
        if self.is_none() {
            pos
        } else {
            self
        }
    }
    /// This position as it lies from `origin`, the start of the item that
    /// holds it: `origin`'s line is line 1, and on that line `origin`'s
    /// column is column 1. A line added above the item leaves it the same
    /// (D1167.2).
    #[must_use]
    pub const fn relative_to(self, origin: Self) -> Self {
        if self.is_none() || origin.is_none() {
            return self;
        }
        let line = self.line.saturating_sub(origin.line.saturating_sub(1));
        let pos = if self.line == origin.line {
            self.pos.saturating_sub(origin.pos.saturating_sub(1))
        } else {
            self.pos
        };
        Self { line, pos }
    }
}

impl std::hash::Hash for Position {
    /// Its line and column, or nothing inside [`unplaced`].
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        if UNPLACED.get() {
            return;
        }
        self.line.hash(state);
        self.pos.hash(state);
    }
}

thread_local! {
    /// Whether this thread hashes positions as nothing (`unplaced`).
    static UNPLACED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Run `hash` with each position this thread hashes hashed as nothing, so
/// a hash of code sees what the code does and not where it is written: a
/// save that moves it without changing it hashes it the same.
pub fn unplaced<T>(hash: impl FnOnce() -> T) -> T {
    /// Puts back how positions hashed before, as `hash` ends or unwinds.
    struct Restore(bool);

    impl Drop for Restore {
        fn drop(&mut self) {
            UNPLACED.set(self.0);
        }
    }

    let _restore = Restore(UNPLACED.replace(true));
    hash()
}

impl Default for Position {
    #[inline(always)]
    fn default() -> Self {
        Self::START
    }
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_none() {
            write!(f, "none")
        } else {
            write!(f, "line {}, position {}", self.line, self.pos)
        }
    }
}

impl fmt::Debug for Position {
    #[cold]
    #[inline(never)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_none() {
            return f.write_str("none");
        }
        if let Some(written) = Places::written(*self) {
            return write!(f, "{written}");
        }
        let line = self.line;
        if self.is_beginning_of_line() {
            write!(f, "{line}")
        } else {
            write!(f, "{line}:{}", self.pos)
        }
    }
}

thread_local! {
    /// The places this thread writes positions by (`Places::writing`).
    static WRITING: std::cell::RefCell<Option<Places>> = const { std::cell::RefCell::new(None) };
}

/// Where a text's tokens start, in order: what a digest writes one
/// source's positions by. A position is written as how many of them start
/// before it, so a save that moves them without changing them (a line
/// added between them, a signature written over more lines, a token left
/// out of them) writes them the same (#1646).
#[derive(Clone, Debug, Eq, PartialEq)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Places(std::sync::Arc<[Position]>);

impl Places {
    /// The places of tokens that start at `starts`, in order.
    #[cfg(feature = "rust-import")]
    pub fn new(starts: Vec<Position>) -> Self {
        Self(starts.into())
    }

    /// Those of these places from `start` through `end`: what a digest writes one
    /// declaration's positions by, so a declaration a save adds or removes
    /// before it in its text writes it the same (#1718).
    #[cfg(feature = "rust-import")]
    pub fn between(&self, start: Position, end: Position) -> Self {
        let from = self.0.partition_point(|place| *place < start);
        let to = self.0.partition_point(|place| *place <= end).max(from);
        Self(self.0[from..to].into())
    }

    /// Run `write` with each position this thread writes by `Debug`
    /// written as how many of these places come before it.
    #[cfg(feature = "rust-import")]
    pub fn writing<T>(&self, write: impl FnOnce() -> T) -> T {
        /// Puts back the places written by before, as `write` ends or
        /// unwinds.
        struct Restore(Option<Places>);

        impl Drop for Restore {
            fn drop(&mut self) {
                let previous = self.0.take();
                WRITING.with(|writing| *writing.borrow_mut() = previous);
            }
        }

        let previous = WRITING.with(|writing| writing.borrow_mut().replace(self.clone()));
        let _restore = Restore(previous);
        write()
    }

    /// What `position` is written as on this thread: `None` when it writes
    /// positions as they are.
    fn written(position: Position) -> Option<usize> {
        WRITING.with(|writing| {
            let writing = writing.borrow();
            let places = writing.as_ref()?;
            Some(places.0.partition_point(|start| *start < position))
        })
    }

    /// Whether this thread writes positions by some places.
    fn active() -> bool {
        WRITING.with(|writing| writing.borrow().is_some())
    }
}

impl Add for Position {
    type Output = Self;

    fn add(self, rhs: Self) -> Self::Output {
        if rhs.is_none() {
            self
        } else {
            Self {
                line: self.line + rhs.line - 1,
                pos: if rhs.is_beginning_of_line() {
                    self.pos
                } else {
                    self.pos + rhs.pos - 1
                },
            }
        }
    }
}

impl AddAssign for Position {
    fn add_assign(&mut self, rhs: Self) {
        *self = *self + rhs;
    }
}

/// A span consisting of starting and ending [positions][Position].
#[derive(Eq, PartialEq, Ord, PartialOrd, Hash, Clone, Copy)]
#[cfg_attr(feature = "rust-import", derive(serde::Deserialize, serde::Serialize))]
pub struct Span {
    /// Starting [position][Position].
    start: Position,
    /// Ending [position][Position].
    end: Position,
}

impl Default for Span {
    #[inline(always)]
    fn default() -> Self {
        Self::NONE
    }
}

impl Span {
    /// Empty [`Span`].
    pub const NONE: Self = Self::new(Position::NONE, Position::NONE);

    /// Create a new [`Span`].
    #[inline(always)]
    #[must_use]
    pub const fn new(start: Position, end: Position) -> Self {
        Self { start, end }
    }
    /// Is this [`Span`] non-existent?
    #[inline(always)]
    #[must_use]
    pub const fn is_none(self) -> bool {
        self.start.is_none() && self.end.is_none()
    }
    /// This span as it lies from `origin`, the start of the item that
    /// holds it ([`Position::relative_to`]).
    #[must_use]
    pub const fn relative_to(self, origin: Position) -> Self {
        Self::new(self.start.relative_to(origin), self.end.relative_to(origin))
    }
    /// Get the [`Span`]'s starting [position][Position].
    #[inline(always)]
    #[must_use]
    pub const fn start(self) -> Position {
        self.start
    }
    /// Get the [`Span`]'s ending [position][Position].
    #[inline(always)]
    #[must_use]
    pub const fn end(self) -> Position {
        self.end
    }
    /// The text of `source` this span covers. Positions are lines and
    /// 1-based character columns, the end exclusive.
    ///
    /// Each call counts the newlines before the span: [`Lines`] reads
    /// many spans of one text after a single pass.
    #[must_use]
    pub fn text(self, source: &str) -> &str {
        self.covered(source, |line| line_start(source, line))
    }

    /// The text of `source` this span covers, each line found by
    /// `line_start`, which says where a line, counted from 1, starts.
    fn covered(self, source: &str, line_start: impl Fn(usize) -> Option<usize>) -> &str {
        let offset = |position: Position| {
            let (Some(line), Some(column)) = (position.line(), position.position()) else {
                return source.len();
            };
            let Some(start) = line_start(line) else {
                return source.len();
            };
            source[start..]
                .char_indices()
                .nth(column.saturating_sub(1))
                .map_or(source.len(), |(at, _)| start + at)
        };
        let start = offset(self.start);
        let end = offset(self.end).max(start);
        &source[start..end]
    }
}

impl fmt::Display for Span {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let _f = f;

        match (self.start(), self.end()) {
            (Position::NONE, Position::NONE) => write!(_f, "{:?}", Position::NONE),
            (Position::NONE, end) => write!(_f, "..{end:?}"),
            (start, Position::NONE) => write!(_f, "{start:?}"),
            (start, end) if start.line() != end.line() => {
                write!(_f, "{start:?}-{end:?}")
            }
            (start, end) => write!(
                _f,
                "{}:{}-{}",
                start.line().unwrap(),
                start.position().unwrap_or(0),
                end.position().unwrap_or(0)
            ),
        }
    }
}

impl fmt::Debug for Span {
    #[cold]
    #[inline(never)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if Places::active() {
            return write!(f, "{:?}-{:?}", self.start, self.end);
        }
        fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::{Lines, Position, Span};

    #[test]
    fn lines_read_each_span_as_the_span_reads_itself() {
        let text = (1..=300)
            .map(|line| format!("let é{line} = \"{}\";", "x".repeat(line % 70)))
            .collect::<Vec<_>>()
            .join("\n");
        let lines = Lines::new(&text);
        for line in [1_u32, 2, 64, 65, 150, 299, 300, 301] {
            for (from, to) in [(1, 1), (1, 6), (5, 9), (12, 80), (0, 3)] {
                let span = Span::new(Position::new(line, from), Position::new(line + 1, to));
                assert_eq!(lines.text(span), span.text(&text), "{span:?}");
            }
        }
        assert_eq!(lines.text(Span::NONE), Span::NONE.text(&text));
    }

    #[test]
    fn a_span_past_line_seventy_thousand_reads_its_own_text_and_line() {
        let text = (1..=76_518)
            .map(|line| format!("const LINE_{line}: u32 = {line};"))
            .collect::<Vec<_>>()
            .join("\n");
        let span = Span::new(Position::new(70_001, 7), Position::new(70_001, 17));
        assert_eq!(span.start().line(), Some(70_001));
        assert_eq!(span.text(&text), "LINE_70001");
        assert_eq!(Lines::new(&text).text(span), "LINE_70001");
    }
}
