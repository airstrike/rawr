//! Each unit's dependencies and the canonical paths of its artifacts, built
//! once per graph, so the closure of every extracted crate is a walk of this
//! index: no unit or message is scanned and no path resolved again (#1846).

use std::collections::BTreeMap;

use super::build::Artifact;
use super::messages::Messages;
use crate::cargo::unit::BuildGraph;
use crate::cargo::Digest;

/// What a unit's closure needs of one semantic unit.
#[derive(Default)]
struct Unit {
    /// The semantic keys of its dependencies, as its outputs name them.
    dependencies: Vec<Box<str>>,
    /// The canonical path of each output of each message its outputs
    /// match, once per match, as a closure collects them, with the version
    /// of the package that built it.
    paths: Vec<(Box<str>, Box<str>)>,
}

/// The closure index of the graph whose content is `graph`.
pub(super) struct Index {
    graph: Digest,
    units: BTreeMap<Box<str>, Unit>,
}

impl Index {
    pub(super) fn of(graph: &BuildGraph, artifacts: &[Artifact]) -> Self {
        let messages = Messages::of(artifacts);
        // A message matched by many units is resolved once.
        let mut canonical = BTreeMap::<*const Artifact, Vec<(Box<str>, Box<str>)>>::new();
        let mut units = BTreeMap::<Box<str>, Unit>::new();
        for output in graph.artifacts() {
            let unit = units.entry(output.semantic_key().into()).or_default();
            unit.dependencies
                .extend(output.dependency_keys().iter().map(|key| Box::from(&**key)));
            for artifact in messages.matching(output) {
                let paths = canonical
                    .entry(std::ptr::from_ref(*artifact))
                    .or_insert_with(|| {
                        let version = package_version(&artifact.package_id);
                        artifact
                            .outputs
                            .iter()
                            .filter_map(|path| {
                                let path =
                                    std::fs::canonicalize(path).unwrap_or_else(|_| path.clone());
                                path.to_str()
                                    .map(|path| (Box::from(path), Box::from(version)))
                            })
                            .collect()
                    });
                unit.paths.extend(paths.iter().cloned());
            }
        }
        Self {
            graph: graph.digest(),
            units,
        }
    }

    /// Whether this index is of `graph`'s content.
    pub(super) fn is_of(&self, graph: &BuildGraph) -> bool {
        self.graph == graph.digest()
    }

    /// The canonical artifact paths of every unit `unit_key` reaches
    /// through its dependencies, its own excluded, each with its package's
    /// version, once per match and in no order: the caller sorts and
    /// charges them.
    pub(super) fn closure<'a>(&'a self, unit_key: &'a str) -> Vec<(&'a str, &'a str)> {
        let mut seen = std::collections::BTreeSet::from([unit_key]);
        let mut queue = vec![unit_key];
        let mut paths = Vec::new();
        while let Some(key) = queue.pop() {
            let Some(unit) = self.units.get(key) else {
                continue;
            };
            for dependency in &unit.dependencies {
                if seen.insert(dependency) {
                    queue.push(dependency);
                }
            }
            if key != unit_key {
                paths.extend(
                    unit.paths
                        .iter()
                        .map(|(path, version)| (&**path, &**version)),
                );
            }
        }
        paths
    }
}

/// The version Cargo's package id `id` names: `0.16.1` of
/// `registry+https://github.com/rust-lang/crates.io-index#hashbrown@0.16.1`
/// and of `path+file:///work/hashbrown#0.16.1`, or of the older
/// `hashbrown 0.16.1 (registry+..)`. Empty for an id of no known shape.
pub(super) fn package_version(id: &str) -> &str {
    match id.rsplit_once('#') {
        Some((_, fragment)) => fragment
            .rsplit_once('@')
            .map_or(fragment, |(_, version)| version),
        None => id.split_whitespace().nth(1).unwrap_or_default(),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_package_id_names_its_version() {
        for id in [
            "registry+https://github.com/rust-lang/crates.io-index#hashbrown@0.16.1",
            "path+file:///work/hashbrown#0.16.1",
            "git+https://example.com/hashbrown?rev=abc#hashbrown@0.16.1",
            "hashbrown 0.16.1 (registry+https://github.com/rust-lang/crates.io-index)",
        ] {
            assert_eq!(super::package_version(id), "0.16.1", "{id}");
        }
    }
}
