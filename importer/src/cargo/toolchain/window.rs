//! The nightlies rawr-import's driver builds on, by their `rustc -vV`
//! `commit-date`.
//!
//! The driver's build script includes this file too: it sets one
//! `rawr_rustc_*` cfg for each compiler API change the building nightly has,
//! and the driver (`driver/src/compat.rs`) names the API through it. The library refuses a
//! toolchain outside the window before it builds a driver for it.

/// The oldest `commit-date` the driver builds on: the pinned nightly's.
pub(crate) const OLDEST: &str = "2026-07-10";

/// The newest `commit-date` the driver is known to build on. CI's
/// nightly-window workflow (`.github/workflows/nightly-window.yml`) opens a
/// pull request moving it, and `RANGE`, when a newer nightly builds the
/// driver and reads std with it.
pub(crate) const NEWEST: &str = "2026-12-11";

/// The nightlies those dates are, for messages.
pub(crate) const RANGE: &str = "nightly-2026-07-11 through nightly-2026-12-12";

/// Each compiler API change inside the window: its cfg and the `commit-date`
/// of the merge that made it. A nightly whose commit is from that day but
/// precedes the merge is the one ambiguity; none of the window's edges is.
#[cfg_attr(not(test), allow(dead_code, reason = "the build script reads it"))]
pub(crate) const CHANGES: [(&str, &str); 25] = [
    // `DefKind::InlineConst` merged into `DefKind::AnonConst` (#159113).
    ("rawr_rustc_anon_inline_const", "2026-07-11"),
    // `TyKind::FnDef`'s generic arguments went behind a binder (#158632).
    ("rawr_rustc_fn_def_binder", "2026-07-13"),
    // `LocalModDefId` became `LocalModId` (#159197).
    ("rawr_rustc_mod_id", "2026-07-15"),
    // `predicates_of` and `explicit_super_predicates_of` became
    // `clauses_of` and `explicit_super_clauses_of` (#160102).
    ("rawr_rustc_clause_queries", "2026-07-28"),
    // `locator.rs`'s observed events moved to lines 590 and 439
    // (#158823).
    ("rawr_rustc_locator_search_paths", "2026-07-31"),
    // `StabilityLevel` and `UnstableReason` moved to `rustc_attr_ir`
    // (#160761).
    ("rawr_rustc_attr_ir", "2026-08-08"),
    // `PredicatePolarity` became `ClausePolarity` (#161396).
    ("rawr_rustc_clause_polarity", "2026-08-20"),
    // `locator.rs`'s observed events moved to lines 598 and 447 (#161434).
    ("rawr_rustc_locator_candidates", "2026-08-21"),
    // `ImplPolarity::Reservation` was removed (#161772).
    ("rawr_rustc_no_reservation_impls", "2026-08-25"),
    // `DefKind::TestBinderConstraints` was added (#161772).
    ("rawr_rustc_test_binder_constraints", "2026-08-25"),
    // `AliasConstKind::Inherent` split into `InherentSelf` and
    // `InherentImpl` (#162117).
    ("rawr_rustc_inherent_const_kinds", "2026-09-01"),
    // `rustc_middle::metadata` became `rustc_middle::middle::resolve`, and
    // `const_of_item` returns an `Option` (#162310).
    ("rawr_rustc_resolve_module", "2026-09-05"),
    // `type const` items were removed, with `DefKind`'s `is_type_const`
    // (#162517).
    ("rawr_rustc_no_type_const", "2026-09-12"),
    // A `use` item keeps its tree: `ItemKind::Use` holds a `UseTree`, whose
    // nested trees `visit_use` visits, instead of one item per leaf
    // (#161349).
    ("rawr_rustc_use_tree", "2026-09-24"),
    // `rustc_driver::run_compiler` became `compiler_entrypoint` (#163661).
    ("rawr_rustc_compiler_entrypoint", "2026-10-02"),
    // A const generic parameter records its argument position (#164285).
    ("rawr_rustc_arg_pos", "2026-10-14"),
    // `GenericArgsRef` became the `Copy` list `GenericArgs` (#165234).
    ("rawr_rustc_generic_args_value", "2026-10-31"),
    // A layout's alignment is an `Align`, with no `AbiAlign` around it
    // (#165354).
    ("rawr_rustc_no_abi_align", "2026-11-03"),
    // `TyKind::View` was added (#165565).
    ("rawr_rustc_view_types", "2026-11-13"),
    // An intrinsic's name is an `Intrinsic`, a Rust one's or a backend's
    // (#164544).
    ("rawr_rustc_backend_intrinsics", "2026-11-18"),
    // `ClauseKind::CompressedTrait` was added (#165460).
    ("rawr_rustc_compressed_trait_clauses", "2026-11-19"),
    // `TypingEnv::post_analysis` became `post_analysis_no_rigid_aliases`
    // (#166088).
    ("rawr_rustc_post_analysis_split", "2026-11-24"),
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
        assert!(!contains("2026-07-09") && !contains(&format!("{NEWEST}~")));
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
