//! What a compile says of its kept results' misses (D1167.1).
//!
//! Each family of kept results (unit resolutions, checks, lowerings,
//! reveal's readings and demand reads) keeps the named inputs of each
//! result beside it. A result that misses is counted under the first
//! input that differs from what the kept result read, and under
//! `RAWR_VERBOSE` the compile says, for each family, how many it reused
//! and how many each such input missed, with the first result it missed.

use std::collections::BTreeMap;
use std::fmt;

/// A family of kept results.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[cfg_attr(
    not(feature = "rust-import"),
    allow(
        dead_code,
        reason = "only the resolver keeps results without rust-import"
    )
)]
pub enum Family {
    /// A unit's resolution (`package::kept`).
    Resolution,
    /// A source's check of the program (`kept::Checks`).
    Check,
    /// A part of a source's lowering (`kept::Session`).
    Lowering,
    /// One body's lowering in a part lowered again (`Session::body_key`).
    Body,
    /// One body's check in a source checked again (`Checks::body_key`).
    BodyCheck,
    /// Reveal's reading of a body (`kept::Readings`).
    Reading,
    /// A demand read of a template at fixed types (`demand::read`).
    Demand,
    /// A template's generic read for the crate traits its calls select
    /// (`select_templates`).
    Selection,
}

impl fmt::Display for Family {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Resolution => "unit resolutions",
            Self::Check => "checks",
            Self::Lowering => "lowerings",
            Self::Body => "body lowerings",
            Self::BodyCheck => "body checks",
            Self::Reading => "readings",
            Self::Demand => "demand reads",
            Self::Selection => "template selections",
        })
    }
}

/// The tally of one family's kept results over one pass of a compile:
/// how many it reused, and each input that was the first to differ for a
/// result that missed. It counts only under `RAWR_VERBOSE`, and says what
/// it counted when it is told to (`said`) or dropped.
pub struct Misses {
    family: Family,
    reused: usize,
    /// Each first input that differed, with how many results it missed
    /// and the first of them.
    missed: BTreeMap<String, (usize, String)>,
}

impl Misses {
    /// The tally of `family`, nothing counted yet.
    pub const fn new(family: Family) -> Self {
        Self {
            family,
            reused: 0,
            missed: BTreeMap::new(),
        }
    }

    /// Count a result that was reused.
    pub fn reused(&mut self) {
        if verbose() {
            self.reused += 1;
        }
    }

    /// Count `subject`, a result that missed because `input` was the first
    /// of its inputs that differed.
    pub fn missed(&mut self, input: &dyn fmt::Display, subject: &dyn fmt::Display) {
        if !verbose() {
            return;
        }
        let (count, _) = self
            .missed
            .entry(input.to_string())
            .or_insert_with(|| (0, subject.to_string()));
        *count += 1;
    }

    /// Say what it counted, under `RAWR_VERBOSE`, and count again from
    /// nothing.
    pub fn said(&mut self) {
        let reused = std::mem::take(&mut self.reused);
        let missed = std::mem::take(&mut self.missed);
        if !verbose() || (reused == 0 && missed.is_empty()) {
            return;
        }
        let total = missed.values().map(|(count, _)| count).sum::<usize>();
        let mut by = missed.into_iter().collect::<Vec<_>>();
        by.sort_by(|(_, (left, _)), (_, (right, _))| right.cmp(left));
        let mut said = format!(
            "rawr: kept {}: {reused} reused, {total} missed",
            self.family
        );
        for (input, (count, first)) in &by {
            said.push_str(&format!("; {count} by {input} (first: {first})"));
        }
        eprintln!("{said}");
    }
}

impl Drop for Misses {
    fn drop(&mut self) {
        self.said();
    }
}

/// Whether `RAWR_KEPT_CHECK` asks each pass that takes a kept answer to
/// make it again and compare the two, as the crossing tests' runs do.
pub fn checks_kept() -> bool {
    static CHECKS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CHECKS.get_or_init(|| std::env::var_os("RAWR_KEPT_CHECK").is_some_and(|value| value == "1"))
}

/// Whether `RAWR_VERBOSE` asks the compile to say what it did.
pub fn verbose() -> bool {
    static VERBOSE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *VERBOSE.get_or_init(|| std::env::var_os("RAWR_VERBOSE").is_some_and(|value| value == "1"))
}
