//! The program modules of crate modules' generic items, each found by an
//! index read: a lookup by a module or a path costs what the name asked
//! does, never a walk over every opened module (#2698).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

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
    /// Each piece's module, in the order they joined.
    order: Vec<ImmutableString>,
    /// Each child module a root, or an ancestor of its crate module,
    /// declares, by the program's path to the module that declares it and
    /// then by the child's name, with the program's path to the child's
    /// items: the root's crate and the child's route ([`Self::routed`]).
    /// Where two roots declare one child, the last opened gives its route.
    routes: BTreeMap<Box<[ImmutableString]>, Children>,
    /// What the lookups under way asked ([`Self::asking`]).
    asked: RefCell<Option<Asked>>,
}

/// The children one module declares, by name, with the program's path to
/// each child's items.
type Children = BTreeMap<ImmutableString, Box<[ImmutableString]>>;

/// What lookups asked of the roots: a module that joins later changes
/// their answers only where it is one of these, or on one of them.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct Asked {
    /// How many modules had joined.
    joined: usize,
    modules: BTreeSet<ImmutableString>,
    paths: BTreeSet<Box<[ImmutableString]>>,
}

impl Roots {
    pub(super) fn push(&mut self, root: CrateSourceRoot) {
        let at = self.roots.len();
        // The crate module's ancestors from the crate's root down, then
        // the module itself.
        let declaring = root
            .ancestors
            .iter()
            .map(|children| &children[..])
            .enumerate()
            .chain(std::iter::once((root.path.len(), &root.children[..])));
        for (depth, children) in declaring {
            let Some(above) = root.path.get(..depth) else {
                continue;
            };
            if children.is_empty() {
                continue;
            }
            let parent: Box<[ImmutableString]> = root.root.iter().chain(above).cloned().collect();
            let declared = self.routes.entry(parent).or_default();
            for (child, _) in children {
                // The route a search of the children by name finds.
                let Ok(found) =
                    children.binary_search_by(|(name, _)| name.as_str().cmp(child.as_str()))
                else {
                    continue;
                };
                let route = root
                    .root
                    .iter()
                    .chain(&children[found].1)
                    .cloned()
                    .collect();
                declared.insert(child.clone(), route);
            }
        }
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

    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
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
        self.note(|asked| {
            if !asked.modules.contains(module) {
                asked.modules.insert(module.into());
            }
        });
        self.by_module
            .get(module)
            .and_then(|at| self.roots.get(*at))
            .or_else(|| self.pieces.get(module))
    }

    /// Whether a root that runs from source, or one a piece joined, is the
    /// crate module at `own`, the program's path to its crate's root and
    /// the module's path from it.
    pub(super) fn runs_from_source(&self, own: &[ImmutableString]) -> bool {
        self.note(|asked| asked.path(own));
        self.by_own.contains_key(own) || self.piece_paths.contains_key(own)
    }

    /// Keep `root` as the root the pieces of its program module read by,
    /// when no load opened that module, or opened it with its prepared
    /// bindings alone, which no path goes through (D1120.5).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    pub(super) fn piece(&mut self, root: CrateSourceRoot) {
        let opened = self
            .by_module
            .get(&root.module)
            .and_then(|at| self.roots.get(*at))
            .is_some_and(|opened| !opened.prepared);
        if opened || self.pieces.contains_key(&root.module) {
            return;
        }
        let own = root.root.iter().chain(&root.path).cloned().collect();
        self.piece_paths.insert(own, root.module.clone());
        if let Some(spelled) = &root.spelled {
            self.piece_paths
                .entry(spelled.clone())
                .or_insert_with(|| root.module.clone());
        }
        self.order.push(root.module.clone());
        self.pieces.insert(root.module.clone(), root);
    }

    /// `spelled`, the program's path into a crate from the crate's root,
    /// through the route of the deepest module on it that a root, or an
    /// ancestor of a root's crate module, declares as a child, when the
    /// path goes on past that child: the child's route, then the rest of
    /// the path. `None` when the path goes through no declared child. The
    /// routes are read by each of the path's prefixes, the longest first,
    /// never by a walk over every opened module: a large workspace opens
    /// some thousands, and routes a path for each of its bindings.
    pub(super) fn routed(&self, spelled: &[ImmutableString]) -> Option<Vec<ImmutableString>> {
        (0..spelled.len().saturating_sub(1)).rev().find_map(|at| {
            let route = self.routes.get(&spelled[..at])?.get(&spelled[at])?;
            Some(route.iter().chain(&spelled[at + 1..]).cloned().collect())
        })
    }

    /// [`Self::routed`] by a walk over every root, which the routes are
    /// an index of.
    #[cfg(test)]
    fn routed_by_walk(&self, spelled: &[ImmutableString]) -> Option<Vec<ImmutableString>> {
        self.roots
            .iter()
            .filter(|root| spelled.starts_with(&root.root))
            .flat_map(|root| {
                let below = &spelled[root.root.len()..];
                root.ancestors
                    .iter()
                    .enumerate()
                    .map(move |(depth, children)| (root, depth, &children[..]))
                    .chain(std::iter::once((root, root.path.len(), &root.children[..])))
                    .filter_map(move |(root, depth, children)| {
                        let at = root.root.len() + depth;
                        if depth + 1 >= below.len() || !below.starts_with(&root.path[..depth]) {
                            return None;
                        }
                        let child = children
                            .binary_search_by(|(child, _)| {
                                child.as_str().cmp(below[depth].as_str())
                            })
                            .ok()?;
                        Some((root, at, &children[child].1))
                    })
            })
            .max_by_key(|(_, at, _)| *at)
            .map(|(root, at, route)| {
                root.root
                    .iter()
                    .chain(route.iter())
                    .chain(&spelled[at + 1..])
                    .cloned()
                    .collect()
            })
    }

    /// What `look` gives, with what it asked of the roots.
    pub(super) fn asking<T>(&self, look: impl FnOnce() -> T) -> (T, Asked) {
        let outer = self.asked.replace(Some(Asked {
            joined: self.order.len(),
            ..Asked::default()
        }));
        let found = look();
        let asked = self.asked.replace(outer).unwrap_or_default();
        (found, asked)
    }

    /// Whether each lookup of `asked` finds what it found: no module that
    /// joined since is one it asked for, or on a path it asked for.
    pub(super) fn answers(&self, asked: &Asked) -> bool {
        self.order.iter().skip(asked.joined).all(|module| {
            !asked.modules.contains(module)
                && self
                    .piece_paths
                    .iter()
                    .filter(|(_, joined)| *joined == module)
                    .all(|(path, _)| !asked.paths.iter().any(|asked| asked.starts_with(path)))
        })
    }

    fn note(&self, note: impl FnOnce(&mut Asked)) {
        if let Some(asked) = self.asked.borrow_mut().as_mut() {
            note(asked);
        }
    }

    /// The root that runs from source whose crate module `spelled` goes
    /// through, by the crate's own path to it or the one its opener names
    /// it by, with how many of `spelled`'s segments name it: of those it
    /// goes through, the deepest module, and the last opened among equals.
    pub(super) fn through(&self, spelled: &[ImmutableString]) -> Option<(&CrateSourceRoot, usize)> {
        self.note(|asked| asked.path(spelled));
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

impl Asked {
    fn path(&mut self, path: &[ImmutableString]) {
        if !self.paths.contains(path) {
            self.paths.insert(path.into());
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

    /// A path routed by the index of declared children is the path a walk
    /// over every root routes: through an ancestor's child, through a
    /// deeper module's child before a shallower one's, through the last
    /// opened of two roots that declare one child, and through a module
    /// opened after the others. A path that ends at the child, or goes
    /// through none, has no route.
    #[test]
    fn a_path_routed_by_the_index_is_the_path_a_walk_over_every_root_routes() {
        let children = |declared: &[(&str, &str)]| {
            let mut children = declared
                .iter()
                .map(|(child, route)| (ImmutableString::from(*child), path(route)))
                .collect::<Vec<_>>();
            children.sort();
            children
        };
        let declaring =
            |module: &str, at: &str, own: &[(&str, &str)], above: &[&[(&str, &str)]]| {
                CrateSourceRoot {
                    children: children(own).into_boxed_slice(),
                    ancestors: above.iter().map(|declared| children(declared)).collect(),
                    ..root(module, "core", at, None)
                }
            };
        let root_children: &[(&str, &str)] =
            &[("abortable", "future::abortable"), ("stream", "stream")];
        let mut roots = Roots::default();
        // The root's private `abortable`, declared by an ancestor.
        roots.push(declaring(
            "stream",
            "stream",
            &[("iter", "stream::iter"), ("abortable", "stream::own")],
            &[root_children],
        ));
        // The same children declared again, by a root opened later, with
        // another route for one.
        roots.push(declaring(
            "stream_again",
            "stream",
            &[("iter", "exported::iter")],
            &[root_children],
        ));
        let spelled = [
            "core::abortable::Abortable",
            "core::stream::iter::Iter",
            "core::stream::abortable::Abortable",
            "core::stream::abortable",
            "core::stream::Stream",
            "core::sink::Sink",
            "other::abortable::Abortable",
            "core::stream::iter::deep::Deeper",
            "core",
        ];
        let agree = |roots: &Roots| {
            spelled
                .iter()
                .map(|spelled| {
                    let spelled = path(spelled);
                    let routed = roots.routed(&spelled);
                    assert_eq!(routed, roots.routed_by_walk(&spelled), "{spelled:?}");
                    routed.map(|routed| {
                        routed
                            .iter()
                            .map(ImmutableString::as_str)
                            .collect::<Vec<_>>()
                            .join("::")
                    })
                })
                .collect::<Vec<_>>()
        };
        let routed = agree(&roots);
        assert_eq!(
            routed[0].as_deref(),
            Some("core::future::abortable::Abortable")
        );
        assert_eq!(routed[1].as_deref(), Some("core::exported::iter::Iter"));
        assert_eq!(routed[2].as_deref(), Some("core::stream::own::Abortable"));
        // A path that ends at a child is routed through the module above.
        assert_eq!(routed[3].as_deref(), Some("core::stream::abortable"));
        assert_eq!(routed[4].as_deref(), Some("core::stream::Stream"));
        assert_eq!(routed[5], None);
        assert_eq!(routed[6], None);
        assert_eq!(routed[8], None);
        // A module opened later, deeper than the others.
        roots.push(declaring(
            "iter",
            "stream::iter",
            &[("deep", "stream::iter::hidden")],
            &[root_children, &[("iter", "stream::iter")]],
        ));
        let routed = agree(&roots);
        assert_eq!(
            routed[7].as_deref(),
            Some("core::stream::iter::hidden::Deeper")
        );
        assert_eq!(routed[1].as_deref(), Some("core::stream::iter::Iter"));
    }

    /// A module a piece joins changes only the answers of lookups that
    /// asked for it or for a path through it.
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_module_that_joins_answers_only_what_names_it() {
        let mut roots = Roots::default();
        roots.piece(root("tree", "core", "widget::tree", None));
        let ((), asked) = roots.asking(|| {
            assert!(roots.module("menu").is_none());
            assert!(roots.through(&path("core::layout::Limits")).is_none());
        });
        assert!(roots.answers(&asked));
        roots.piece(root("shell", "core", "shell", None));
        assert!(roots.answers(&asked), "nothing asked for `core::shell`");
        let mut by_name = roots.clone();
        by_name.piece(root("menu", "widget", "overlay::menu", None));
        assert!(!by_name.answers(&asked), "a lookup asked for `menu`");
        roots.piece(root("layout", "core", "layout", None));
        assert!(!roots.answers(&asked), "a path goes through `core::layout`");
    }

    /// A module the load opened with its prepared bindings alone, which
    /// no path goes through, is the root of a piece that joins it: a
    /// later piece's path into it reaches what the piece declares, as
    /// iced_widget's `helpers` names by `crate::container::Container` the
    /// `Container` a piece of the prepared `container` declared (#2698).
    #[cfg(all(feature = "rust-import", not(target_arch = "wasm32")))]
    #[test]
    fn a_piece_of_a_prepared_module_is_the_root_paths_go_through() {
        let mut roots = Roots::default();
        let prepared = CrateSourceRoot {
            prepared: true,
            ..root("boxes", "parts", "boxes", None)
        };
        roots.push(prepared.clone());
        assert!(roots.through(&path("parts::boxes::Boxed")).is_none());
        roots.piece(CrateSourceRoot {
            prepared: false,
            ..prepared
        });
        assert_eq!(
            roots
                .through(&path("parts::boxes::Boxed"))
                .map(|(root, taken)| (root.module.to_string(), taken)),
            Some(("boxes".into(), 2))
        );
        assert!(roots.module("boxes").is_some_and(|root| root.prepared));
    }
}
