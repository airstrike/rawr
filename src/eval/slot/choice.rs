//! Which engine runs a function, decided at its first call and kept with
//! its definition.

use super::code::Code;
use crate::ast::ScriptFuncDef;
use crate::eval::GlobalRuntimeState;
use crate::Engine;
use std::sync::OnceLock;

/// The engine a function runs in: its lowered body, or none for the
/// tree-walker.
#[derive(Default)]
pub(crate) struct Choice(OnceLock<Option<Box<Code>>>);

/// A copy of a definition decides again, as its body may differ.
impl Clone for Choice {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0.get() {
            None => f.write_str("Choice(undecided)"),
            Some(None) => f.write_str("Choice(tree-walker)"),
            Some(Some(_)) => f.write_str("Choice(slot engine)"),
        }
    }
}

impl Choice {
    /// `fn_def`'s lowered body, lowering it at its first call, or `None`
    /// when the tree-walker runs it.
    pub(crate) fn code(&self, fn_def: &ScriptFuncDef) -> Option<&Code> {
        self.0.get_or_init(|| choose(fn_def)).as_deref()
    }
}

fn choose(fn_def: &ScriptFuncDef) -> Option<Box<Code>> {
    if walk_forced() {
        return None;
    }
    let name = fn_def.name.trim_start_matches('\0');
    match super::lower::lower(fn_def) {
        Ok(code) => {
            if verbose() {
                eprintln!("rawr: the slot engine runs {name}");
            }
            Some(Box::new(code))
        }
        Err(refusal) => {
            if verbose() {
                eprintln!("rawr: the tree-walker runs {name}: {refusal}");
            }
            None
        }
    }
}

/// `RAWR_TREE_WALK` set and not `0`: every function runs in the
/// tree-walker.
pub(super) fn walk_forced() -> bool {
    static FORCED: OnceLock<bool> = OnceLock::new();
    *FORCED.get_or_init(|| {
        std::env::var_os("RAWR_TREE_WALK").is_some_and(|value| !value.is_empty() && value != "0")
    })
}

fn verbose() -> bool {
    static VERBOSE: OnceLock<bool> = OnceLock::new();
    *VERBOSE.get_or_init(|| std::env::var_os("RAWR_VERBOSE").is_some_and(|value| value == "1"))
}

impl Engine {
    /// Whether a call may run in the slot engine here: nothing the engine
    /// is configured with, and nothing running, needs the tree-walker's
    /// steps. A debugger, an operation limit or a progress callback, a
    /// variable resolver or definition filter, a data size limit, a
    /// variable limit, shadowing forbidden, slow operators, a scope
    /// searched by name, or a marked `main`'s own loop (`island::follow`).
    pub(crate) fn runs_slots(&self, global: &GlobalRuntimeState) -> bool {
        #[cfg(feature = "debugging")]
        if self.is_debugger_registered() {
            return false;
        }
        #[cfg(feature = "rust-import")]
        if crate::future::outermost() && crate::future::only_crate_frames() {
            return false;
        }
        self.fast_operators()
            && self.allow_shadowing()
            && self.max_operations() == 0
            && self.progress.is_none()
            && self.resolve_var.is_none()
            && self.def_var_filter.is_none()
            && !self.has_data_size_limit()
            && self.max_variables() == usize::MAX
            && !global.always_search_scope
    }
}
