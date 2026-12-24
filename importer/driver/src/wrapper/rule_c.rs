//! D1125.8's measurement of rule C, read from rustc's instances: each use
//! the program makes of a crate generic at one of its own types, walked as
//! monomorphization walks it (D1125.3: callees, `dyn` vtables at unsizing,
//! drop glue and consts), with what each of rule C's tests flags in that
//! closure. The program's own types stand where the class stand-in would
//! (D1125.1).
//!
//! - **Identity**: `type_id` at a type that holds a program type, as
//!   `TypeId::of`, `Any` and `Tag::of` reach it. `type_name` is not one
//!   (D1125.6).
//! - **Valueless** (test a): a trait member called at a program type that
//!   takes no value holding it (`Default::default`, `From::from` into it),
//!   or an associated const read at one.
//! - **Const**: a const block or a const item of a crate evaluated at a
//!   program type whose body reads the layout or the identity of a type
//!   that holds one, or a value made from none (D1137.3). A const that
//!   reads neither, as `Proxy::<Message>::MAX_SIZE = 100`, has one value
//!   at every type.
//! - **Layout**, reported apart and never a flag: a layout read (`size_of`,
//!   `needs_drop`, std's own consts) at a program type, as every
//!   allocation of one makes. Native code that holds class values reads
//!   the class's layout throughout, so such a read agrees.
//! - **Selection** (test b): a trait member called at a program type that
//!   selects an impl other than the program's own, as a blanket impl.
//!
//! The program writes `RAWR_RULE_C`'s file: one line per use, its flags
//! and its path, and the counts last.

use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use rustc_hir::def::DefKind;
use rustc_middle::mir::{self, visit::Visitor as _};
use rustc_middle::ty::{self, Instance, Ty, TyCtxt};
use rustc_span::def_id::DefId;

/// The variable that names the measurement's file.
pub(super) const OUT: &str = "RAWR_RULE_C";

/// What rule C's tests flag in one use's closure, each by the first
/// item that flags it.
#[derive(Clone, Default)]
struct Flags {
    identity: Option<String>,
    valueless: Option<String>,
    constant: Option<String>,
    selection: Option<String>,
    layout: Option<String>,
    /// How many instances the closure holds.
    walked: usize,
}

impl Flags {
    fn tests(&self) -> [&Option<String>; 5] {
        [
            &self.identity,
            &self.valueless,
            &self.constant,
            &self.selection,
            &self.layout,
        ]
    }

    fn join(&mut self, other: Self) {
        for (known, found) in [
            (&mut self.identity, other.identity),
            (&mut self.valueless, other.valueless),
            (&mut self.constant, other.constant),
            (&mut self.selection, other.selection),
            (&mut self.layout, other.layout),
        ] {
            if known.is_none() {
                *known = found;
            }
        }
        self.walked = self.walked.max(other.walked);
    }
}

/// Flags `test` by `why`, when nothing flagged it before.
fn flag(test: &mut Option<String>, why: impl FnOnce() -> String) {
    if test.is_none() {
        *test = Some(why());
    }
}

/// The measurement of the crate `tcx` checks, as its file holds it.
pub(super) fn measured(tcx: TyCtxt<'_>) -> String {
    let mut uses = BTreeMap::<String, Flags>::new();
    for owner in tcx.hir_body_owners() {
        let def_id = owner.to_def_id();
        if !matches!(
            tcx.def_kind(def_id),
            DefKind::Fn | DefKind::AssocFn | DefKind::Closure
        ) || tcx
            .generics_of(tcx.typeck_root_def_id(def_id))
            .requires_monomorphization(tcx)
        {
            continue;
        }
        let body = tcx.optimized_mir(def_id);
        for (callee, args) in callees(tcx, body) {
            if callee.is_local() || !holds_program_type(args) {
                continue;
            }
            let Ok(Some(instance)) =
                Instance::try_resolve(tcx, ty::TypingEnv::fully_monomorphized(), callee, args)
            else {
                continue;
            };
            if instance.def_id().is_local() {
                continue;
            }
            let name = tcx.def_path_str(instance.def_id());
            let flags = Closure::of(tcx, instance);
            uses.entry(name).or_default().join(flags);
        }
    }
    let mut text = String::new();
    let mut counts = [0_usize; 6];
    for (name, flags) in &uses {
        let tests = flags.tests();
        let mut letters = String::new();
        let mut why = String::new();
        for (test, letter) in tests.iter().zip(['i', 'a', 'k', 'b', 'l']) {
            letters.push(if test.is_some() { letter } else { '-' });
            if let Some(item) = test {
                let _ = write!(why, "\t{letter}: {item}");
            }
        }
        let _ = writeln!(text, "{letters}\t{}\t{name}{why}", flags.walked);
        for (count, test) in counts.iter_mut().zip(tests) {
            *count += usize::from(test.is_some());
        }
        counts[5] += usize::from(tests[..4].iter().any(|test| test.is_some()));
    }
    let _ = writeln!(
        text,
        "uses {}, identity {}, valueless {}, const {}, selection {}, flagged {}, layout {}",
        uses.len(),
        counts[0],
        counts[1],
        counts[2],
        counts[3],
        counts[5],
        counts[4]
    );
    text
}

/// Whether `ty` is a type the program defines, whole.
fn is_program_type(ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Adt(adt, _) if adt.did().is_local())
}

/// Whether `value` holds a type the program defines.
fn holds_program_type<'tcx>(value: impl ty::TypeVisitable<TyCtxt<'tcx>>) -> bool {
    struct Local;
    impl<'tcx> ty::TypeVisitor<TyCtxt<'tcx>> for Local {
        type Result = std::ops::ControlFlow<()>;
        fn visit_ty(&mut self, ty: Ty<'tcx>) -> Self::Result {
            let local = match ty.kind() {
                ty::Adt(adt, _) => adt.did().is_local(),
                ty::Closure(def_id, _) | ty::FnDef(def_id, _) => def_id.is_local(),
                _ => false,
            };
            if local {
                return std::ops::ControlFlow::Break(());
            }
            ty::TypeSuperVisitable::super_visit_with(&ty, self)
        }
    }
    value.visit_with(&mut Local).is_break()
}

/// Whether the program's impl `impl_` of `trait_def` stops being selected
/// once its program types are one class (D1125.2b): its header names a
/// program type twice or more, as `impl From<Message> for Wrapper` does,
/// which at the class is `From<Class> for Class`, and another crate has a
/// blanket impl of the trait, as the reflexive `impl<T> From<T> for T`,
/// that the class then selects instead of the forwarder.
fn collapses(tcx: TyCtxt<'_>, trait_def: DefId, impl_: DefId) -> bool {
    if !impl_.is_local() {
        return false;
    }
    let Some(header) = tcx.impl_opt_trait_ref(impl_) else {
        return false;
    };
    let header = header.instantiate_identity().skip_norm_wip();
    let named = header
        .args
        .types()
        .flat_map(|ty| ty.walk())
        .filter(|part| {
            matches!(
                part.kind(),
                ty::GenericArgKind::Type(ty) if matches!(ty.kind(), ty::Adt(adt, _) if adt.did().is_local())
            )
        })
        .count();
    named >= 2
        && tcx
            .trait_impls_of(trait_def)
            .blanket_impls()
            .iter()
            .any(|blanket| !blanket.is_local())
}

/// Whether `def_id` is `core::any::type_name`.
fn type_name(tcx: TyCtxt<'_>, def_id: DefId) -> bool {
    tcx.crate_name(def_id.krate).as_str() == "core"
        && tcx
            .opt_item_name(def_id)
            .is_some_and(|name| name.as_str() == "type_name")
        && tcx
            .opt_parent(def_id)
            .and_then(|parent| tcx.opt_item_name(parent))
            .is_some_and(|name| name.as_str() == "any")
}

/// Each function `body` calls or names, at its arguments there.
fn callees<'tcx>(tcx: TyCtxt<'tcx>, body: &mir::Body<'tcx>) -> Vec<(DefId, ty::GenericArgs<'tcx>)> {
    let mut found = Vec::new();
    for block in body.basic_blocks.iter() {
        if let mir::TerminatorKind::Call { func, .. } = &crate::compat::terminator(block).kind
            && let ty::FnDef(def_id, args) = *crate::compat::kind(func.ty(body, tcx))
        {
            found.push((def_id, args.skip_binder()));
        }
    }
    found
}

/// One use's closure, walked at its instance's arguments.
struct Closure<'tcx> {
    tcx: TyCtxt<'tcx>,
    queue: Vec<Instance<'tcx>>,
    seen: HashSet<Instance<'tcx>>,
    flags: Flags,
}

impl<'tcx> Closure<'tcx> {
    fn of(tcx: TyCtxt<'tcx>, instance: Instance<'tcx>) -> Flags {
        let mut closure = Self {
            tcx,
            queue: vec![instance],
            seen: HashSet::new(),
            flags: Flags::default(),
        };
        while let Some(instance) = closure.queue.pop() {
            if closure.seen.insert(instance) {
                closure.body(instance);
            }
        }
        closure.flags.walked = closure.seen.len();
        closure.flags
    }

    /// The layout or identity read at a program type that the const
    /// `def_id`'s body makes at `args`, walked with what it calls (D1137.3):
    /// only such a read gives the const another value at the class. A
    /// trivial const, as `100`, is kept as its value in place of a body:
    /// it has that value at every type.
    fn constant(tcx: TyCtxt<'tcx>, def_id: DefId, args: ty::GenericArgs<'tcx>) -> Option<String> {
        if tcx.trivial_const(def_id).is_some() {
            return None;
        }
        let mut closure = Self {
            tcx,
            queue: Vec::new(),
            seen: HashSet::new(),
            flags: Flags::default(),
        };
        let body = tcx.mir_for_ctfe(def_id);
        // A body whose types rustc can't normalize here may read anything,
        // so the const keeps a value per class.
        let Ok(body) = Instance::new_raw(def_id, args)
            .try_instantiate_mir_and_normalize_erasing_regions(
                tcx,
                ty::TypingEnv::fully_monomorphized(),
                ty::EarlyBinder::bind(tcx, body.clone()),
            )
        else {
            return Some(tcx.def_path_str(def_id));
        };
        Reader {
            closure: &mut closure,
            body: &body,
        }
        .visit_body(&body);
        while let Some(instance) = closure.queue.pop() {
            if closure.seen.insert(instance) {
                closure.body(instance);
            }
        }
        let flags = closure.flags;
        flags
            .identity
            .or(flags.layout)
            .or(flags.constant)
            .or(flags.valueless)
    }

    /// Reads `instance`'s body, when rustc has one for it here.
    fn body(&mut self, instance: Instance<'tcx>) {
        let tcx = self.tcx;
        if let ty::InstanceKind::Item(def_id) = instance.def
            && !tcx.is_mir_available(def_id)
        {
            return;
        }
        if matches!(
            instance.def,
            ty::InstanceKind::Intrinsic(_) | ty::InstanceKind::Virtual(..)
        ) {
            return;
        }
        let body = tcx.instance_mir(instance.def);
        // A body whose types rustc can't normalize here, as an `async fn`'s
        // future's `Output`, may read anything: it is flagged as reading
        // its types' identity.
        let Ok(body) = instance.try_instantiate_mir_and_normalize_erasing_regions(
            tcx,
            ty::TypingEnv::fully_monomorphized(),
            ty::EarlyBinder::bind(tcx, body.clone()),
        ) else {
            self.flags
                .identity
                .get_or_insert_with(|| tcx.def_path_str(instance.def_id()));
            return;
        };
        let mut reader = Reader {
            closure: self,
            body: &body,
        };
        reader.visit_body(&body);
    }

    /// A call of `def_id` at `args`, concrete.
    fn call(&mut self, def_id: DefId, args: ty::GenericArgs<'tcx>, inputs: &[Ty<'tcx>]) {
        let tcx = self.tcx;
        if !holds_program_type(args) {
            // Native code's, whatever the program's types are.
            return;
        }
        if crate::compat::intrinsic(tcx, def_id).is_some_and(|name| name.as_str() == "type_id") {
            flag(&mut self.flags.identity, || {
                tcx.def_path_str_with_args(def_id, args)
            });
            return;
        }
        // A best-effort diagnostic, not an identity (D1125.6).
        let named = crate::compat::intrinsic(tcx, def_id)
            .is_some_and(|name| name.as_str() == "type_name")
            || type_name(tcx, def_id);
        if named {
            return;
        }
        if let Some(intrinsic) = crate::compat::intrinsic(tcx, def_id)
            && matches!(
                intrinsic.as_str(),
                "size_of" | "align_of" | "size_of_val" | "align_of_val" | "needs_drop"
            )
        {
            flag(&mut self.flags.layout, || {
                tcx.def_path_str_with_args(def_id, args)
            });
            return;
        }
        let trait_member = tcx.trait_of_assoc(def_id);
        if trait_member.is_some()
            && is_program_type(args.type_at(0))
            && !inputs.iter().any(|input| holds_program_type(*input))
        {
            flag(&mut self.flags.valueless, || {
                tcx.def_path_str_with_args(def_id, args)
            });
        }
        let Ok(Some(instance)) =
            Instance::try_resolve(tcx, ty::TypingEnv::fully_monomorphized(), def_id, args)
        else {
            return;
        };
        if let Some(trait_def) = trait_member
            && let ty::InstanceKind::Item(item) = instance.def
            && let Some(impl_) = tcx.impl_of_assoc(item)
            && collapses(tcx, trait_def, impl_)
        {
            flag(&mut self.flags.selection, || {
                format!(
                    "{} by {}",
                    tcx.def_path_str_with_args(def_id, args),
                    tcx.def_path_str(impl_)
                )
            });
        }
        if !instance.def_id().is_local() {
            self.queue.push(instance);
        }
    }
}

/// Reads one instance's body.
struct Reader<'c, 'tcx, 'b> {
    closure: &'c mut Closure<'tcx>,
    body: &'b mir::Body<'tcx>,
}

impl<'tcx> mir::visit::Visitor<'tcx> for Reader<'_, 'tcx, '_> {
    fn visit_terminator(&mut self, terminator: &mir::Terminator<'tcx>, location: mir::Location) {
        let tcx = self.closure.tcx;
        match &terminator.kind {
            mir::TerminatorKind::Call { func, args, .. } => {
                if let ty::FnDef(def_id, call_args) = *crate::compat::kind(func.ty(self.body, tcx))
                {
                    let inputs = args
                        .iter()
                        .map(|argument| argument.node.ty(self.body, tcx))
                        .collect::<Vec<_>>();
                    self.closure.call(def_id, call_args.skip_binder(), &inputs);
                }
            }
            mir::TerminatorKind::Drop { place, .. } => {
                let ty = place.ty(self.body, tcx).ty;
                if holds_program_type(ty) {
                    let glue = Instance::resolve_drop_glue(tcx, ty);
                    self.closure.queue.push(glue);
                }
            }
            _ => {}
        }
        self.super_terminator(terminator, location);
    }

    fn visit_rvalue(&mut self, rvalue: &mir::Rvalue<'tcx>, location: mir::Location) {
        let tcx = self.closure.tcx;
        if let mir::Rvalue::Cast(
            mir::CastKind::PointerCoercion(ty::adjustment::PointerCoercion::Unsize, _),
            operand,
            target,
        ) = rvalue
        {
            let source = operand.ty(self.body, tcx);
            if holds_program_type(source)
                && let (Some(source), Some(target)) =
                    (source.builtin_deref(true), target.builtin_deref(true))
                && let ty::Dynamic(predicates, ..) = target.kind()
                && let Some(principal) = predicates.principal()
            {
                let trait_ref =
                    tcx.instantiate_bound_regions_with_erased(principal.with_self_ty(tcx, source));
                for entry in tcx.vtable_entries(trait_ref) {
                    if let ty::VtblEntry::Method(instance) = entry {
                        self.closure.queue.push(*instance);
                    }
                }
            }
        }
        self.super_rvalue(rvalue, location);
    }

    fn visit_const_operand(&mut self, constant: &mir::ConstOperand<'tcx>, location: mir::Location) {
        let tcx = self.closure.tcx;
        // A const of `type_name` inlined here is a diagnostic's (D1125.6).
        if let mir::Const::Unevaluated(unevaluated, _) = constant.const_
            && unevaluated.promoted.is_none()
            && holds_program_type(unevaluated.args)
            && !type_name(tcx, tcx.typeck_root_def_id(unevaluated.def))
        {
            let standard = matches!(
                tcx.crate_name(unevaluated.def.krate).as_str(),
                "core" | "alloc" | "std"
            );
            match tcx.def_kind(unevaluated.def) {
                _ if standard => flag(&mut self.closure.flags.layout, || {
                    tcx.def_path_str_with_args(unevaluated.def, unevaluated.args)
                }),
                DefKind::AssocConst { .. }
                    if (tcx.trait_of_assoc(unevaluated.def).is_some()
                        || tcx.trait_impl_of_assoc(unevaluated.def).is_some())
                        && is_program_type(unevaluated.args.type_at(0)) =>
                {
                    flag(&mut self.closure.flags.valueless, || {
                        tcx.def_path_str_with_args(unevaluated.def, unevaluated.args)
                    });
                }
                DefKind::Const | DefKind::AssocConst | DefKind::AnonConst => {
                    if let Some(read) = Closure::constant(tcx, unevaluated.def, unevaluated.args) {
                        flag(&mut self.closure.flags.constant, || {
                            format!(
                                "{} by {read}",
                                tcx.def_path_str_with_args(unevaluated.def, unevaluated.args)
                            )
                        });
                    }
                }
                _ => {}
            }
        }
        self.super_const_operand(constant, location);
    }
}
