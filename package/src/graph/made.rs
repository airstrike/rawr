//! Each crate module's program text, kept by what it is made from
//! (D1152.2). A runner loads its program again on each save, and the
//! program module of each crate module it opens is a pure function of the
//! module's file text, the features its crate is built with, and what the
//! prepared set and the records include of it: a save to the program's own
//! sources changes none of them, so its load makes no module's text again.
//!
//! The text a module's crate selects (`selected`) is kept by the file's
//! text and what selects it; the program module made from it (`made`) by
//! that and everything else its making reads. A thread keeps them, as it
//! keeps the crates' package graph (`crate_source::located`), and forgets
//! what no load used for a few loads.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use sha2::{Digest as _, Sha256};

use crate::crate_source::generic::Asked;
use crate::crate_source::{bound, generic, private::Refusal, Prepared};
use rawr_runtime::ImmutableString;

/// How many loads an entry no load used outlives.
const KEPT_LOADS: u64 = 4;

/// What a crate module's program module is: its text, and what it demands
/// below its globs.
pub(super) struct Made {
    pub(super) generic: String,
    /// Each binding its bindings leave out, by its item's key, with why,
    /// which the configuration's refusals keep (#2698).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(super) left_out: crate::crate_source::bound::LeftOut,
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(super) demand: crate::rust::CrateModuleDemand,
}

/// What a crate module's program module is made from, beside the text
/// its crate selects and the prepared set's refusals, which its key
/// writes by their own digests. Its `Debug` writes the rest of its key.
pub(super) struct ModuleText<'a> {
    pub(super) selected: &'a str,
    /// Whether its generic items run from source, rather than staying
    /// native as a prepared module's do.
    pub(super) kept: bool,
    /// The names an instance includes from source.
    pub(super) included: &'a BTreeSet<String>,
    /// The names of its own items no path outside it names ([`sourced`]):
    /// each runs from source once the module opens, with each member of
    /// its impls. A public one stays native, as the build holds it, while
    /// no instance includes it (D1156.1).
    pub(super) sourced: &'a BTreeSet<String>,
    /// The names of its items that failed to resolve where no seed
    /// included them (`crate_source::failed_in`), and the key of each name
    /// of its `use`s that did (`generic::refused_import`): its text leaves
    /// them out.
    pub(super) failed: &'a BTreeSet<String>,
    /// The names its `use`s bind of functions the build binds only once a
    /// seed includes them, none of which does: its text leaves them out
    /// (`generic::without_unheld_reexports`).
    pub(super) unheld: &'a BTreeSet<String>,
    /// The prepared items it binds.
    pub(super) bound: &'a BTreeSet<String>,
    /// The module whose refusals it keeps.
    pub(super) refusing: Option<&'a [ImmutableString]>,
    pub(super) prepared: &'a Prepared,
    /// The derives of the types it names from elsewhere that it binds.
    pub(super) imported: &'a [bound::Derived],
    pub(super) instances: &'a bound::Instances,
    pub(super) bindings: generic::Bindings,
    /// The program's path to it, when the program can name it.
    pub(super) path: Option<&'a [ImmutableString]>,
    /// Each type it declares that an ancestor the program can name
    /// re-exports, with the program's path to it there
    /// (`crate_source::located::Located::reexported`).
    pub(super) reexported: &'a [crate::crate_source::generic::Reexported],
    /// Each module it declares that no other crate names, with the names
    /// its program module declares: a kept module's `use` through one of
    /// a name it doesn't declare is left out
    /// (`generic::without_uses_through_undeclared`).
    pub(super) children: &'a std::collections::BTreeMap<String, BTreeSet<String>>,
    /// The program's path it stands for.
    pub(super) own: &'a [ImmutableString],
    /// Whether it is its crate's root.
    pub(super) root: bool,
}

impl std::fmt::Debug for ModuleText<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            selected: _,
            kept,
            included,
            sourced,
            failed,
            unheld,
            bound,
            refusing,
            prepared: _,
            imported,
            instances,
            bindings,
            path,
            reexported,
            children,
            own,
            root,
        } = self;
        write!(
            formatter,
            "{kept:?}|{included:?}|{sourced:?}|{failed:?}|{unheld:?}|{bound:?}|{refusing:?}|{imported:?}|\
             {instances:?}|{bindings:?}|{path:?}|{reexported:?}|{children:?}|{own:?}|{root:?}"
        )
    }
}

impl ModuleText<'_> {
    /// The program module, or the refusal of a private type native code
    /// holds that a from-source item uses otherwise (D1143.1).
    pub(super) fn make(&self) -> Result<Made, Refusal> {
        let included = |name: &str| self.included.contains(name);
        let unreached = |_: Asked<'_>| false;
        // A private type native code holds crosses as its wrapper at `T`,
        // `&T` and `&mut T` alone: a from-source item's other use of it is
        // refused with its reason (D1143.1). An item an instance includes
        // that makes one refuses the module; any other stays out of its
        // text, a failure of its own, which a save that reaches it reports
        // as it is reported now.
        let refused = if self.kept {
            let tokens = rawr_resolve::project::polyglot::placed(self.selected);
            let items = rawr_resolve::project::polyglot::module_items(self.selected, &tokens);
            let refused = Refusal::each(&tokens, &items, &|_| true);
            if let Some(refusal) = refused.iter().find(|refusal| included(&refusal.item)) {
                return Err(refusal.clone());
            }
            refused
                .into_iter()
                .map(|refusal| refusal.item)
                .collect::<BTreeSet<_>>()
        } else {
            BTreeSet::new()
        };
        // A module run from source declares each of its private items when
        // a round first opens it, as its crate does, so a growth round that
        // reaches another of them reads the module's declarations as the
        // round before read them (D1152.4, #2698). A public item, which
        // the build holds, and each member of its impls, stays native
        // through the module's globs at every lookup, by name, path or
        // method, while no instance includes it (D1156.1, D1136.2). Bodies are read and
        // lowered only where the program reaches them. An item that failed
        // to resolve where no seed included it stays out, a failure of its
        // own that only a use reaching it reports.
        let declared = |asked: Asked<'_>| {
            let (name, owner) = match asked {
                Asked::Item(name) => (name, name),
                Asked::Member { owner, name } => (name, owner),
            };
            included(name)
                || self.sourced.contains(owner)
                    && !refused.contains(name)
                    && !self.failed.contains(name)
        };
        let reached: &dyn Fn(Asked<'_>) -> bool = if self.kept { &declared } else { &unreached };
        let bound = |name: &str| self.bound.contains(name);
        // What the module re-exports, which its prepared form leaves out
        // but both forms demand (D1122.2), refused or not: a refusal of one
        // changes no demand, so the runner a start built still covers a
        // save.
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let reexports = generic::reexports(self.selected);
        // An import rawr's check refused is gone from both forms: a
        // sysroot crate's from every module, as it names the same in each.
        // So is one that failed where no seed included its name, which a
        // runner's round keeps as a check's refusal would (D1152.4).
        let selected = generic::without_refused_imports(self.selected, &|import| {
            self.prepared.refused_anywhere(import)
                || self.failed.contains(import)
                || self
                    .refusing
                    .is_some_and(|module| self.prepared.refused(module, import))
        });
        // A `use` of a function the build binds only once a seed includes
        // it names nothing its check can bind while none does (#2698). One
        // that binds a module of that name too, which the module's paths
        // go through, stays: iced_widget's `combo_box` writes `use
        // crate::text_input;` for the module beside the generic function
        // `text_input`, and names `text_input::Catalog`.
        let through = generic::path_heads(&selected);
        let unheld = self
            .unheld
            .iter()
            .filter(|name| !through.contains(name.as_str()))
            .cloned()
            .collect();
        let selected = generic::without_unheld_reexports(&selected, &unheld);
        // A kept module's `use` of a name its child's program module
        // doesn't declare names nothing; its glob of the native module
        // binds it, as a save's first opening of iced_core's root needs no
        // round to find.
        let selected = if self.kept {
            match self.path {
                Some(_) => generic::without_uses_through_undeclared(&selected, self.children),
                None => selected,
            }
        } else {
            generic::without_reexports(&selected)
        };
        let text = |text: &str, reached: &dyn Fn(Asked<'_>) -> bool| {
            generic::text(
                text,
                (self.path, self.reexported),
                self.bindings,
                self.imported,
                reached,
                &bound,
                self.instances,
            )
        };
        let (made, left_out) = text(&selected, reached);
        let made = if self.kept {
            made
        } else {
            generic::without_unused_imports(&made)
        };
        // What the module demands below its globs, read from its prepared
        // form, so a module run from source demands what the runner a start
        // prepared it in covers.
        #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
        let demand = match self.bindings {
            generic::Bindings::Written => {
                let own;
                let form = if self.kept {
                    own = generic::without_unused_imports(
                        &text(&generic::without_reexports(&selected), &unreached).0,
                    );
                    &own
                } else {
                    &made
                };
                // Each prepared impl member through its type at the
                // module's own path, so the demand reads that one name of
                // it (D1127.2).
                let members = bound::impl_members(&selected, self.bound.iter().map(String::as_str));
                crate::rust::CrateModuleDemand::of(
                    form,
                    self.bound.iter().map(String::as_str),
                    self.own,
                    members,
                    (&reexports.0, &reexports.1),
                    self.root,
                )
            }
            generic::Bindings::Left => Default::default(),
        };
        #[cfg(not(all(feature = "rust-import", not(target_arch = "wasm32"))))]
        let _ = left_out;
        Ok(Made {
            generic: made,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            left_out,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            demand,
        })
    }
}

/// The text of the module `found` whose file holds `text`: the crate's
/// items as its own features select them, a crate root's without its inner
/// attributes, which are its crate's, and an inline module's own items
/// alone, at their places in the file it shares with its parent.
pub(super) fn selected_text(text: &str, found: &super::CrateModule) -> String {
    let selected = match &found.features {
        Some(features) => rawr_resolve::project::polyglot::cfg_resolved(
            text,
            &rawr_runtime::features::Enabled::of_names(features.iter().map(String::as_str))
                .with_target(crate::crate_source::built_target()),
        ),
        None => text.to_owned(),
    };
    // A crate root's inner attributes are its crate's, which the crate's
    // native build reads: its program module holds items.
    let selected = if found.module.is_empty() && found.inline.is_none() {
        rawr_resolve::project::polyglot::without_inner_attributes(&selected)
    } else {
        selected
    };
    let Some(inline) = &found.inline else {
        return selected;
    };
    let mut own = String::with_capacity(selected.len());
    for (at, character) in selected.char_indices() {
        if inline.contains(&at) || matches!(character, '\n' | '\r') {
            own.push(character);
        } else {
            own.extend(std::iter::repeat_n(' ', character.len_utf8()));
        }
    }
    own
}

/// The digest of what a value is made from.
pub(super) struct Key(Sha256);

impl Key {
    /// A key of the kind `kind`.
    pub(super) fn new(kind: &str) -> Self {
        let mut digest = Sha256::new();
        digest.update(b"rawr.crate-module/v1|");
        digest.update(kind.as_bytes());
        Self(digest)
    }

    /// Write `text`, framed by its length.
    pub(super) fn text(mut self, text: &str) -> Self {
        self.0.update(text.len().to_le_bytes());
        self.0.update(text.as_bytes());
        self
    }

    /// Write a digest.
    pub(super) fn digest(mut self, digest: &[u8; 32]) -> Self {
        self.0.update(digest);
        self
    }

    /// Write `value` by its `Debug`, framed by its length.
    pub(super) fn debug(self, value: &dyn std::fmt::Debug) -> Self {
        self.text(&format!("{value:?}"))
    }

    pub(super) fn finish(self) -> [u8; 32] {
        self.0.finalize().into()
    }
}

/// Values by the digest of what each was made from, each with the last
/// load that used it.
struct Kept<V> {
    load: u64,
    entries: HashMap<[u8; 32], (Arc<V>, u64)>,
    /// How many it made rather than reusing.
    made: usize,
}

impl<V> Kept<V> {
    fn new() -> Self {
        Self {
            load: 0,
            entries: HashMap::new(),
            made: 0,
        }
    }

    fn begin(&mut self) {
        self.load += 1;
        let load = self.load;
        self.entries
            .retain(|_, (_, used)| *used + KEPT_LOADS > load);
    }

    fn find(&mut self, key: &[u8; 32]) -> Option<Arc<V>> {
        let load = self.load;
        let (value, used) = self.entries.get_mut(key)?;
        *used = load;
        Some(Arc::clone(value))
    }

    fn keep(&mut self, key: [u8; 32], value: V) -> Arc<V> {
        let value = Arc::new(value);
        self.entries.insert(key, (Arc::clone(&value), self.load));
        self.made += 1;
        value
    }

    /// Hold what `other` kept too: all of it when this holds nothing, else
    /// each value this lacks, as used by this one's load.
    #[cfg(feature = "rust-import")]
    fn absorb(&mut self, other: Self) {
        if self.entries.is_empty() {
            *self = other;
            return;
        }
        let load = self.load;
        for (key, (value, _)) in other.entries {
            self.entries.entry(key).or_insert((value, load));
        }
    }
}

thread_local! {
    static SELECTED: RefCell<Kept<String>> = RefCell::new(Kept::new());
    static NAMED: RefCell<Kept<Vec<String>>> = RefCell::new(Kept::new());
    static MADE: RefCell<Kept<Made>> = RefCell::new(Kept::new());
}

/// What this thread's loads made, taken off it for another thread's
/// loads ([`Held::give`]): a runner's save thread reads what its start
/// made on the owner thread (#2698).
#[cfg(feature = "rust-import")]
pub(crate) struct Held {
    selected: Kept<String>,
    named: Kept<Vec<String>>,
    made: Kept<Made>,
}

/// Take what this thread's loads made off it.
#[cfg(feature = "rust-import")]
pub(crate) fn take() -> Held {
    Held {
        selected: SELECTED.replace(Kept::new()),
        named: NAMED.replace(Kept::new()),
        made: MADE.replace(Kept::new()),
    }
}

#[cfg(feature = "rust-import")]
impl Held {
    /// Give it to this thread's loads, beside what they made.
    pub(crate) fn give(self) {
        SELECTED.with_borrow_mut(|kept| kept.absorb(self.selected));
        NAMED.with_borrow_mut(|kept| kept.absorb(self.named));
        MADE.with_borrow_mut(|kept| kept.absorb(self.made));
    }
}

/// A load of crate modules begins: what no recent load used is forgotten.
pub(super) fn begin() {
    SELECTED.with_borrow_mut(Kept::begin);
    NAMED.with_borrow_mut(Kept::begin);
    MADE.with_borrow_mut(Kept::begin);
}

/// The text kept at `key`, else `select`'s.
pub(super) fn selected(key: [u8; 32], select: impl FnOnce() -> String) -> Arc<String> {
    if let Some(found) = SELECTED.with_borrow_mut(|kept| kept.find(&key)) {
        return found;
    }
    let selected = select();
    SELECTED.with_borrow_mut(|kept| kept.keep(key, selected))
}

/// The names of the own items of the module whose selected text
/// `selected` is kept at `key` that no path outside it names: its
/// functions, types, aliases and traits that aren't `pub`. The build holds
/// each public one, which its glob binds, so only a private one runs from
/// source with no instance including it; the module's text alone says
/// which, as a check and its runner read it alike.
pub(super) fn sourced(key: [u8; 32], selected: &str) -> BTreeSet<String> {
    let named = NAMED.with_borrow_mut(|kept| kept.find(&key));
    let named = named.unwrap_or_else(|| {
        let tokens = rawr_resolve::project::polyglot::placed(selected);
        let named = rawr_resolve::project::polyglot::module_items(selected, &tokens)
            .into_iter()
            .filter(|item| {
                matches!(
                    item.keyword,
                    "fn" | "struct" | "enum" | "union" | "type" | "trait"
                ) && !bound::public(&tokens, item)
            })
            .filter_map(|item| item.name.map(str::to_owned))
            .collect();
        NAMED.with_borrow_mut(|kept| kept.keep(key, named))
    });
    named.iter().cloned().collect()
}

/// The program module kept at `key`, else `make`'s; a failure is not kept.
pub(super) fn made<E>(
    key: [u8; 32],
    make: impl FnOnce() -> Result<Made, E>,
) -> Result<Arc<Made>, E> {
    if let Some(found) = MADE.with_borrow_mut(|kept| kept.find(&key)) {
        return Ok(found);
    }
    let made = make()?;
    Ok(MADE.with_borrow_mut(|kept| kept.keep(key, made)))
}

/// How many program modules this thread made so far, rather than reusing
/// one an earlier load made.
#[cfg(test)]
pub(crate) fn made_count() -> usize {
    MADE.with_borrow(|kept| kept.made)
}
