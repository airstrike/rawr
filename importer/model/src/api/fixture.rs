//! The bindings and roots of a fixture graph, which names its paths as
//! exports: each path's own segments become modules of its root alias, so
//! the bindings spell each path at itself and nowhere else (D1207.2).

use std::collections::BTreeMap;

use rawr_import_vocabulary::api::{identity, ledger};

/// A fixture graph's roots, bindings and rejected binding targets.
pub(super) struct Bound {
    pub(super) roots: Vec<ledger::Root>,
    pub(super) bindings: Vec<ledger::Binding>,
    pub(super) rejections: Vec<ledger::Rejection>,
}

/// The bindings `exports` spell: a module for each path prefix under each
/// root alias, a passage through it, and a binding naming each path's
/// target in its last module. A rejected path with no definition names one
/// of its own. An excluded path binds nothing: an exclusion is the
/// configuration's (D1208.2).
pub(super) fn bound(exports: &[ledger::Path]) -> Bound {
    let mut roots = BTreeMap::new();
    let mut leaves = BTreeMap::new();
    let mut rejections = BTreeMap::new();
    for path in exports {
        let key = path.key();
        let alias = key.root_alias();
        roots
            .entry(alias.to_owned())
            .or_insert_with(|| module(alias, &[]));
        let segments = key.path().collect::<Vec<_>>();
        let Some((name, parents)) = segments.split_last() else {
            continue;
        };
        let (target, edge, span) = match path {
            ledger::Path::Imported(export) => (
                ledger::Bound::Definition(export.target().clone()),
                ledger::Edge {
                    reexports: export.reexports().cloned().collect(),
                    variant: export.variant().map(Box::from),
                    ..ledger::Edge::default()
                },
                export.span().clone(),
            ),
            ledger::Path::Excluded { .. } => continue,
            ledger::Path::Rejected { reason, span, .. } => {
                let target = match reason {
                    ledger::Reason::ExternalAuthorityUnavailable {
                        crate_name,
                        stable_crate_id,
                    } => ledger::Bound::Unavailable {
                        crate_name: crate_name.clone(),
                        stable_crate_id: stable_crate_id.clone(),
                    },
                    ledger::Reason::UnsupportedPublicPath { compiler_kind } => {
                        ledger::Bound::Unsupported {
                            compiler_kind: compiler_kind.clone(),
                        }
                    }
                    ledger::Reason::UnnameablePrivate(definition)
                    | ledger::Reason::UnresolvedDefinition(definition)
                    | ledger::Reason::UnknownCompilerShape { definition, .. } => {
                        ledger::Bound::Definition(definition.clone())
                    }
                    ledger::Reason::InvalidAliasChain | ledger::Reason::ConflictingIdentity => {
                        ledger::Bound::Definition(rejected(alias, &segments))
                    }
                };
                if let ledger::Bound::Definition(definition) = &target {
                    rejections.entry(definition.clone()).or_insert_with(|| {
                        ledger::Rejection::new(definition.clone(), reason.clone(), span.clone())
                    });
                }
                (target, ledger::Edge::default(), span.clone())
            }
        };
        leaves.insert(
            (
                module(alias, parents),
                Box::<str>::from(*name),
                key.namespace(),
            ),
            (target, edge, span),
        );
    }
    // Each prefix of a path opens its module: the binding that names it
    // there, or a passage when no path names it.
    let mut opened = BTreeMap::new();
    for path in exports {
        let key = path.key();
        let segments = key.path().collect::<Vec<_>>();
        for end in 1..segments.len() {
            let parent = module(key.root_alias(), &segments[..end - 1]);
            let child = module(key.root_alias(), &segments[..end]);
            opened
                .entry((parent, Box::<str>::from(segments[end - 1])))
                .or_insert_with(|| (child, span_of(path).clone()));
        }
    }
    let mut bindings = Vec::new();
    for ((parent, name), (child, span)) in opened {
        let leaf = leaves.remove(&(parent.clone(), name.clone(), identity::Namespace::Type));
        bindings.push(match leaf {
            Some((target, edge, span)) => ledger::Binding::new(
                parent,
                name,
                identity::Namespace::Type,
                target,
                ledger::Edge {
                    opens: Some(child),
                    ..edge
                },
                span,
            ),
            None => ledger::Binding::new(
                parent,
                name,
                identity::Namespace::Type,
                ledger::Bound::Definition(child.clone()),
                ledger::Edge {
                    opens: Some(child),
                    passage: true,
                    ..ledger::Edge::default()
                },
                span,
            ),
        });
    }
    for ((parent, name, namespace), (target, edge, span)) in leaves {
        bindings.push(ledger::Binding::new(
            parent, name, namespace, target, edge, span,
        ));
    }
    bindings.sort_unstable();
    Bound {
        roots: roots
            .into_iter()
            .map(|(alias, module)| ledger::Root::new(alias.into(), 0, Box::default(), module))
            .collect(),
        bindings,
        rejections: rejections.into_values().collect(),
    }
}

/// The Rust position of `path`.
fn span_of(path: &ledger::Path) -> &rawr_import_vocabulary::api::model::Span {
    match path {
        ledger::Path::Imported(export) => export.span(),
        ledger::Path::Excluded { source_span, .. } => source_span,
        ledger::Path::Rejected { span, .. } => span,
    }
}

/// The module at `path` below the root alias `alias`.
fn module(alias: &str, path: &[&str]) -> identity::Definition {
    fixture_definition(format!("rawr-fixture-module/{alias}/{}", path.join("::")))
}

/// The definition a rejected path with none of its own names.
fn rejected(alias: &str, path: &[&str]) -> identity::Definition {
    fixture_definition(format!("rawr-fixture-rejected/{alias}/{}", path.join("::")))
}

fn fixture_definition(hash: String) -> identity::Definition {
    identity::Definition::new(
        identity::Unit::new(
            identity::Authority::Cargo(identity::Package::new(
                "path+file:///fixture#fixture-modules@0.1.0".into(),
                "fixture-modules".into(),
                "0.1.0".into(),
                "path+file:///fixture".into(),
            )),
            "fixture-target".into(),
            "lib".into(),
            "fixture_modules".into(),
            identity::Compilation::Target,
            Box::default(),
            "0000000000000003".into(),
        ),
        hash.into_boxed_str(),
        identity::Namespace::Type,
    )
}
