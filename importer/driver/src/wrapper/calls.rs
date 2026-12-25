//! D1131.1's record of each call in a crate's generic bodies, and in its
//! concrete bodies no other crate reaches (D1197.2), read from
//! rustc's type check before monomorphization: per call, the callee's
//! identity, the generic arguments it takes written in the body's own
//! parameters, and the receiver as adjusted. A crate whose manifest
//! directory [`crate::record::CALLS`] names is checked in this process and its record is
//! written beside its `.rmeta` ([`crate::record::calls_beside`]), as D866's record is, so a
//! replayed check keeps it; the caller copies it into the crate's cell,
//! keyed by its Merkle key (D1126.2, D1132.2).
//!
//! A row is one line of tab-separated fields:
//! `caller callee arguments receiver opaques`, where `caller` and `callee`
//! are each a definition's path and its span's start in its crate's own
//! files, `arguments` the callee's generic arguments, comma-separated,
//! `receiver` the method call's adjusted receiver, empty for a path call,
//! and `opaques` the identity of each opaque type the arguments or the
//! receiver name.
//!
//! The same pass records each touch of a type's structure the bodies make
//! (D1157.1), as a row that starts with [`crate::record::TOUCH`]: `+
//! caller kind type arguments member`, where `type` is the struct's or
//! enum's definition as `callee` is, `arguments` its generic arguments
//! written in the body's own parameters, and `member` the field's or
//! variant's name. A struct literal's `..base` is a `field` touch of each
//! field the literal doesn't name, which it reads out of `base`. A `trait`
//! touch is a call of a trait's member at a concrete type, its member the
//! trait's path and the member's name. An `inherent` touch is a call of
//! a concrete type's own member that takes no generic argument, its
//! member the member's name. An `unsize` touch is a coercion of a value of
//! the type to a crate trait's object, its member the pointer it is behind
//! (`&`, `&mut`, or the name of the struct that owns it, as `Box`) and the
//! trait's path, apart by a space: only code compiled for the type makes
//! its vtable. A body
//! run from source that touches a type the runner holds natively needs
//! that type's structural rows, which only code compiled for the type
//! has.
//!
//! An `identity` touch, with no member, is a concrete type whose `TypeId`
//! a body's call at concrete arguments observes through its closure
//! (`identity`, D1191.2), in a generic body or a concrete one: the floor
//! exports that type's real id, which a body run from source reads.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use rustc_hir::def::{CtorOf, DefKind, Res};
use rustc_hir::intravisit::{self, Visitor};
use rustc_middle::hir::nested_filter;
use rustc_middle::ty::{self, TyCtxt, TypeVisitableExt as _};
use rustc_span::def_id::DefId;

/// The variable a unit of the crate at `manifest` tracks in its env
/// dep-info and its value, when [`record::CALLS`] names the crate.
pub(super) fn named(manifest: &std::path::Path) -> Option<(&'static str, String)> {
    let roots = std::env::var(crate::record::CALLS).ok()?;
    roots
        .lines()
        .any(|root| std::path::Path::new(root) == manifest)
        .then(|| {
            let value = std::env::var(crate::record::CALLS_ENTRY).unwrap_or_default();
            (crate::record::CALLS_ENTRY, value)
        })
}

/// The record of the crate `tcx` checks, as its file holds it.
pub(super) fn recorded(tcx: TyCtxt<'_>) -> String {
    let mut rows = BTreeSet::new();
    let mut sites = super::identity::Sites::new(tcx);
    for owner in tcx.hir_body_owners() {
        let def_id = owner.to_def_id();
        if tcx.typeck_root_def_id(def_id) != def_id
            || !matches!(tcx.def_kind(def_id), DefKind::Fn | DefKind::AssocFn)
        {
            continue;
        }
        let mut calls = Calls {
            tcx,
            results: tcx.typeck(owner),
            caller: identity(tcx, def_id),
            rows: &mut rows,
            sites: &mut sites,
            structural: false,
        };
        // A concrete body's own calls are native code's, but a module run
        // from source runs it too: only its identity sites are recorded.
        // One no other crate reaches runs from its source where its
        // crate's body calls it (D1197.2), as iced_core's `Receipt::new`
        // that `Bus::push` calls, so its touches of structure and the
        // literals it calls are recorded too: its `Receipt(Rc::new(()))`
        // needs the literal's row (#2810). Its other calls are made at
        // fixed types its crate's build compiled, as a generic body's are
        // not.
        if !tcx.generics_of(def_id).requires_monomorphization(tcx) {
            let args = ty::GenericArgs::identity_for_item(tcx, def_id);
            calls.identities(def_id, args);
            if !tcx.effective_visibilities(()).is_reachable(owner) {
                calls.structural = true;
                calls.visit_body(tcx.hir_body_owned_by(owner));
            }
            continue;
        }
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
    let at = start(tcx, tcx.def_span(def_id));
    // The file from the crate's own directory, where its root module's
    // file is, so a copy of the crate elsewhere names its calls alike
    // (D1132.3).
    let root = start(tcx, tcx.def_span(def_id.krate.as_def_id()));
    let file = at.file.name.prefer_remapped_unconditionally().to_string();
    let root = root.file.name.prefer_remapped_unconditionally().to_string();
    let base = std::path::Path::new(&root)
        .parent()
        .map(|directory| match directory.file_name() {
            Some(name) if name == "src" => directory.parent().unwrap_or(directory),
            _ => directory,
        })
        .unwrap_or(std::path::Path::new(""));
    let file = std::path::Path::new(&file)
        .strip_prefix(base)
        .map_or_else(|_| file.clone(), |relative| relative.display().to_string());
    format!(
        "{}{}@{file}:{}:{}",
        tcx.crate_name(def_id.krate),
        tcx.def_path(def_id).to_string_no_crate_verbose(),
        at.line,
        at.col_display + 1
    )
}

fn start(tcx: TyCtxt<'_>, span: rustc_span::Span) -> rustc_span::Loc {
    tcx.sess.source_map().lookup_char_pos(span.lo())
}

fn written<T: std::fmt::Display>(value: T) -> String {
    ty::print::with_crate_prefix!(ty::print::with_no_trimmed_paths!(value.to_string()))
}

/// `args` as a row writes them, its lifetimes left out.
fn arguments_of(args: ty::GenericArgs<'_>) -> String {
    args.iter()
        .filter(|argument| argument.as_region().is_none())
        .map(written)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The calls of one generic body and its closures.
struct Calls<'tcx, 'r> {
    tcx: TyCtxt<'tcx>,
    results: &'tcx ty::TypeckResults<'tcx>,
    caller: String,
    rows: &'r mut BTreeSet<String>,
    sites: &'r mut super::identity::Sites<'tcx>,
    /// Whether only the body's touches and the literals it calls are
    /// recorded, as a concrete body's no other crate reaches are.
    structural: bool,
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
                Some(ty) => match *crate::compat::kind(ty) {
                    ty::FnDef(def_id, args) => Some((def_id, args.skip_binder(), None)),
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
        self.touched(expr);
        self.unsized_to_object(expr);
        if let Some((callee, args, _)) = call {
            self.trait_called(callee, args);
            self.inherent_called(callee);
        }
        let call = call.filter(|(callee, ..)| {
            !self.structural || matches!(self.tcx.def_kind(*callee), DefKind::Ctor(..))
        });
        if let Some((callee, args, receiver)) = call {
            let arguments = arguments_of(args);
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
            self.identities(callee, args);
        }
        intravisit::walk_expr(self, expr);
    }

    fn visit_pat(&mut self, pat: &'tcx rustc_hir::Pat<'tcx>) {
        self.matched(pat);
        intravisit::walk_pat(self, pat);
    }
}

impl<'tcx> Calls<'tcx, '_> {
    /// The `identity` touch of each struct or enum whose `TypeId` the call
    /// of `callee` at `args` observes, when `args` are concrete.
    fn identities(&mut self, callee: DefId, args: ty::GenericArgs<'tcx>) {
        for observed in self.sites.observed(callee, args) {
            if let ty::Adt(adt, args) = *crate::compat::kind(observed) {
                self.touch("identity", adt.did(), args, "");
            }
        }
    }

    /// The touch row of `kind` of the struct or enum `adt` at `args`, at
    /// its `member`. A std type's structure is rawr's own, so it is never
    /// recorded.
    fn touch(&mut self, kind: &str, adt: DefId, args: ty::GenericArgs<'tcx>, member: &str) {
        if matches!(
            self.tcx.crate_name(adt.krate).as_str(),
            "core" | "alloc" | "std"
        ) {
            return;
        }
        let ty = identity(self.tcx, adt);
        self.row(kind, &ty, &arguments_of(args), member);
    }

    /// The touch row of `kind` of the type `ty` names, at `arguments`, at
    /// its `member`.
    fn row(&mut self, kind: &str, ty: &str, arguments: &str, member: &str) {
        self.rows.insert(format!(
            "{}\t{}\t{kind}\t{ty}\t{arguments}\t{member}",
            crate::record::TOUCH,
            self.caller,
        ));
    }

    /// The `trait` touch of a call of a trait's member at a concrete struct
    /// or enum, each of the call's type arguments that type, as
    /// `keyboard::Modifiers::default()` calls `<Modifiers as
    /// Default>::default`: its member is the trait's path and the member's
    /// name, so the floor binds the call through the trait from the record
    /// alone, where no source the crate index reads writes the type, as
    /// one a `macro_rules!` defines.
    fn trait_called(&mut self, callee: DefId, args: ty::GenericArgs<'tcx>) {
        let Some(trait_) = self.tcx.trait_of_assoc(callee) else {
            return;
        };
        if args.has_param() || args.has_infer() {
            return;
        }
        let mut types = args.iter().filter_map(|argument| argument.as_type());
        let Some(self_type) = types.next() else {
            return;
        };
        if types.any(|ty| ty != self_type) || args.len() != args.types().count() {
            return;
        }
        if let ty::Adt(adt, adt_args) = *crate::compat::kind(self_type) {
            let member = format!(
                "{}{}::{}",
                self.tcx.crate_name(trait_.krate),
                self.tcx.def_path(trait_).to_string_no_crate_verbose(),
                self.tcx.item_name(callee)
            );
            self.touch("trait", adt.did(), adt_args, &member);
        }
    }

    /// The `unsize` touch of each coercion of `expr`'s value, a pointer to a
    /// struct, an enum or a primitive, to a pointer to a crate trait's object, wherever the
    /// body writes it, as iced_widget's `ComboBox::operate` passes `&mut
    /// internal.editor.input` as `&mut dyn Focusable`: rustc records the
    /// coercion as an adjustment of the expression, and its call names only
    /// the object. A std trait's object is rawr's own.
    fn unsized_to_object(&mut self, expr: &'tcx rustc_hir::Expr<'tcx>) {
        let Some(mut from) = self.results.expr_ty_opt(expr) else {
            return;
        };
        for adjustment in self.results.expr_adjustments(expr) {
            let source = std::mem::replace(&mut from, adjustment.target);
            if !matches!(
                adjustment.kind,
                ty::adjustment::Adjust::Pointer(ty::adjustment::PointerCoercion::Unsize)
            ) {
                continue;
            }
            if let Some((pointer, value)) = self.pointee(source)
                && let Some((_, object)) = self.pointee(adjustment.target)
                && let ty::Dynamic(predicates, ..) = crate::compat::kind(object)
                && let Some(principal) = predicates.principal_def_id()
                && let krate = self.tcx.crate_name(principal.krate)
                && !matches!(krate.as_str(), "core" | "alloc" | "std")
            {
                let member = format!(
                    "{pointer} {krate}{}",
                    self.tcx.def_path(principal).to_string_no_crate_verbose()
                );
                // A std type's vtable for a crate's impl is compiled code's
                // too, as iced_core's `impl Text for String`, and so is a
                // number's, `bool`'s or `char`'s, which the row names bare.
                match *crate::compat::kind(value) {
                    ty::Adt(adt, args) => {
                        let written = identity(self.tcx, adt.did());
                        self.row("unsize", &written, &arguments_of(args), &member);
                    }
                    ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Float(_) => {
                        self.row("unsize", &written(value), "", &member);
                    }
                    _ => {}
                }
            }
        }
    }

    /// The pointer `ty` is, as an `unsize` touch writes it, and what it
    /// points to: `&T`, `&mut T`, or a struct that owns its first argument,
    /// as `Box<T>`, `Rc<T>` and `Arc<T>`, through a `Pin` of one.
    fn pointee(&self, ty: ty::Ty<'tcx>) -> Option<(String, ty::Ty<'tcx>)> {
        match *crate::compat::kind(ty) {
            ty::Ref(_, value, mutability) => Some((
                if mutability.is_mut() { "&mut" } else { "&" }.to_owned(),
                value,
            )),
            ty::Adt(adt, args) => {
                let value = args.types().next()?;
                if adt.is_pin() {
                    return self.pointee(value);
                }
                Some((self.tcx.item_name(adt.did()).to_string(), value))
            }
            _ => None,
        }
    }

    /// The `inherent` touch of a call of a member of a concrete struct's or
    /// enum's own impl that takes no generic argument, as iced_widget's
    /// `State::update` calls `keyboard::Modifiers::shift`: its member is
    /// the member's name, so the floor binds the call from the record
    /// alone, where no source the crate index reads writes the type, as one
    /// a `macro_rules!` defines. A concrete body's call is recorded too, as
    /// a body no other crate reaches runs from its source (D1197.2).
    fn inherent_called(&mut self, callee: DefId) {
        let tcx = self.tcx;
        if !matches!(tcx.def_kind(callee), DefKind::AssocFn)
            || tcx.generics_of(callee).requires_monomorphization(tcx)
        {
            return;
        }
        let parent = tcx.parent(callee);
        if !matches!(tcx.def_kind(parent), DefKind::Impl { of_trait: false }) {
            return;
        }
        let self_type = tcx.type_of(parent).instantiate_identity().skip_norm_wip();
        if let ty::Adt(adt, adt_args) = *crate::compat::kind(self_type) {
            let member = tcx.item_name(callee);
            self.touch("inherent", adt.did(), adt_args, member.as_str());
        }
    }

    /// The touch of `ty`, a struct or enum through any references, by its
    /// definition and arguments.
    fn touch_type(&mut self, kind: &str, ty: ty::Ty<'tcx>, member: &str) {
        if let ty::Adt(adt, args) = *crate::compat::kind(ty.peel_refs()) {
            self.touch(kind, adt.did(), args, member);
        }
    }

    /// What `expr` touches of a type's structure: a field it reads,
    /// borrows, lends or stores, a struct or variant it builds, and an
    /// enum it casts to its discriminant.
    fn touched(&mut self, expr: &'tcx rustc_hir::Expr<'tcx>) {
        match expr.kind {
            rustc_hir::ExprKind::Field(base, field) => {
                if let Some(ty) = self.results.expr_ty_adjusted_opt(base)
                    && let ty::Adt(adt, _) = ty.peel_refs().kind()
                    && adt.is_struct()
                {
                    self.touch_type("field", ty, field.name.as_str());
                }
            }
            rustc_hir::ExprKind::Struct(qpath, fields, tail) => {
                let Some(ty) = self.results.node_type_opt(expr.hir_id) else {
                    return;
                };
                match self.results.qpath_res(qpath, expr.hir_id) {
                    Res::Def(DefKind::Variant, variant) => {
                        let name = self.tcx.item_name(variant);
                        self.touch_type("variant", ty, name.as_str());
                    }
                    _ => self.touch_type("construct", ty, ""),
                }
                // `..base` reads each field the literal doesn't name out
                // of `base`, as iced_widget's `core::Text { content,
                // align_y, ..arrow }` reads `arrow.bounds` and the rest.
                if let rustc_hir::StructTailExpr::Base(_) = tail
                    && let ty::Adt(adt, _) = ty.kind()
                    && adt.is_struct()
                {
                    let named = fields
                        .iter()
                        .filter_map(|field| self.results.opt_field_index(field.hir_id))
                        .collect::<BTreeSet<_>>();
                    for (at, field) in adt.non_enum_variant().fields.iter_enumerated() {
                        if !named.contains(&at) {
                            self.touch_type("field", ty, field.name.as_str());
                        }
                    }
                }
            }
            // A tuple variant's or struct's constructor, or a unit
            // variant, named as a value.
            rustc_hir::ExprKind::Path(ref qpath) => {
                if let Res::Def(DefKind::Ctor(of, _), ctor) =
                    self.results.qpath_res(qpath, expr.hir_id)
                {
                    let args = self.results.node_args(expr.hir_id);
                    match of {
                        CtorOf::Variant => {
                            let variant = self.tcx.parent(ctor);
                            let name = self.tcx.item_name(variant);
                            self.touch("variant", self.tcx.parent(variant), args, name.as_str());
                        }
                        CtorOf::Struct => self.touch("construct", self.tcx.parent(ctor), args, ""),
                    }
                }
            }
            rustc_hir::ExprKind::Cast(operand, _) => {
                if let Some(ty) = self.results.expr_ty_opt(operand)
                    && let ty::Adt(adt, _) = ty.kind()
                    && adt.is_enum()
                {
                    self.touch_type("discriminant", ty, "");
                }
            }
            _ => {}
        }
    }

    /// What `pat` touches: the variant it tests or binds, and the fields a
    /// struct's pattern binds.
    fn matched(&mut self, pat: &'tcx rustc_hir::Pat<'tcx>) {
        let (qpath, hir_id) = match pat.kind {
            rustc_hir::PatKind::Struct(ref qpath, ..)
            | rustc_hir::PatKind::TupleStruct(ref qpath, ..) => (qpath, pat.hir_id),
            rustc_hir::PatKind::Expr(rustc_hir::PatExpr {
                kind: rustc_hir::PatExprKind::Path(qpath),
                hir_id,
                ..
            }) => (qpath, *hir_id),
            _ => return,
        };
        let Some(ty) = self.results.node_type_opt(pat.hir_id) else {
            return;
        };
        match self.results.qpath_res(qpath, hir_id) {
            Res::Def(DefKind::Variant, variant) => {
                let name = self.tcx.item_name(variant);
                self.touch_type("match", ty, name.as_str());
            }
            Res::Def(DefKind::Ctor(CtorOf::Variant, _), ctor) => {
                let name = self.tcx.item_name(self.tcx.parent(ctor));
                self.touch_type("match", ty, name.as_str());
            }
            // A struct's pattern binds its fields, as reads of them.
            _ => match pat.kind {
                rustc_hir::PatKind::Struct(_, fields, _) => {
                    for field in fields {
                        self.touch_type("field", ty, field.ident.name.as_str());
                    }
                }
                // Each of the struct's fields, as a `..` leaves out some
                // the pattern's own count doesn't place.
                rustc_hir::PatKind::TupleStruct(..) => {
                    if let ty::Adt(adt, _) = ty.peel_refs().kind() {
                        for at in 0..adt.non_enum_variant().fields.len() {
                            self.touch_type("field", ty, &at.to_string());
                        }
                    }
                }
                _ => {}
            },
        }
    }
}
