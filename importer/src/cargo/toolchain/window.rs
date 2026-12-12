//! The nightlies rawr-import's driver builds on, by their `rustc -vV`
//! `commit-date`.
//!
//! The driver's build script includes this file too: it sets one
//! `rawr_rustc_*` cfg for each compiler API change the building nightly has,
//! and the driver (`driver/src/compat.rs`) names the API through it. The library refuses a
//! toolchain outside the window before it builds a driver for it.

/// The oldest `commit-date` the driver builds on: the pinned nightly's.
pub(crate) const OLDEST: &str = "2026-11-25";

/// The newest `commit-date` the driver is known to build on. CI's
/// nightly-window workflow (`.github/workflows/nightly-window.yml`) opens a
/// pull request moving it, and `RANGE`, when a newer nightly builds the
/// driver and reads std with it.
pub(crate) const NEWEST: &str = "2026-12-11";

/// The nightlies those dates are, for messages.
pub(crate) const RANGE: &str = "nightly-2026-11-26 through nightly-2026-12-12";

/// Each compiler API change inside the window: its cfg and the `commit-date`
/// of the merge that made it. A nightly whose commit is from that day but
/// precedes the merge is the one ambiguity; none of the window's edges is.
#[cfg_attr(not(test), allow(dead_code, reason = "the build script reads it"))]
pub(crate) const CHANGES: [(&str, &str); 3] = [
    // `BasicBlockData::terminator()` was removed for its field (#166631).
    ("rawr_rustc_terminator_field", "2026-11-27"),
    // `Ty::kind` returns the kind by value, and `kind_ref` by reference
    // (#165845).
    ("rawr_rustc_kind_value", "2026-12-09"),
    // `for_each_relevant_impl` became
    // `for_each_impl_reject_via_simplified_self_ty` (#165795).
    ("rawr_rustc_impl_rejection", "2026-12-10"),
];

/// Whether a nightly with this `commit-date` is inside the window. Dates
/// are `YYYY-MM-DD`, so they order as text.
pub(crate) fn contains(commit_date: &str) -> bool {
    (OLDEST..=NEWEST).contains(&commit_date)
}

#[cfg(test)]
mod tests {
    use super::{contains, CHANGES, NEWEST, OLDEST};

    #[test]
    fn each_change_follows_the_oldest_nightly_in_date_order() {
        assert!(contains(OLDEST) && contains(NEWEST));
        // `~` sorts after every digit, so `NEWEST~` is just past NEWEST
        // wherever CI's nightly-window workflow moves it.
        assert!(!contains("2026-11-24") && !contains(&format!("{NEWEST}~")));
        for pair in CHANGES.windows(2) {
            assert!(pair[0].1 <= pair[1].1, "{pair:?}");
        }
        for (cfg, since) in CHANGES {
            assert!(cfg.starts_with("rawr_rustc_"), "{cfg}");
            // A real break is recorded before the nightly-window run moves
            // NEWEST to it, so an entry may be dated past NEWEST.
            assert!(OLDEST < since, "{cfg} {since}");
        }
    }
}
