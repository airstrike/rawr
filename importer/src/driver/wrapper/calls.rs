//! D1131.1's record of each call in a crate's generic bodies, read from
//! rustc's type check before monomorphization: per call, the callee's
//! identity, the generic arguments it takes written in the body's own
//! parameters, and the receiver as adjusted. A crate whose manifest
//! directory [`ROOTS`] names is checked in this process and its record is
//! written to the file named beside it, which the caller keys by the
//! crate's Merkle key (D1126.2).
//!
//! A row is one line of tab-separated fields:
//! `caller callee arguments receiver opaques`, where `caller` and `callee`
//! are each a definition's path and its span's start, `arguments` the
//! callee's generic arguments, comma-separated, `receiver` the method
//! call's adjusted receiver, empty for a path call, and `opaques` the
//! identity of each opaque type the arguments or the receiver name.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use rustc_hir::def::DefKind;
use rustc_hir::intravisit::{self, Visitor};
use rustc_middle::hir::nested_filter;
use rustc_middle::ty::{self, TyCtxt};
use rustc_span::def_id::DefId;

/// The variable that names, one per line, the manifest directory of each
/// crate whose calls are recorded and the file its record goes to,
/// separated by a tab.
pub(super) const ROOTS: &str = "RAWR_IMPORT_CALLS";

/// The file the record of the crate at `manifest` goes to, when `roots`
/// names one.
pub(super) fn file(roots: &str, manifest: &std::path::Path) -> Option<std::path::PathBuf> {
    roots.lines().find_map(|line| {
        let (root, file) = line.split_once('\t')?;
        (std::path::Path::new(root) == manifest).then(|| std::path::PathBuf::from(file))
    })
}

/// The record of the crate `tcx` checks, as its file holds it.
pub(super) fn recorded(tcx: TyCtxt<'_>) -> String {
    let mut rows = BTreeSet::new();
    for owner in tcx.hir_body_owners() {
        let def_id = owner.to_def_id();
        if tcx.typeck_root_def_id(def_id) != def_id
            || !matches!(tcx.def_kind(def_id), DefKind::Fn | DefKind::AssocFn)
            || !tcx.generics_of(def_id).requires_monomorphization(tcx)
        {
            continue;
        }
        let mut calls = Calls {
            tcx,
            results: tcx.typeck(owner),
            caller: identity(tcx, def_id),
            rows: &mut rows,
        };
        calls.visit_body(tcx.hir_body_owned_by(owner));
    }
    let mut text = String::new();
    for row in &rows {
        let _ = writeln!(text, "{row}");
    }
    text
}

/// A definition's path from its crate's root, as it is declared, never
/// through a re-export, and its span's start, which tells an impl's
/// members apart from another impl's of the same path.
fn identity(tcx: TyCtxt<'_>, def_id: DefId) -> String {
    let span = tcx.def_span(def_id);
    let at = tcx.sess.source_map().lookup_char_pos(span.lo());
    format!(
        "{}{}@{}:{}:{}",
        tcx.crate_name(def_id.krate),
        tcx.def_path(def_id).to_string_no_crate_verbose(),
        at.file.name.prefer_remapped_unconditionally(),
        at.line,
        at.col_display + 1
    )
}

fn written<T: std::fmt::Display>(value: T) -> String {
    ty::print::with_crate_prefix!(ty::print::with_no_trimmed_paths!(value.to_string()))
}

/// The calls of one generic body and its closures.
struct Calls<'tcx, 'r> {
    tcx: TyCtxt<'tcx>,
    results: &'tcx ty::TypeckResults<'tcx>,
    caller: String,
    rows: &'r mut BTreeSet<String>,
}

impl<'tcx> Visitor<'tcx> for Calls<'tcx, '_> {
    type NestedFilter = nested_filter::OnlyBodies;

    fn maybe_tcx(&mut self) -> TyCtxt<'tcx> {
        self.tcx
    }

    fn visit_expr(&mut self, expr: &'tcx rustc_hir::Expr<'tcx>) {
        let call = match expr.kind {
            // A path's type is the function item at its arguments, as a
            // `for` loop's `Iterator::next`, a lang item, has no others.
            rustc_hir::ExprKind::Path(_) => match self.results.node_type_opt(expr.hir_id) {
                Some(ty) => match *ty.kind() {
                    ty::FnDef(def_id, args) => Some((def_id, args, None)),
                    _ => None,
                },
                None => None,
            },
            rustc_hir::ExprKind::MethodCall(_, receiver, ..) => self
                .results
                .type_dependent_def_id(expr.hir_id)
                .map(|def_id| {
                    (
                        def_id,
                        self.results.node_args(expr.hir_id),
                        Some(self.results.expr_ty_adjusted(receiver)),
                    )
                }),
            // An overloaded operator, index or deref selects its trait's
            // member at the operand's type.
            _ => self
                .results
                .type_dependent_def_id(expr.hir_id)
                .map(|def_id| (def_id, self.results.node_args(expr.hir_id), None)),
        };
        if let Some((callee, args, receiver)) = call {
            let arguments = args
                .iter()
                .filter(|argument| argument.as_region().is_none())
                .map(written)
                .collect::<Vec<_>>()
                .join(", ");
            // Each opaque type the call is made at, by its identity, which
            // its written bounds don't give (D1131.3).
            let mut opaques = BTreeSet::new();
            for part in args
                .iter()
                .chain(receiver.map(Into::into))
                .flat_map(|argument| argument.walk())
            {
                if let ty::GenericArgKind::Type(ty) = part.kind()
                    && let ty::Alias(_, alias) = ty.kind()
                    && let ty::AliasTyKind::Opaque { def_id } = alias.kind
                {
                    opaques.insert(identity(self.tcx, def_id));
                }
            }
            self.rows.insert(format!(
                "{}\t{}\t{arguments}\t{}\t{}",
                self.caller,
                identity(self.tcx, callee),
                receiver.map(written).unwrap_or_default(),
                opaques.into_iter().collect::<Vec<_>>().join(", ")
            ));
        }
        intravisit::walk_expr(self, expr);
    }
}
