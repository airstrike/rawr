//! The paths an extraction's module graph spells (D1207.4). An extraction
//! names each public binding once, in the module it binds in, and each
//! root by the module it opens. A graph's roots are spelled together, each
//! path starting at its root alias: a module is spelled once, at the first
//! path that reaches it from the roots in their order, paths compared in
//! order within a root, and each other path that reaches it, a root's
//! included, is an alias of that one, under the same root alias or
//! another. A crate a configuration names at a root alias is spelled there
//! before any other path reaches it, as rustc's visible parents prefer an
//! extern crate's own name.

use std::collections::{BTreeMap, HashMap, HashSet};

use rawr_import_vocabulary::api::{identity, ledger};

/// A binding as spelling reads it.
pub struct Edge<'a> {
    /// The module the binding is in.
    pub module: &'a str,
    pub name: &'a str,
    /// The module the binding names, if it names one.
    pub opens: Option<&'a str>,
}

/// Where a module graph's bindings are spelled.
pub struct Spelled {
    /// Each binding's path and the bindings its module is reached through,
    /// in order, by the binding's index; `None` for a binding no root
    /// reaches.
    pub bindings: Vec<Option<(Vec<String>, Vec<usize>)>>,
    /// Each other path a module is reached at, and the path it is spelled
    /// at, in order.
    pub aliases: Vec<(Vec<String>, Vec<String>)>,
}

/// Spell `edges` from `roots`, each a path and the module it opens, in
/// order. The first `crates` roots each open a crate at its own root
/// alias, so no other path holds their modules.
pub fn spell(roots: &[(Vec<String>, &str)], crates: usize, edges: &[Edge<'_>]) -> Spelled {
    let mut children = HashMap::<&str, Vec<usize>>::new();
    for (index, edge) in edges.iter().enumerate() {
        children.entry(edge.module).or_default().push(index);
    }
    let held = roots
        .iter()
        .take(crates)
        .map(|(_, module)| *module)
        .collect::<HashSet<_>>();
    let mut kept = HashMap::<&str, (Vec<String>, Vec<usize>)>::new();
    let mut order = Vec::new();
    let mut aliases = Vec::new();
    for (path, module) in roots {
        // A root an earlier root already reached, as a `$crate` segment
        // reaches its own crate, is an alias of the path it is spelled at.
        if let Some((to, _)) = kept.get(module) {
            if to != path {
                aliases.push((path.clone(), to.clone()));
            }
            continue;
        }
        let mut frontier = BTreeMap::<Vec<String>, (&str, Vec<usize>)>::new();
        frontier.insert(path.clone(), (module, Vec::new()));
        while let Some((path, (module, hops))) = frontier.pop_first() {
            if kept.contains_key(module) {
                continue;
            }
            for &index in children.get(module).into_iter().flatten() {
                let edge = &edges[index];
                let Some(nested) = edge.opens else {
                    continue;
                };
                if kept.contains_key(nested) || held.contains(nested) {
                    continue;
                }
                let mut below = path.clone();
                below.push(edge.name.to_owned());
                frontier.entry(below).or_insert_with(|| {
                    let mut through = hops.clone();
                    through.push(index);
                    (nested, through)
                });
            }
            order.push(module);
            kept.insert(module, (path, hops));
        }
    }
    let mut bindings = vec![None; edges.len()];
    for module in order {
        let (path, hops) = &kept[module];
        for &index in children.get(module).into_iter().flatten() {
            let edge = &edges[index];
            let mut at = path.clone();
            at.push(edge.name.to_owned());
            if let Some((to, _)) = edge.opens.and_then(|nested| kept.get(nested)) {
                // A module that re-exports its own ancestor is no alias.
                if *to != at && !at.starts_with(to) {
                    aliases.push((at.clone(), to.clone()));
                }
            }
            bindings[index] = Some((at, hops.clone()));
        }
    }
    aliases.sort_unstable();
    aliases.dedup();
    Spelled { bindings, aliases }
}

/// A path under a root alias at which a module is reached that is not the
/// path it is spelled at: what lies below `path` is what lies below `to`,
/// under `to_root`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Alias {
    pub root_alias: Box<str>,
    pub path: Box<[Box<str>]>,
    pub to_root: Box<str>,
    pub to: Box<[Box<str>]>,
}

/// Where `bindings` are spelled from `roots`, each path its root alias
/// first: each crate a root alias opens first, then the other roots, each
/// in graph order.
#[must_use]
pub fn spelled(roots: &[ledger::Root], bindings: &[ledger::Binding]) -> Spelled {
    let edges = bindings
        .iter()
        .map(|binding| Edge {
            module: binding.module().def_path_hash(),
            name: binding.name(),
            opens: binding.opens().map(identity::Definition::def_path_hash),
        })
        .collect::<Vec<_>>();
    fn rooted(root: &ledger::Root) -> (Vec<String>, &str) {
        let mut path = vec![root.root_alias().to_owned()];
        path.extend(root.path().map(str::to_owned));
        (path, root.module().def_path_hash())
    }
    let mut ordered = roots
        .iter()
        .filter(|root| root.path().len() == 0)
        .map(rooted)
        .collect::<Vec<_>>();
    let crates = ordered.len();
    ordered.extend(
        roots
            .iter()
            .filter(|root| root.path().len() != 0)
            .map(rooted),
    );
    spell(&ordered, crates, &edges)
}

/// `path`'s root alias and the path below it.
fn split(path: Vec<String>) -> (Box<str>, Box<[Box<str>]>) {
    let mut segments = path.into_iter().map(String::into_boxed_str);
    let root = segments.next().unwrap_or_default();
    (root, segments.collect())
}

/// Each module alias `bindings` spell from `roots`, sorted.
#[must_use]
pub fn module_aliases(roots: &[ledger::Root], bindings: &[ledger::Binding]) -> Vec<Alias> {
    let mut aliases = spelled(roots, bindings)
        .aliases
        .into_iter()
        .map(|(path, to)| {
            let (root_alias, path) = split(path);
            let (to_root, to) = split(to);
            Alias {
                root_alias,
                path,
                to_root,
                to,
            }
        })
        .collect::<Vec<_>>();
    aliases.sort_unstable();
    aliases
}

/// What a graph's paths are spelled from: its roots and bindings, the
/// binding targets it can't complete, and the configuration's exclusions.
pub struct Ledgers<'a> {
    pub roots: &'a [ledger::Root],
    pub bindings: &'a [ledger::Binding],
    /// In target order.
    pub rejections: &'a [ledger::Rejection],
    pub exclusions: &'a super::exclusion::Exclusions,
}

/// The outcome of each path `ledgers`' bindings spell from the roots, in
/// key order, for the readers that still read paths. A
/// passage is an edge the walk took and an anonymous import binds no
/// name: neither is a path. A path's re-export hops are those of the
/// bindings it runs through, then its own, and its alias hop runs from the
/// path its target's definition names, which `display_path` gives, to the
/// path. Of two bindings spelled at one path, the first in graph order is
/// it.
#[must_use]
pub fn exports(
    ledgers: &Ledgers<'_>,
    display_path: impl Fn(&identity::Definition) -> Option<Box<[Box<str>]>>,
) -> Vec<ledger::Path> {
    let bindings = ledgers.bindings;
    let mut paths = Vec::new();
    let spelled = spelled(ledgers.roots, bindings);
    for (index, at) in spelled.bindings.into_iter().enumerate() {
        let binding = &bindings[index];
        let Some((path, through)) = at else {
            continue;
        };
        if binding.passage() || binding.anonymous() {
            continue;
        }
        let (alias, path) = split(path);
        let key = identity::Export::new(alias, path, binding.namespace());
        paths.push((index, outcome(key, index, &through, ledgers, &display_path)));
    }
    paths.sort_by(|(left_index, left), (right_index, right)| {
        left.key()
            .cmp(right.key())
            .then(left_index.cmp(right_index))
    });
    paths.dedup_by(|later, first| later.1.key() == first.1.key());
    paths.into_iter().map(|(_, path)| path).collect()
}

/// The outcome of the binding at `index` spelled at `key` through the
/// bindings `through`.
fn outcome(
    key: identity::Export,
    index: usize,
    through: &[usize],
    ledgers: &Ledgers<'_>,
    display_path: &impl Fn(&identity::Definition) -> Option<Box<[Box<str>]>>,
) -> ledger::Path {
    let binding = &ledgers.bindings[index];
    let span = binding.span().clone();
    if let Some(exclusion) = ledgers.exclusions.get(index) {
        return ledger::Path::Excluded {
            key,
            reason: exclusion.reason().into(),
            policy_span: exclusion.span().clone(),
            source_span: span,
        };
    }
    let target = match binding.target() {
        ledger::Bound::Definition(target) => target,
        ledger::Bound::Unsupported { compiler_kind } => {
            return ledger::Path::Rejected {
                key,
                reason: ledger::Reason::UnsupportedPublicPath {
                    compiler_kind: compiler_kind.clone(),
                },
                span,
            };
        }
        ledger::Bound::Unavailable {
            crate_name,
            stable_crate_id,
        } => {
            return ledger::Path::Rejected {
                key,
                reason: ledger::Reason::ExternalAuthorityUnavailable {
                    crate_name: crate_name.clone(),
                    stable_crate_id: stable_crate_id.clone(),
                },
                span,
            };
        }
    };
    if let Ok(found) = ledgers
        .rejections
        .binary_search_by(|rejection| rejection.target().cmp(target))
    {
        let rejection = &ledgers.rejections[found];
        return ledger::Path::Rejected {
            key,
            reason: rejection.reason().clone(),
            span: rejection.span().clone(),
        };
    }
    let reexports = through
        .iter()
        .flat_map(|&index| ledgers.bindings[index].reexports().iter().cloned())
        .chain(binding.reexports().iter().cloned())
        .collect();
    let aliases = match display_path(target) {
        Some(defining)
            if !defining.is_empty() && !key.path().eq(defining.iter().map(AsRef::as_ref)) =>
        {
            Box::from([ledger::Alias::new(
                defining,
                key.path().map(Box::from).collect(),
                span.clone(),
            )])
        }
        _ => Box::default(),
    };
    ledger::Path::Imported(
        ledger::Export::new(key, target.clone(), aliases, reexports, span)
            .with_variant(binding.variant().map(Box::from)),
    )
}

#[cfg(test)]
mod tests {
    use super::{spell, Edge};

    fn edge<'a>(module: &'a str, name: &'a str, opens: Option<&'a str>) -> Edge<'a> {
        Edge {
            module,
            name,
            opens,
        }
    }

    /// A module reached at two paths is spelled at the first, and the other
    /// is its alias; a child re-exporting its ancestor is no alias.
    #[test]
    fn a_module_is_spelled_at_its_first_path_and_aliased_at_the_others() {
        let edges = [
            edge("root", "widget", Some("w")),
            edge("root", "core", Some("c")),
            edge("w", "core", Some("c")),
            edge("w", "up", Some("root")),
            edge("c", "Point", None),
        ];
        let spelled = spell(&[(Vec::new(), "root")], 0, &edges);
        let path = |index: usize| spelled.bindings[index].as_ref().unwrap().0.join("::");
        assert_eq!(path(4), "core::Point");
        assert_eq!(path(2), "widget::core");
        assert_eq!(
            spelled.aliases,
            [(
                vec!["widget".to_owned(), "core".to_owned()],
                vec!["core".to_owned()]
            )]
        );
        assert_eq!(spelled.bindings[4].as_ref().unwrap().1, [1]);
    }

    /// A crate a root alias opens is spelled there, once for every root
    /// alias: another alias's root of it and another crate's re-export of
    /// it are aliases of it, though their aliases come first.
    #[test]
    fn a_crate_is_spelled_once_at_its_own_root_alias() {
        let edges = [edge("n", "reexported", Some("p")), edge("p", "Row", None)];
        let path = |segments: &[&str]| segments.iter().map(|&s| s.to_owned()).collect::<Vec<_>>();
        let roots = [
            (path(&["natives"]), "n"),
            (path(&["parts"]), "p"),
            (path(&["natives", "__rawr_crate_parts"]), "p"),
        ];
        let spelled = spell(&roots, 2, &edges);
        assert_eq!(
            spelled.bindings[1].as_ref().unwrap().0,
            path(&["parts", "Row"])
        );
        assert_eq!(
            spelled.aliases,
            [
                (path(&["natives", "__rawr_crate_parts"]), path(&["parts"])),
                (path(&["natives", "reexported"]), path(&["parts"])),
            ]
        );
    }

    /// A root that reaches a module an earlier root reached, as a `$crate`
    /// segment reaches its own crate, is an alias of its path, and nothing
    /// is spelled below it again.
    #[test]
    fn a_root_reaching_a_kept_module_is_an_alias_of_it() {
        let edges = [
            edge("root", "badge", Some("b")),
            edge("b", "composed", None),
        ];
        let krate = vec!["__rawr_crate_natives".to_owned()];
        let spelled = spell(&[(Vec::new(), "root"), (krate.clone(), "root")], 0, &edges);
        let path = |index: usize| spelled.bindings[index].as_ref().unwrap().0.join("::");
        assert_eq!(path(1), "badge::composed");
        assert_eq!(spelled.aliases, [(krate, Vec::new())]);
    }
}
