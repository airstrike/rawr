//! The compiler APIs that changed inside the nightly window the driver
//! builds on (`cargo/toolchain/window.rs`). The build script sets one
//! `rawr_rustc_*` cfg for each change the building nightly has, by its
//! commit date, and the driver names the newer API through this module.

use rustc_middle::ty::{self, TyCtxt};
use rustc_span::def_id::DefId;

/// The name of the Rust intrinsic `def_id` is. None for a function that is
/// no intrinsic, and for a backend's intrinsic.
pub(crate) fn intrinsic(tcx: TyCtxt<'_>, def_id: DefId) -> Option<rustc_span::Symbol> {
    match tcx.intrinsic(def_id)?.name {
        ty::Intrinsic::Rustc(name) => Some(name),
        ty::Intrinsic::Backend { .. } => None,
    }
}

/// A type's kind, by reference, as an older compiler's `kind` returns it. A
/// newer one returns it by value.
pub(crate) fn kind<'tcx>(ty: ty::Ty<'tcx>) -> &'tcx ty::TyKind<'tcx> {
    #[cfg(not(rawr_rustc_kind_value))]
    {
        ty.kind()
    }
    #[cfg(rawr_rustc_kind_value)]
    {
        ty.kind_ref()
    }
}

/// A basic block's terminator, which a newer compiler reads as a field.
pub(crate) fn terminator<'a, 'tcx>(
    block: &'a rustc_middle::mir::BasicBlockData<'tcx>,
) -> &'a rustc_middle::mir::Terminator<'tcx> {
    #[cfg(not(rawr_rustc_terminator_field))]
    {
        block.terminator()
    }
    #[cfg(rawr_rustc_terminator_field)]
    {
        &block.terminator
    }
}

/// Calls `f` with each implementation of `trait_id` whose self type may
/// unify with `self_ty`, by their simplified types.
pub(crate) fn for_each_relevant_impl<'tcx>(
    tcx: TyCtxt<'tcx>,
    trait_id: DefId,
    self_ty: ty::Ty<'tcx>,
    f: impl FnMut(DefId),
) {
    #[cfg(not(rawr_rustc_impl_rejection))]
    {
        tcx.for_each_relevant_impl(trait_id, self_ty, f);
    }
    #[cfg(rawr_rustc_impl_rejection)]
    {
        tcx.for_each_impl_reject_via_simplified_self_ty(trait_id, self_ty, f);
    }
}
