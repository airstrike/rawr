//! The paths an extraction's module graph spells (D1207.4). An extraction
//! names each public binding once, in the module it binds in, and each
//! root by the module it opens. A module is spelled at the first path that
//! reaches it from the roots in their order, paths compared in order within
//! a root, and each other path that reaches it is an alias of that one.

use std::collections::{BTreeMap, HashMap};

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
/// order.
pub fn spell(roots: &[(Vec<String>, &str)], edges: &[Edge<'_>]) -> Spelled {
    let mut children = HashMap::<&str, Vec<usize>>::new();
    for (index, edge) in edges.iter().enumerate() {
        children.entry(edge.module).or_default().push(index);
    }
    let mut kept = HashMap::<&str, (Vec<String>, Vec<usize>)>::new();
    let mut order = Vec::new();
    for (path, module) in roots {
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
                if kept.contains_key(nested) {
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
    let mut aliases = Vec::new();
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
/// path it is spelled at: what lies below `path` is what lies below `to`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Alias {
    pub root_alias: Box<str>,
    pub path: Box<[Box<str>]>,
    pub to: Box<[Box<str>]>,
}

/// Each module alias `bindings` spell from each root alias's `roots`, in
/// their order, sorted.
#[must_use]
pub fn module_aliases(
    roots: &[rawr_import_vocabulary::api::ledger::Root],
    bindings: &[rawr_import_vocabulary::api::ledger::Binding],
) -> Vec<Alias> {
    let edges = bindings
        .iter()
        .map(|binding| Edge {
            module: binding.module().def_path_hash(),
            name: binding.name(),
            opens: binding.opens().map(|opened| opened.def_path_hash()),
        })
        .collect::<Vec<_>>();
    let mut aliases = Vec::new();
    let mut start = 0;
    while start < roots.len() {
        let alias = roots[start].root_alias();
        let end = start
            + roots[start..]
                .iter()
                .take_while(|root| root.root_alias() == alias)
                .count();
        let walked = roots[start..end]
            .iter()
            .map(|root| {
                (
                    root.path().map(str::to_owned).collect::<Vec<_>>(),
                    root.module().def_path_hash(),
                )
            })
            .collect::<Vec<_>>();
        for (path, to) in spell(&walked, &edges).aliases {
            aliases.push(Alias {
                root_alias: alias.into(),
                path: path.into_iter().map(String::into_boxed_str).collect(),
                to: to.into_iter().map(String::into_boxed_str).collect(),
            });
        }
        start = end;
    }
    aliases.sort_unstable();
    aliases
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
        let spelled = spell(&[(Vec::new(), "root")], &edges);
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
}
