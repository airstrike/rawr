//! The walk that spells a module graph's paths from its roots, which reads
//! no ledger: the driver's tests spell what an extraction binds with it too.

use std::collections::{BTreeMap, HashMap};

/// A module as spelling reads it.
#[derive(Clone, Copy, Debug)]
pub struct Module<'a> {
    /// The module's definition path hash.
    pub id: &'a str,
    /// The stable crate id of the crate that defines it.
    pub krate: &'a str,
}

/// A binding as spelling reads it.
pub struct Edge<'a> {
    /// The module the binding is in.
    pub module: &'a str,
    pub name: &'a str,
    /// The module the binding names, if it names one.
    pub opens: Option<Module<'a>>,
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
/// alias, which holds every module of that crate its own modules reach,
/// whatever other crate's path reaches the module first, as each item is
/// held in its defining crate's table (D1207.1).
pub fn spell(roots: &[(Vec<String>, Module<'_>)], crates: usize, edges: &[Edge<'_>]) -> Spelled {
    let mut walk = Walk {
        edges,
        children: HashMap::new(),
        kept: HashMap::new(),
        order: Vec::new(),
    };
    for (index, edge) in edges.iter().enumerate() {
        walk.children.entry(edge.module).or_default().push(index);
    }
    // Each crate's own modules, from the root alias that opens it.
    let mut own = vec![Vec::new(); crates];
    for (index, (path, module)) in roots.iter().take(crates).enumerate() {
        if !walk.kept.contains_key(module.id) {
            own[index] = walk.walk(Walk::start(path, module.id), Some(module.krate));
        }
    }
    let mut aliases = Vec::new();
    for (index, (path, module)) in roots.iter().enumerate() {
        let frontier = match own.get(index) {
            // From a crate's own modules into the modules of crates no
            // root alias opens.
            Some(modules) if !modules.is_empty() => {
                let mut frontier = BTreeMap::new();
                for &module in modules {
                    walk.expand(module, &mut frontier, None);
                }
                frontier
            }
            _ => match walk.kept.get(module.id) {
                // A root an earlier root already reached, as a `$crate`
                // segment reaches its own crate, is an alias of the path
                // it is spelled at.
                Some((to, _)) => {
                    if to != path {
                        aliases.push((path.clone(), to.clone()));
                    }
                    continue;
                }
                None => Walk::start(path, module.id),
            },
        };
        walk.walk(frontier, None);
    }
    let Walk {
        children,
        kept,
        order,
        ..
    } = walk;
    let mut bindings = vec![None; edges.len()];
    for module in order {
        let (path, hops) = &kept[module];
        for &index in children.get(module).into_iter().flatten() {
            let edge = &edges[index];
            let mut at = path.clone();
            at.push(edge.name.to_owned());
            if let Some((to, _)) = edge.opens.and_then(|nested| kept.get(nested.id)) {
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

/// Paths still to be walked, by path, each with the module it reaches and
/// the bindings it runs through.
type Frontier<'a> = BTreeMap<Vec<String>, (&'a str, Vec<usize>)>;

/// The modules a spelling has kept so far, each at the first path that
/// reaches it.
struct Walk<'e, 'a> {
    edges: &'e [Edge<'a>],
    /// Each module's bindings, by index.
    children: HashMap<&'a str, Vec<usize>>,
    /// Each module's path and the bindings it is reached through.
    kept: HashMap<&'a str, (Vec<String>, Vec<usize>)>,
    /// The modules in the order they were kept.
    order: Vec<&'a str>,
}

impl<'a> Walk<'_, 'a> {
    /// A frontier holding `module` alone, at `path`.
    fn start(path: &[String], module: &'a str) -> Frontier<'a> {
        BTreeMap::from([(path.to_vec(), (module, Vec::new()))])
    }

    /// Keep each module `frontier` reaches, paths compared in order, and
    /// with `krate`, only that crate's modules. Returns the modules kept.
    fn walk(&mut self, mut frontier: Frontier<'a>, krate: Option<&str>) -> Vec<&'a str> {
        let mut walked = Vec::new();
        while let Some((path, (module, hops))) = frontier.pop_first() {
            if self.kept.contains_key(module) {
                continue;
            }
            self.kept.insert(module, (path, hops));
            self.expand(module, &mut frontier, krate);
            self.order.push(module);
            walked.push(module);
        }
        walked
    }

    /// Add to `frontier` each module the kept `module`'s bindings open that
    /// is not kept yet, with `krate`, only that crate's modules.
    fn expand(&self, module: &'a str, frontier: &mut Frontier<'a>, krate: Option<&str>) {
        let (path, hops) = &self.kept[module];
        for &index in self.children.get(module).into_iter().flatten() {
            let edge = &self.edges[index];
            let Some(nested) = edge.opens else {
                continue;
            };
            if self.kept.contains_key(nested.id) || krate.is_some_and(|krate| krate != nested.krate)
            {
                continue;
            }
            let mut below = path.clone();
            below.push(edge.name.to_owned());
            frontier.entry(below).or_insert_with(|| {
                let mut through = hops.clone();
                through.push(index);
                (nested.id, through)
            });
        }
    }
}
