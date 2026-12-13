//! Each static rustc exported from the crates a runner's floor links, and
//! each private function it exported beside them (D1198.2), as the compile
//! of the runner's root sees them in their crates' metadata. A body rawr
//! runs from its crate's source reaches such a static at its symbol in the
//! floor, the crate's one instance, so compiled and interpreted code share
//! it. The floor's build joins the records under its digest
//! (`rawr-floor.statics`, the runtime's `place::exported`).
//!
//! Every line is one record, columns apart by tabs:
//!
//! ```text
//! static  <symbol>  <kind>  <mutable>  <freeze>  <deep>  <size>  <align>  <type>  <file>  <line>  <column>  <name>  <within>  <path>
//! function  <symbol>  <path>
//! ```
//!
//! - `<symbol>` is the symbol rustc gave the item in the floor, which the
//!   runtime looks up with `dlsym`.
//! - `<kind>` is `data`, or `tls` for a thread-local.
//! - `<mutable>` is `1` for a `static mut`. `<freeze>` is `1` when the type
//!   has no `UnsafeCell` of its own (`Freeze`), and `<deep>` when none is
//!   reachable through its references either.
//! - `<size>` and `<align>` are rustc's, in bytes, and `<type>` the type as
//!   `core::any::type_name` spells it in that build.
//! - `<file>`, `<line>` and `<column>` are where the static's name is
//!   written: the file's path as rustc read it, its line from 1 and its
//!   column in characters from 1. `<name>` is the name, and `<within>`
//!   the name of the function whose body declares it, `-` for a module's.
//! - `<path>` is the item's path as rustc prints it.
//!
//! A crate the sysroot holds, std's own, is not recorded: rawr runs none of
//! its bodies from source. A static whose name a macro wrote has no site of
//! its own, so it is recorded with none (`-` for the file).

use std::fmt;
use std::path::{Path, PathBuf};

use rustc_hir::def::DefKind;
use rustc_middle::middle::exported_symbols::{ExportedSymbol, SymbolExportKind};
use rustc_middle::ty::layout::{LayoutCx, LayoutOf};
use rustc_middle::ty::{self, Ty, TyCtxt};
use rustc_span::def_id::{CrateNum, DefId};

/// The file the root's compile writes its static records to, beside the
/// file its layout records go to.
pub(super) fn file(layouts: &Path) -> PathBuf {
    layouts.with_extension("statics")
}

/// The records of every static and private function exported from a crate
/// the compile `tcx` links, outside the sysroot, in each crate's order.
pub(super) fn recorded(tcx: TyCtxt<'_>) -> String {
    let mut text = String::new();
    for &cnum in tcx.crates(()) {
        if sysroot(tcx, cnum) {
            continue;
        }
        for (symbol, info) in tcx.exported_non_generic_symbols(cnum) {
            let ExportedSymbol::NonGeneric(def_id) = *symbol else {
                continue;
            };
            let record = match tcx.def_kind(def_id) {
                DefKind::Static { .. } => Static::of(tcx, def_id, info.kind).map(Record::Static),
                DefKind::Fn | DefKind::AssocFn if !tcx.visibility(def_id).is_public() => {
                    Some(Record::Function {
                        symbol: symbol_name(tcx, def_id),
                        path: tcx.def_path_str(def_id),
                    })
                }
                _ => None,
            };
            if let Some(record) = record {
                text.push_str(&record.to_string());
            }
        }
    }
    text
}

/// One line of the record.
enum Record {
    Static(Static),
    Function { symbol: String, path: String },
}

/// An exported static, as its line records it.
struct Static {
    symbol: String,
    thread_local: bool,
    mutable: bool,
    freeze: bool,
    deep: bool,
    size: u64,
    align: u64,
    type_name: String,
    site: Option<Site>,
    name: String,
    /// The function whose body declares it, when one does.
    within: Option<String>,
    path: String,
}

/// Where a static's name is written.
struct Site {
    file: PathBuf,
    line: usize,
    /// In characters, from 1.
    column: usize,
}

impl fmt::Display for Record {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static(record) => writeln!(f, "{record}"),
            Self::Function { symbol, path } => writeln!(f, "function\t{symbol}\t{path}"),
        }
    }
}

impl fmt::Display for Static {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let flag = u8::from;
        write!(
            f,
            "static\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t",
            self.symbol,
            if self.thread_local { "tls" } else { "data" },
            flag(self.mutable),
            flag(self.freeze),
            flag(self.deep),
            self.size,
            self.align,
            self.type_name
        )?;
        match &self.site {
            Some(site) => write!(f, "{}\t{}\t{}", site.file.display(), site.line, site.column)?,
            None => f.write_str("-\t0\t0")?,
        }
        let within = self.within.as_deref().unwrap_or("-");
        write!(f, "\t{}\t{within}\t{}", self.name, self.path)
    }
}

impl Static {
    /// The record of the exported static `def_id`, of `kind`: none for one
    /// rustc can't lay out whole.
    fn of(tcx: TyCtxt<'_>, def_id: DefId, kind: SymbolExportKind) -> Option<Self> {
        let typing_env = ty::TypingEnv::fully_monomorphized();
        let ty = tcx.type_of(def_id).instantiate_identity().skip_norm_wip();
        let ty = tcx.erase_and_anonymize_regions(ty);
        let layout = LayoutCx::new(tcx, typing_env).layout_of(ty).ok()?;
        if layout.is_unsized() {
            return None;
        }
        Some(Self {
            symbol: symbol_name(tcx, def_id),
            thread_local: kind == SymbolExportKind::Tls || tcx.is_thread_local_static(def_id),
            mutable: tcx.is_mutable_static(def_id),
            freeze: ty.is_freeze(tcx, typing_env),
            deep: deeply_immutable(tcx, ty, &mut Vec::new()),
            size: layout.size.bytes(),
            align: layout.align.bytes(),
            type_name: rustc_const_eval::util::type_name(tcx, ty),
            site: site(tcx, def_id),
            name: tcx.item_name(def_id).to_string(),
            within: within(tcx, def_id),
            path: tcx.def_path_str(def_id),
        })
    }
}

/// The symbol rustc gives the non-generic item `def_id`.
fn symbol_name(tcx: TyCtxt<'_>, def_id: DefId) -> String {
    tcx.symbol_name(ty::Instance::mono(tcx, def_id))
        .name
        .to_owned()
}

/// The name of the function whose body declares `def_id`, through any
/// closure or block between: none for a module's item.
fn within(tcx: TyCtxt<'_>, def_id: DefId) -> Option<String> {
    let mut parent = tcx.opt_parent(def_id)?;
    loop {
        match tcx.def_kind(parent) {
            DefKind::Fn | DefKind::AssocFn => return Some(tcx.item_name(parent).to_string()),
            DefKind::Mod => return None,
            _ => parent = tcx.opt_parent(parent)?,
        }
    }
}

/// Whether the crate `cnum` comes from the sysroot, as std's crates do.
fn sysroot(tcx: TyCtxt<'_>, cnum: CrateNum) -> bool {
    let library = &tcx.sess.target_tlib_path.dir;
    tcx.crate_extern_paths(cnum)
        .iter()
        .any(|path| path.starts_with(library))
}

/// Where the name of the static `def_id` is written, unless a macro wrote
/// it or its file is no file on disk.
fn site(tcx: TyCtxt<'_>, def_id: DefId) -> Option<Site> {
    let span = tcx.def_ident_span(def_id)?;
    if span.from_expansion() {
        return None;
    }
    let location = tcx.sess.source_map().lookup_char_pos(span.lo());
    let rustc_span::FileName::Real(real) = &location.file.name else {
        return None;
    };
    let file = local_file(real)?;
    Some(Site {
        file,
        line: location.line,
        column: location.col.0 + 1,
    })
}

/// The file `real` names on this host, a relative one joined to the
/// directory rustc ran in, and canonical where it exists.
fn local_file(real: &rustc_span::RealFileName) -> Option<PathBuf> {
    let local = real.local_path()?;
    let file = if local.is_relative() {
        let (directory, _) =
            real.embeddable_name(rustc_span::RemapPathScopeComponents::DIAGNOSTICS);
        directory.join(local)
    } else {
        local.to_path_buf()
    };
    Some(std::fs::canonicalize(&file).unwrap_or(file))
}

/// Whether no `UnsafeCell` is reachable from a value of `ty`: through its
/// fields, its elements and the referents of its shared references. A
/// mutable reference or pointer, a trait object, a closure and anything
/// rustc keeps opaque count as reachable. `visiting` holds the types being
/// walked, so a recursive type ends.
fn deeply_immutable<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>, visiting: &mut Vec<Ty<'tcx>>) -> bool {
    if visiting.contains(&ty) {
        return true;
    }
    visiting.push(ty);
    let typing_env = ty::TypingEnv::fully_monomorphized();
    let immutable = match ty.kind() {
        ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Float(_) | ty::Str | ty::Never => true,
        ty::FnDef(..) | ty::FnPtr(..) => true,
        ty::Ref(_, referent, ty::Mutability::Not) | ty::RawPtr(referent, ty::Mutability::Not) => {
            deeply_immutable(tcx, *referent, visiting)
        }
        ty::Array(element, _) | ty::Slice(element) => deeply_immutable(tcx, *element, visiting),
        ty::Tuple(members) => members
            .iter()
            .all(|member| deeply_immutable(tcx, member, visiting)),
        ty::Adt(definition, _) if definition.is_unsafe_cell() => false,
        ty::Adt(definition, arguments) => definition.all_fields().all(|field| {
            tcx.try_normalize_erasing_regions(typing_env, field.ty(tcx, *arguments))
                .is_ok_and(|field| deeply_immutable(tcx, field, visiting))
        }),
        _ => false,
    };
    visiting.pop();
    immutable
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{Record, Site, Static};

    fn counter(site: Option<Site>) -> Static {
        Static {
            symbol: "_RNvNvMs_CsHash_6eventsNtB4_6Number4next4NEXT".to_owned(),
            thread_local: false,
            mutable: false,
            freeze: false,
            deep: false,
            size: 8,
            align: 8,
            type_name: "core::sync::atomic::AtomicU64".to_owned(),
            site,
            name: "NEXT".to_owned(),
            within: Some("next".to_owned()),
            path: "events::numbered::Number::next::NEXT".to_owned(),
        }
    }

    /// A static's line holds its columns in the order the runtime reads
    /// them, its site's column counted from 1.
    #[test]
    fn a_static_s_line_holds_its_symbol_layout_and_site() {
        let site = Site {
            file: PathBuf::from("/crate/src/numbered.rs"),
            line: 20,
            column: 16,
        };
        assert_eq!(
            Record::Static(counter(Some(site))).to_string(),
            "static\t_RNvNvMs_CsHash_6eventsNtB4_6Number4next4NEXT\tdata\t0\t0\t0\t8\t8\t\
             core::sync::atomic::AtomicU64\t/crate/src/numbered.rs\t20\t16\tNEXT\tnext\t\
             events::numbered::Number::next::NEXT\n"
        );
    }

    /// A static a macro named has no site: its file is `-`.
    #[test]
    fn a_static_a_macro_named_has_no_site() {
        let line = Record::Static(counter(None)).to_string();
        assert!(line.contains("AtomicU64\t-\t0\t0\tNEXT\t"), "{line}");
    }

    /// An exported private function's line is its symbol and path.
    #[test]
    fn a_private_function_s_line_is_its_symbol_and_path() {
        let record = Record::Function {
            symbol: "_RNvCsHash_6events4next".to_owned(),
            path: "events::next".to_owned(),
        };
        assert_eq!(
            record.to_string(),
            "function\t_RNvCsHash_6events4next\tevents::next\n"
        );
    }
}
