//! The program modules of crate modules' generic items, each found by an
//! index read: a lookup by a module or a path costs what the name asked
//! does, never a walk over every opened module (#2698).

use std::collections::BTreeMap;

use super::CrateSourceRoot;
use rawr_runtime::ImmutableString;

/// Each program module of a crate module's generic items, in the order the
/// load opened them, with an index by each name a lookup asks.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Roots {
    roots: Vec<CrateSourceRoot>,
    /// The first root of each program module.
    by_module: BTreeMap<ImmutableString, usize>,
    /// Each root that runs from source, by the program's path to its crate
    /// module: the crate's root and the module's path from it.
    by_own: BTreeMap<Box<[ImmutableString]>, Vec<usize>>,
    /// Each root that runs from source, by the path its opener names it
    /// by, when that is another.
    by_spelled: BTreeMap<Box<[ImmutableString]>, Vec<usize>>,
    /// The root of each program module a compile's pieces join with no
    /// load opening it, by the module (D1186.2). A piece joins after the
    /// load's modules resolved, so only a later piece's lookup reads it,
    /// and no earlier lookup's answer changes (D1187.4).
    pieces: BTreeMap<ImmutableString, CrateSourceRoot>,
    /// Each piece's root by the program's path to its crate module and by
    /// the path its opener names it by, as [`Self::by_own`] and
    /// [`Self::by_spelled`] hold the load's roots.
    piece_paths: BTreeMap<Box<[ImmutableString]>, ImmutableString>,
}

impl Roots {
    pub(super) fn push(&mut self, root: CrateSourceRoot) {
        let at = self.roots.len();
        self.by_module.entry(root.module.clone()).or_insert(at);
        if !root.prepared {
            let own = root.root.iter().chain(&root.path).cloned().collect();
            self.by_own.entry(own).or_default().push(at);
            if let Some(spelled) = &root.spelled {
                self.by_spelled.entry(spelled.clone()).or_default().push(at);
            }
        }
        self.roots.push(root);
    }

    pub(super) fn iter(&self) -> std::slice::Iter<'_, CrateSourceRoot> {
        self.roots.iter()
    }

    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(super) fn get(&self, at: usize) -> Option<&CrateSourceRoot> {
        self.roots.get(at)
    }

    #[cfg(test)]
    pub(super) fn len(&self) -> usize {
        self.roots.len()
    }

    /// The first root of the program module `module`, or the root its
    /// pieces read by.
    pub(super) fn module(&self, module: &str) -> Option<&CrateSourceRoot> {
        self.by_module
            .get(module)
            .and_then(|at| self.roots.get(*at))
            .or_else(|| self.pieces.get(module))
    }

    /// Keep `root` as the root the pieces of its program module read by,
    /// when no load opened that module.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(super) fn piece(&mut self, root: CrateSourceRoot) {
        if self.by_module.contains_key(&root.module) || self.pieces.contains_key(&root.module) {
            return;
        }
        let own = root.root.iter().chain(&root.path).cloned().collect();
        self.piece_paths.insert(own, root.module.clone());
        if let Some(spelled) = &root.spelled {
            self.piece_paths
                .entry(spelled.clone())
                .or_insert_with(|| root.module.clone());
        }
        self.pieces.insert(root.module.clone(), root);
    }

    /// The root that runs from source whose crate module `spelled` goes
    /// through, by the crate's own path to it or the one its opener names
    /// it by, with how many of `spelled`'s segments name it: of those it
    /// goes through, the deepest module, and the last opened among equals.
    pub(super) fn through(&self, spelled: &[ImmutableString]) -> Option<(&CrateSourceRoot, usize)> {
        // A root's own path is read before the one its opener names it by.
        let mut taken = BTreeMap::new();
        for length in 0..=spelled.len() {
            for at in self
                .by_spelled
                .get(&spelled[..length])
                .into_iter()
                .flatten()
            {
                taken.entry(*at).or_insert(length);
            }
        }
        for length in 0..=spelled.len() {
            for at in self.by_own.get(&spelled[..length]).into_iter().flatten() {
                taken.insert(*at, length);
            }
        }
        let opened = taken
            .into_iter()
            .filter_map(|(at, length)| Some((at, self.roots.get(at)?, length)))
            .max_by_key(|(at, root, _)| (root.path.len(), *at))
            .map(|(_, root, length)| (root, length));
        // A module a piece joined, as the piece of iced_widget's
        // `container` that declares `Container`, which `helpers`'s piece
        // names by `use crate::container::Container;`: the deepest, where
        // no opened module goes deeper.
        let joined = (0..=spelled.len()).rev().find_map(|length| {
            let module = self.piece_paths.get(&spelled[..length])?;
            Some((self.pieces.get(module)?, length))
        });
        match (opened, joined) {
            (Some(opened), Some(joined)) if joined.0.path.len() > opened.0.path.len() => {
                Some(joined)
            }
            (opened, joined) => opened.or(joined),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Roots;
    use crate::graph::CrateSourceRoot;
    use rawr_runtime::ImmutableString;

    fn path(text: &str) -> Box<[ImmutableString]> {
        text.split("::").map(ImmutableString::from).collect()
    }

    /// The root of the program module `module` for the crate module
    /// `path` of the crate at `root`, which its opener names `spelled`.
    fn root(module: &str, root: &str, at: &str, spelled: Option<&str>) -> CrateSourceRoot {
        CrateSourceRoot {
            module: module.into(),
            root: path(root),
            path: path(at),
            mounted: false,
            spelled: spelled.map(path),
            prepared: false,
            kept: Box::default(),
            binds: false,
            bound: None,
            #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
            demand: crate::rust::CrateModuleDemand::default(),
            externs: Box::default(),
            children: Box::default(),
            ancestors: Box::default(),
        }
    }

    /// A path through two opened modules of one crate goes through the
    /// deepest, by the crate's own path or the one its opener names it
    /// by, and a module found by name is the first of it (#2698).
    #[test]
    fn a_path_goes_through_the_deepest_module_it_names() {
        let mut roots = Roots::default();
        roots.push(root("outer", "core", "widget", None));
        roots.push(root("inner", "core", "widget::tree", Some("events::tree")));
        let through = |spelled: &str| {
            roots
                .through(&path(spelled))
                .map(|(root, taken)| (root.module.to_string(), taken))
        };
        assert_eq!(
            through("core::widget::tree::Tree"),
            Some(("inner".into(), 3))
        );
        assert_eq!(through("core::widget::Widget"), Some(("outer".into(), 2)));
        assert_eq!(through("events::tree::Tree"), Some(("inner".into(), 2)));
        assert_eq!(through("other::Thing"), None);
        assert!(roots
            .module("inner")
            .is_some_and(|root| *root.path == *path("widget::tree")));
    }
}
