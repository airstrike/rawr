//! The identity sites a crate's generic bodies reach at concrete types
//! (D1191.2): each type whose `TypeId` a call made at concrete arguments
//! observes through its closure, by `TypeId::of`, `Any::type_id`, the
//! `type_id` intrinsic or an unsizing to `dyn Any`, as iced_widget's
//! `tree::Tag::of::<State>()` reaches `TypeId::of::<State>()` in iced_core.
//! The floor exports each such type's real id, so a body run from source
//! reads the id native code has.
//!
//! The closure is walked as monomorphization walks it, through callees and
//! the `dyn` coercions their bodies make, but not into std's own bodies
//! past its identity operations: those observe only what their callers
//! give them. Each instance is read once per crate.

use std::collections::HashSet;

use rustc_middle::mir::{self, visit::Visitor as _};
use rustc_middle::ty::{self, Instance, Ty, TyCtxt, TypeVisitableExt as _};
use rustc_span::def_id::DefId;

/// The instances a crate's walks read so far.
pub(super) struct Sites<'tcx> {
    tcx: TyCtxt<'tcx>,
    seen: HashSet<Instance<'tcx>>,
}

impl<'tcx> Sites<'tcx> {
    pub(super) fn new(tcx: TyCtxt<'tcx>) -> Self {
        Self {
            tcx,
            seen: HashSet::new(),
        }
    }

    /// Each type whose identity the call of `callee` at `args` observes,
    /// when `args` are concrete: none when a parameter of the caller's
    /// remains, which a caller's own record fixes.
    pub(super) fn observed(&mut self, callee: DefId, args: ty::GenericArgs<'tcx>) -> Vec<Ty<'tcx>> {
        let mut found = Vec::new();
        if args.has_non_region_param() || args.has_infer() || args.has_escaping_bound_vars() {
            return found;
        }
        let args = self.tcx.erase_and_anonymize_regions(args);
        let mut queue = vec![(callee, args)];
        while let Some((def_id, args)) = queue.pop() {
            self.call(def_id, args, &mut queue, &mut found);
        }
        found
    }

    /// A call of `def_id` at the concrete `args`: an identity observed, or
    /// the callee's body read for more.
    fn call(
        &mut self,
        def_id: DefId,
        args: ty::GenericArgs<'tcx>,
        queue: &mut Vec<(DefId, ty::GenericArgs<'tcx>)>,
        found: &mut Vec<Ty<'tcx>>,
    ) {
        let tcx = self.tcx;
        // Only a function observes an identity or has a body to read: a
        // constructor, a variant or an associated type a call names has
        // neither.
        if !matches!(
            tcx.def_kind(def_id),
            rustc_hir::def::DefKind::Fn | rustc_hir::def::DefKind::AssocFn
        ) {
            return;
        }
        if let Some(observed) = identity_of(tcx, def_id, args) {
            found.push(observed);
            return;
        }
        if standard(tcx, def_id) {
            return;
        }
        let Ok(Some(instance)) =
            Instance::try_resolve(tcx, ty::TypingEnv::fully_monomorphized(), def_id, args)
        else {
            return;
        };
        if standard(tcx, instance.def_id()) || !self.seen.insert(instance) {
            return;
        }
        if matches!(
            instance.def,
            ty::InstanceKind::Intrinsic(_) | ty::InstanceKind::Virtual(..)
        ) {
            return;
        }
        if let ty::InstanceKind::Item(item) = instance.def
            && !tcx.is_mir_available(item)
        {
            return;
        }
        // A body whose types rustc can't normalize here, as an `async fn`'s
        // future's `Output`, is read no more than a call `try_resolve`
        // can't resolve.
        let Ok(body) = instance.try_instantiate_mir_and_normalize_erasing_regions(
            tcx,
            ty::TypingEnv::fully_monomorphized(),
            ty::EarlyBinder::bind(tcx, tcx.instance_mir(instance.def).clone()),
        ) else {
            return;
        };
        Reader {
            tcx,
            body: &body,
            queue,
            found,
        }
        .visit_body(&body);
    }
}

/// Whether `def_id` is std's own, whose bodies observe no identity but
/// one their callers give.
fn standard(tcx: TyCtxt<'_>, def_id: DefId) -> bool {
    matches!(
        tcx.crate_name(def_id.krate).as_str(),
        "core" | "alloc" | "std"
    )
}

/// The type whose identity a call of `def_id` at `args` observes, when it
/// is `TypeId::of`, `Any::type_id` or the `type_id` intrinsic.
fn identity_of<'tcx>(
    tcx: TyCtxt<'tcx>,
    def_id: DefId,
    args: ty::GenericArgs<'tcx>,
) -> Option<Ty<'tcx>> {
    let intrinsic =
        crate::compat::intrinsic(tcx, def_id).is_some_and(|name| name.as_str() == "type_id");
    let standard = standard(tcx, def_id);
    let name = tcx.opt_item_name(def_id);
    let of = standard
        && name.is_some_and(|name| name.as_str() == "of")
        && tcx
            .impl_of_assoc(def_id)
            .is_some_and(|impl_| any_item(tcx, impl_self(tcx, impl_), "TypeId"));
    let any = standard
        && name.is_some_and(|name| name.as_str() == "type_id")
        && tcx
            .trait_of_assoc(def_id)
            .is_some_and(|trait_| any_item(tcx, Some(trait_), "Any"));
    (intrinsic || of || any).then(|| args.type_at(0))
}

/// The definition of the self type of the inherent impl `impl_`.
fn impl_self(tcx: TyCtxt<'_>, impl_: DefId) -> Option<DefId> {
    match tcx
        .type_of(impl_)
        .instantiate_identity()
        .skip_norm_wip()
        .kind()
    {
        ty::Adt(adt, _) => Some(adt.did()),
        _ => None,
    }
}

/// Whether `def_id` is core's `any::<name>`.
fn any_item(tcx: TyCtxt<'_>, def_id: Option<DefId>, name: &str) -> bool {
    def_id.is_some_and(|def_id| {
        tcx.crate_name(def_id.krate).as_str() == "core"
            && tcx
                .opt_item_name(def_id)
                .is_some_and(|item| item.as_str() == name)
            && tcx
                .opt_parent(def_id)
                .and_then(|parent| tcx.opt_item_name(parent))
                .is_some_and(|parent| parent.as_str() == "any")
    })
}

/// Reads one instance's body for the calls it makes and the values it
/// coerces to `dyn Any`.
struct Reader<'q, 'tcx, 'b> {
    tcx: TyCtxt<'tcx>,
    body: &'b mir::Body<'tcx>,
    queue: &'q mut Vec<(DefId, ty::GenericArgs<'tcx>)>,
    found: &'q mut Vec<Ty<'tcx>>,
}

impl<'tcx> mir::visit::Visitor<'tcx> for Reader<'_, 'tcx, '_> {
    fn visit_terminator(&mut self, terminator: &mir::Terminator<'tcx>, location: mir::Location) {
        if let mir::TerminatorKind::Call { func, .. } = &terminator.kind
            && let ty::FnDef(def_id, args) = *crate::compat::kind(func.ty(self.body, self.tcx))
        {
            self.queue.push((def_id, args.skip_binder()));
        }
        self.super_terminator(terminator, location);
    }

    fn visit_rvalue(&mut self, rvalue: &mir::Rvalue<'tcx>, location: mir::Location) {
        if let mir::Rvalue::Cast(
            mir::CastKind::PointerCoercion(ty::adjustment::PointerCoercion::Unsize, _),
            operand,
            target,
        ) = rvalue
            && let (Some(source), Some(target)) = (
                operand.ty(self.body, self.tcx).builtin_deref(true),
                target.builtin_deref(true),
            )
            && let ty::Dynamic(predicates, ..) = target.kind()
            && let Some(principal) = predicates.principal_def_id()
            && any_item(self.tcx, Some(principal), "Any")
        {
            self.found.push(source);
        }
        self.super_rvalue(rvalue, location);
    }
}
