//! The paths an extraction's module graph spells (D1207.4). An extraction
//! names each public binding once, in the module it binds in, and each
//! root by the module it opens. A graph's roots are spelled together, each
//! path starting at its root alias: a module is spelled once, at the first
//! path that reaches it from the roots in their order, paths compared in
//! order within a root, and each other path that reaches it, a root's
//! included, is an alias of that one, under the same root alias or
//! another. A crate a configuration names at a root alias is spelled there
//! before any other path reaches it, as rustc's visible parents prefer an
//! extern crate's own name, and so is every module of it the crate's own
//! modules reach, so its items are held in its own table (D1207.1).

use std::collections::{BTreeMap, HashMap};

use rawr_import_vocabulary::api::{identity, ledger};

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

/// The crates `roots` open, each at the table that holds it, in order:
/// each crate a root alias opens, at that alias, in graph order, then each
/// other crate a root reaches under its segment (`__rawr_crate_*`), at
/// the segment its unit names, in segment order (D1211.1-2). A crate of
/// the sysroot is held by no table of its own.
#[must_use]
pub fn tables(roots: &[ledger::Root]) -> Vec<(String, &identity::Definition)> {
    let mut tables = Vec::<(String, &identity::Definition)>::new();
    let mut held = std::collections::HashSet::new();
    for root in roots.iter().filter(|root| root.path().len() == 0) {
        if held.insert(root.module().unit().stable_crate_id()) {
            tables.push((root.root_alias().to_owned(), root.module()));
        }
    }
    let mut segments = roots
        .iter()
        .filter(|root| root.path().len() != 0)
        .map(ledger::Root::module)
        .filter(|module| module.unit().authority().sysroot().is_none())
        .filter(|module| !held.contains(module.unit().stable_crate_id()))
        .map(|module| (module.unit().crate_segment(), module))
        .collect::<Vec<_>>();
    segments.sort_by(|(left, _), (right, _)| left.cmp(right));
    segments.dedup_by(|(later, _), (first, _)| later == first);
    tables.extend(segments);
    tables
}

/// Where `bindings` are spelled from `roots`, each path its root alias
/// first: each crate's table first ([`tables`]), then the other roots, in
/// graph order, each of which is an alias of the table that holds its
/// module.
#[must_use]
pub fn spelled(roots: &[ledger::Root], bindings: &[ledger::Binding]) -> Spelled {
    let edges = bindings
        .iter()
        .map(|binding| Edge {
            module: binding.module().def_path_hash(),
            name: binding.name(),
            opens: binding.opens().map(module),
        })
        .collect::<Vec<_>>();
    fn module(definition: &identity::Definition) -> Module<'_> {
        Module {
            id: definition.def_path_hash(),
            krate: definition.unit().stable_crate_id(),
        }
    }
    let mut ordered = tables(roots)
        .into_iter()
        .map(|(table, root)| (vec![table], module(root)))
        .collect::<Vec<_>>();
    let crates = ordered.len();
    ordered.extend(roots.iter().map(|root| {
        let mut path = vec![root.root_alias().to_owned()];
        path.extend(root.path().map(str::to_owned));
        (path, module(root.module()))
    }));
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
    use super::{spell, Edge, Module};

    /// The module `id`, of the crate its first `.`-separated part names.
    fn module(id: &str) -> Module<'_> {
        Module {
            id,
            krate: id.split('.').next().unwrap_or(id),
        }
    }

    fn edge<'a>(module: &'a str, name: &'a str, opens: Option<&'a str>) -> Edge<'a> {
        Edge {
            module,
            name,
            opens: opens.map(self::module),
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
        let spelled = spell(&[(Vec::new(), module("root"))], 0, &edges);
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
            (path(&["natives"]), module("n")),
            (path(&["parts"]), module("p")),
            (path(&["natives", "__rawr_crate_parts"]), module("p")),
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
        let spelled = spell(
            &[
                (Vec::new(), module("root")),
                (krate.clone(), module("root")),
            ],
            0,
            &edges,
        );
        let path = |index: usize| spelled.bindings[index].as_ref().unwrap().0.join("::");
        assert_eq!(path(1), "badge::composed");
        assert_eq!(spelled.aliases, [(krate, Vec::new())]);
    }

    /// A module of a crate a root alias opens is spelled under that alias,
    /// though another crate's root comes first and reaches it first, as
    /// iced's `window` globs `iced_core::window::*` and so reaches
    /// `iced_core`'s `settings`: the type `settings` declares is held in
    /// its own crate's table, and iced's path to the module is an alias of
    /// it (D1207.1).
    #[test]
    fn a_crates_module_another_root_reaches_first_is_spelled_under_its_own_alias() {
        let edges = [
            edge("iced", "window", Some("iced.window")),
            edge("iced.window", "settings", Some("core.settings")),
            edge("core", "window", Some("core.window")),
            edge("core.window", "settings", Some("core.settings")),
            edge("core.settings", "PlatformSpecific", None),
        ];
        let path = |segments: &[&str]| segments.iter().map(|&s| s.to_owned()).collect::<Vec<_>>();
        let roots = [
            (path(&["iced"]), module("iced")),
            (path(&["iced_core"]), module("core")),
        ];
        let spelled = spell(&roots, 2, &edges);
        assert_eq!(
            spelled.bindings[4].as_ref().unwrap().0,
            path(&["iced_core", "window", "settings", "PlatformSpecific"])
        );
        assert_eq!(
            spelled.aliases,
            [(
                path(&["iced", "window", "settings"]),
                path(&["iced_core", "window", "settings"])
            )]
        );
    }

    /// A crate no root alias opens, as `wgpu_types` behind `wgpu` and
    /// `wgpu_hal`, has its own table under the segment its unit names,
    /// though each sibling reaches it under that segment, `wgpu` re-exports
    /// its root (`pub use wgt;`) and globs one of its modules first. Each
    /// sibling's route is an alias of the segment's table, so neither
    /// sibling declares its types (D1211.1-2).
    #[test]
    fn a_crate_with_no_root_alias_is_spelled_under_its_own_segment() {
        use rawr_import_vocabulary::api::{identity, ledger, model};
        fn module(krate: &str, id: &str, hash: &str) -> identity::Definition {
            let unit = identity::Unit::new(
                identity::Authority::Cargo(identity::Package::new(
                    format!("registry+fixture#{krate}@27.0.1").into(),
                    krate.into(),
                    "27.0.1".into(),
                    "registry+fixture".into(),
                )),
                "fixture-target".into(),
                "lib".into(),
                krate.into(),
                identity::Compilation::Target,
                Box::default(),
                id.into(),
            );
            identity::Definition::new(unit, hash.into(), identity::Namespace::Type)
        }
        let types = |hash: &str| module("wgpu_types", "00000000000000a3", hash);
        let hal = module("wgpu_hal", "00000000000000a1", "h");
        let wgpu = module("wgpu", "00000000000000a2", "g");
        let wgpu_util = module("wgpu", "00000000000000a2", "g.util");
        let segment = types("t").unit().crate_segment();
        let root = |alias: &str, path: &[&str], module: &identity::Definition| {
            ledger::Root::new(
                alias.into(),
                0,
                path.iter().map(|&segment| segment.into()).collect(),
                module.clone(),
            )
        };
        let roots = [
            root("wgpu", &[], &wgpu),
            root("wgpu_hal", &[], &hal),
            root("wgpu", &[&segment], &types("t")),
            root("wgpu_hal", &[&segment], &types("t")),
        ];
        let span = model::Span::new("fixture/lib.rs".into(), 0, 1, 1, 0, 1, 1);
        let binding = |module: &identity::Definition,
                       name: &str,
                       target: identity::Definition,
                       opens: bool| {
            ledger::Binding::new(
                module.clone(),
                name.into(),
                identity::Namespace::Type,
                ledger::Bound::Definition(target.clone()),
                ledger::Edge {
                    opens: opens.then_some(target),
                    ..ledger::Edge::default()
                },
                span.clone(),
            )
        };
        let bindings = [
            binding(&wgpu, "wgt", types("t"), true),
            binding(&wgpu, "util", wgpu_util.clone(), true),
            binding(&wgpu_util, "limits", types("t.limits"), true),
            binding(&types("t"), "limits", types("t.limits"), true),
            binding(
                &types("t.limits"),
                "Limits",
                types("t.limits.Limits"),
                false,
            ),
        ];
        let spelled = super::spelled(&roots, &bindings);
        let path = |segments: &[&str]| segments.iter().map(|&s| s.to_owned()).collect::<Vec<_>>();
        assert_eq!(
            spelled.bindings[4].as_ref().unwrap().0,
            path(&[&segment, "limits", "Limits"])
        );
        assert_eq!(
            spelled.aliases,
            [
                (path(&["wgpu", &segment]), path(&[&segment])),
                (
                    path(&["wgpu", "util", "limits"]),
                    path(&[&segment, "limits"])
                ),
                (path(&["wgpu", "wgt"]), path(&[&segment])),
                (path(&["wgpu_hal", &segment]), path(&[&segment])),
            ]
        );
    }

    /// A crate's re-export of a type through another crate's whole-crate
    /// module re-export, as harfrust's `pub use read_fonts::types::Tag`
    /// where read_fonts' `types` is `pub use font_types as types`, is
    /// spelled in harfrust's table, while the type itself is spelled in
    /// its own crate's table under its segment, and read_fonts' `types`
    /// is an alias of that table (D1207.1, D1211.2).
    #[test]
    fn a_reexport_through_a_whole_crate_module_leaves_the_type_in_its_own_crates_table() {
        let edges = [
            edge("harfrust", "Tag", None),
            edge("read", "types", Some("font")),
            edge("font", "Tag", None),
        ];
        let path = |segments: &[&str]| segments.iter().map(|&s| s.to_owned()).collect::<Vec<_>>();
        let (read, font) = ("__rawr_crate_read_fonts", "__rawr_crate_font_types");
        let roots = [
            (path(&["harfrust"]), module("harfrust")),
            (path(&[read]), module("read")),
            (path(&[font]), module("font")),
            (path(&["harfrust", read]), module("read")),
            (path(&["harfrust", font]), module("font")),
        ];
        let spelled = spell(&roots, 3, &edges);
        assert_eq!(
            spelled.bindings[0].as_ref().unwrap().0,
            path(&["harfrust", "Tag"])
        );
        assert_eq!(
            spelled.bindings[2].as_ref().unwrap().0,
            path(&[font, "Tag"])
        );
        assert!(spelled
            .aliases
            .contains(&(path(&[read, "types"]), path(&[font]))));
    }
}
