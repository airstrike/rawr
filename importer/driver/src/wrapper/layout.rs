//! rustc's layout of each struct a runner's root binds a private field of
//! (D1197.3): the root names each such field to the runtime's
//! `bind_running::<P, F>(owner, field)`, through its floor's macro, and
//! this crate's compile records `layout_of` of each `P`'s struct under the
//! key `owner` the call gives, with every field's offset, size, alignment,
//! drop and family. The floor's build joins the records under its digest
//! (`rawr-floor.layout`, the runtime's `scope::layout`).
//!
//! A record is one `type` line and a `field` line per field, columns apart
//! by tabs, as the runtime reads them after the file's header:
//!
//! ```text
//! type  <key>  <family>  <name>  <size>  <align>  <drops>
//! field  <name>  <offset>  <size>  <align>  <needs drop>  <family>
//! ```
//!
//! A struct is its own family, spelled as its key: one that carries no
//! lifetime is bound as `Fixed<T>`, and one that carries one as the family
//! the runner declares for it, whose `Of<'static>` this compile lays out
//! (`at_static`).
//! A field's family is its type as `type_name` spells it, which is the key
//! of each type the runtime binds by name, as `u64` or
//! `alloc::string::String`. Only a struct rustc lays out whole, sized and
//! not packed, is recorded: a packed field's offset is no place.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use rustc_hir::intravisit::{self, Visitor};
use rustc_middle::ty::layout::{LayoutCx, LayoutOf};
use rustc_middle::ty::{self, Ty, TyCtxt, TypeVisitableExt as _};
use rustc_span::def_id::DefId;

/// The variable that names the manifest directory of the crate whose
/// compile records layouts, and the file it writes them to, apart by a
/// tab.
pub(super) const VARIABLE: &str = crate::record::LAYOUT;

/// The runtime's function a binding calls.
const BIND: &str = "bind_running";

/// The runtime's crate.
const RUNTIME: &str = "rawr_runtime";

/// The file the compile of the crate at `manifest` writes its records to,
/// when [`VARIABLE`] names the crate.
pub(super) fn named(manifest: &std::path::Path) -> Option<std::path::PathBuf> {
    let value = std::env::var(VARIABLE).ok()?;
    let (root, file) = value.split_once('\t')?;
    (std::path::Path::new(root) == manifest).then(|| std::path::PathBuf::from(file))
}

/// The records of every struct the crate `tcx` compiles binds a field of,
/// one per key, in the key's order.
pub(super) fn recorded(tcx: TyCtxt<'_>) -> String {
    let mut found = Bindings {
        tcx,
        typeck: None,
        owners: BTreeMap::new(),
    };
    for owner in tcx.hir_body_owners() {
        found.typeck = Some(tcx.typeck(owner));
        intravisit::Visitor::visit_body(&mut found, tcx.hir_body_owned_by(owner));
    }
    let mut text = String::new();
    for (key, ty) in &found.owners {
        if let Some(record) = record(tcx, key, *ty) {
            text.push_str(&record);
        }
    }
    text
}

/// The structs a crate's bodies bind fields of, by the key each binding
/// gives.
struct Bindings<'tcx> {
    tcx: TyCtxt<'tcx>,
    typeck: Option<&'tcx ty::TypeckResults<'tcx>>,
    owners: BTreeMap<String, Ty<'tcx>>,
}

impl<'tcx> Visitor<'tcx> for Bindings<'tcx> {
    fn visit_expr(&mut self, expr: &'tcx rustc_hir::Expr<'tcx>) {
        if let rustc_hir::ExprKind::Call(callee, arguments) = expr.kind
            && let rustc_hir::ExprKind::Path(rustc_hir::QPath::Resolved(None, path)) = callee.kind
            && path
                .res
                .opt_def_id()
                .is_some_and(|def_id| bind(self.tcx, def_id))
            && let Some(first) = arguments.first()
            && let rustc_hir::ExprKind::Lit(literal) = first.kind
            && let rustc_ast::LitKind::Str(key, _) = literal.node
            && let Some(typeck) = self.typeck
            && let Some(family) = typeck.node_args(callee.hir_id).types().next()
            && let Some(owner) =
                fixed(self.tcx, family).or_else(|| at_static(self.tcx, path.res.def_id(), family))
        {
            self.owners.entry(key.to_string()).or_insert(owner);
        }
        intravisit::walk_expr(self, expr);
    }
}

/// Whether `def_id` is the runtime's `scope::layout::bind_running`.
fn bind(tcx: TyCtxt<'_>, def_id: DefId) -> bool {
    tcx.crate_name(def_id.krate).as_str() == RUNTIME
        && tcx
            .opt_item_name(def_id)
            .is_some_and(|name| name.as_str() == BIND)
}

/// The type `T` of the family `Fixed<T>`, the family of a type that
/// carries no lifetime: none for another family.
fn fixed<'tcx>(tcx: TyCtxt<'tcx>, family: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let ty::Adt(definition, arguments) = family.kind() else {
        return None;
    };
    if tcx.item_name(definition.did()).as_str() != "Fixed" {
        return None;
    }
    let ty = arguments.types().next()?;
    (!ty.has_param() && !ty.has_infer() && !ty.has_escaping_bound_vars()).then_some(ty)
}

/// `<family as Family>::Of<'static>`, for the family a runner declares for
/// a type that carries a lifetime, as `Of<'x> = Shell<'x, __RawrClass>`:
/// the struct at an instance whose lifetimes change no layout. The trait
/// is the bound of `bind`'s first parameter. None when it doesn't
/// normalize to a type with no parameters.
fn at_static<'tcx>(tcx: TyCtxt<'tcx>, bind: DefId, family: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let bound = crate::compat::own_clauses(tcx, bind)
        .iter()
        .find_map(|(clause, _)| {
            clause
                .as_trait_clause()
                .filter(|bound| tcx.item_name(bound.def_id()).as_str() == "Family")
        })?
        .def_id();
    let of = tcx
        .associated_items(bound)
        .in_definition_order()
        .find(|item| item.is_type() && item.name().as_str() == "Of")?
        .def_id;
    let projection = Ty::new_projection(
        tcx,
        ty::IsRigid::No,
        of,
        [
            ty::GenericArg::from(family),
            ty::GenericArg::from(tcx.lifetimes.re_static),
        ],
    );
    let ty = tcx
        .try_normalize_erasing_regions(
            ty::TypingEnv::fully_monomorphized(),
            ty::Unnormalized::new(projection),
        )
        .ok()?;
    (!ty.has_param() && !ty.has_aliases() && !ty.has_infer()).then_some(ty)
}

/// The record of the struct `ty` under `key`: none for a type that is no
/// struct, or one rustc can't lay out whole.
fn record<'tcx>(tcx: TyCtxt<'tcx>, key: &str, ty: Ty<'tcx>) -> Option<String> {
    let ty::Adt(definition, _) = ty.kind() else {
        return None;
    };
    if !definition.is_struct() || definition.repr().packed() {
        return None;
    }
    let typing_env = ty::TypingEnv::fully_monomorphized();
    let ty = tcx.erase_and_anonymize_regions(ty);
    let cx = LayoutCx::new(tcx, typing_env);
    let layout = cx.layout_of(ty).ok()?;
    if layout.is_unsized() {
        return None;
    }
    let drops = if !ty.needs_drop(tcx, typing_env) {
        "none"
    } else if definition.destructor(tcx).is_some() {
        "own"
    } else {
        "fields"
    };
    let mut text = String::new();
    writeln!(
        text,
        "type\t{key}\t{key}\t{}\t{}\t{}\t{drops}",
        rustc_const_eval::util::type_name(tcx, ty),
        layout.size.bytes(),
        crate::compat::alignment(layout.align).bytes()
    )
    .ok()?;
    for (index, field) in definition.non_enum_variant().fields.iter().enumerate() {
        let own = layout.field(&cx, index);
        writeln!(
            text,
            "field\t{}\t{}\t{}\t{}\t{}\t{}",
            field.name,
            layout.fields.offset(index).bytes(),
            own.size.bytes(),
            crate::compat::alignment(own.align).bytes(),
            u8::from(own.ty.needs_drop(tcx, typing_env)),
            rustc_const_eval::util::type_name(tcx, own.ty)
        )
        .ok()?;
    }
    Some(text)
}
